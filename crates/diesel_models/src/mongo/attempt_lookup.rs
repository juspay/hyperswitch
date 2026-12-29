//! Lookup rows that send a payment attempt read by its `attempt_id` or its connector transaction
//! id to one shard.
//!
//! On a sharded cluster `payment_attempt` is sharded on a hashed `payment_id`, and a read that
//! does not name `payment_id` goes to every shard. Incoming webhooks name the attempt by one of
//! these two ids instead. So, as a lookup table (a global secondary index) does, a
//! `reverse_lookup` row maps each id to the attempt's `payment_id`, written once the id is known:
//! the `attempt_id` when the attempt is inserted, the transaction id when the connector's answer
//! sets it. `reverse_lookup` is itself sharded on a hashed `lookup_id`, so writing a row and
//! reading it each reach one shard.
//!
//! A row is only ever a shortcut. The read it serves still filters on every column the query it
//! replaces filters on, so it returns that query's attempt or nothing; with no row, or nothing
//! found, the replaced query runs on every shard as before. So a missing row costs time and never
//! a result, which is why rows are written after the attempt and a failed write is only logged:
//! payments written before this change have no rows either.

use base64::Engine;
use common_utils::{crypto::GenerateDigest, id_type};

use super::MongoConnection;
use crate::{
    backend::{schema::reverse_lookup::dsl, HasTable, InsertRows},
    payment_attempt::PaymentAttempt,
    query::generics,
    reverse_lookup::{ReverseLookup, ReverseLookupNew},
    DatabaseConnectionWithContext, StorageResult,
};

/// The id a lookup row is found by.
#[derive(Clone, Copy, Debug)]
pub(crate) enum Key {
    AttemptId,
    ConnectorTransactionId,
}

impl Key {
    fn label(self) -> &'static str {
        match self {
            Self::AttemptId => "attempt",
            Self::ConnectorTransactionId => "conn_txn",
        }
    }
}

/// The connection, when its database is on a sharded cluster: elsewhere a read by either id is
/// one index lookup already, and no row is written or read.
pub(crate) fn sharded<'a>(
    conn: &'a DatabaseConnectionWithContext<'_>,
) -> Option<&'a MongoConnection> {
    conn.mongo().filter(|mongo| mongo.is_sharded())
}

/// A row's `lookup_id`: a digest, so it fits the column's 128 characters whatever the ids'
/// lengths, and the parts are joined by a byte no id holds, so two different triples never
/// share one.
fn lookup_id(key: Key, processor_merchant_id: &id_type::MerchantId, id: &str) -> String {
    let message = [key.label(), processor_merchant_id.get_string_repr(), id].join("\0");
    let digest = common_utils::crypto::Sha256
        .generate_digest(message.as_bytes())
        .unwrap_or_else(|_| message.into_bytes());
    format!(
        "pa_{}_{}",
        key.label(),
        base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(digest)
    )
}

/// The id of `key` that the attempt's reads compare: the stored column value.
fn id_of(attempt: &PaymentAttempt, key: Key) -> Option<&str> {
    match key {
        Key::AttemptId => Some(attempt.attempt_id.as_str()),
        Key::ConnectorTransactionId => attempt
            .connector_transaction_id
            .as_ref()
            .map(|id| id.get_id().as_str()),
    }
}

/// Write the rows of `keys` for an attempt just written. A row already there (the id was seen
/// before) is left as it is.
pub(crate) async fn record(
    conn: &DatabaseConnectionWithContext<'_>,
    attempt: &PaymentAttempt,
    keys: &[Key],
) {
    let Some(mongo) = sharded(conn) else {
        return;
    };
    let Some(processor_merchant_id) = attempt.processor_merchant_id.as_ref() else {
        return;
    };
    let rows: Vec<ReverseLookupNew> = keys
        .iter()
        .filter_map(|&key| {
            id_of(attempt, key).map(|id| ReverseLookupNew {
                lookup_id: lookup_id(key, processor_merchant_id, id),
                pk_id: attempt.payment_id.get_string_repr().to_owned(),
                sk_id: attempt.attempt_id.clone(),
                source: "payment_attempt".to_owned(),
                updated_by: "mongo_shard_lookup".to_owned(),
            })
        })
        .collect();
    if rows.is_empty() {
        return;
    }
    if let Err(error) =
        super::exec::insert_ignoring_duplicates(conn, mongo, "reverse_lookup", rows.to_documents())
            .await
    {
        router_env::logger::warn!(
            ?error,
            "Failed to write payment attempt lookup rows; reads by these ids will ask every shard"
        );
    }
}

/// The `payment_id` and `attempt_id` a lookup row names, if there is a row. A failed read is
/// treated as no row: the caller then runs its query on every shard.
pub(crate) async fn find(
    conn: &DatabaseConnectionWithContext<'_>,
    key: Key,
    processor_merchant_id: &id_type::MerchantId,
    id: &str,
) -> Option<(id_type::PaymentId, String)> {
    sharded(conn)?;
    let row: StorageResult<Option<ReverseLookup>> =
        generics::generic_find_one_optional::<<ReverseLookup as HasTable>::Table, _, _>(
            conn,
            dsl::lookup_id.eq(lookup_id(key, processor_merchant_id, id)),
        )
        .await;
    match row {
        Ok(Some(row)) => id_type::PaymentId::wrap(row.pk_id)
            .ok()
            .map(|payment_id| (payment_id, row.sk_id)),
        Ok(None) => None,
        Err(error) => {
            router_env::logger::warn!(?error, "Failed to read a payment attempt lookup row");
            None
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn merchant(id: &str) -> id_type::MerchantId {
        id_type::MerchantId::try_from(std::borrow::Cow::from(id.to_owned())).unwrap()
    }

    #[test]
    fn lookup_ids_fit_and_do_not_collide() {
        let long = "x".repeat(128);
        let id = lookup_id(
            Key::ConnectorTransactionId,
            &merchant(&"m".repeat(64)),
            &long,
        );
        assert!(id.len() <= 128, "{} characters", id.len());
        // The same text split differently between merchant and id.
        assert_ne!(
            lookup_id(Key::AttemptId, &merchant("a_b"), "c"),
            lookup_id(Key::AttemptId, &merchant("a"), "b_c"),
        );
        assert_ne!(
            lookup_id(Key::AttemptId, &merchant("m"), "pay_1"),
            lookup_id(Key::ConnectorTransactionId, &merchant("m"), "pay_1"),
        );
        assert_eq!(
            lookup_id(Key::AttemptId, &merchant("m"), "pay_1"),
            lookup_id(Key::AttemptId, &merchant("m"), "pay_1"),
        );
    }
}
