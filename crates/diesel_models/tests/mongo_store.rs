//! The query layer on a real MongoDB replica set. Runs when `HS_TEST_MONGODB_URL` names one, for
//! example `mongodb://localhost:27017/?replicaSet=rs0&directConnection=true`; each test uses a
//! database of its own.
#![cfg(all(feature = "mongodb", feature = "v1"))]
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::print_stderr
)]

use std::sync::Arc;

use common_utils::external_service::NoOpEventEmitter;
use diesel_models::{
    configs::{Config, ConfigNew, ConfigUpdate},
    errors::DatabaseError,
    mongo::{
        bootstrap::bootstrap,
        bson::{doc, Document},
        mongodb, MongoConnection,
    },
    payment_intent::{PaymentIntent, PaymentIntentNew, PaymentIntentUpdate},
    reverse_lookup::{ReverseLookup, ReverseLookupNew},
    DatabaseConnectionWithContext,
};
use futures::TryStreamExt as _;

async fn database(test: &str) -> Option<mongodb::Database> {
    let Ok(url) = std::env::var("HS_TEST_MONGODB_URL") else {
        eprintln!("HS_TEST_MONGODB_URL is not set; skipping {test}");
        return None;
    };
    let client = mongodb::Client::with_uri_str(url).await.unwrap();
    let database = client.database(&format!("hs_test_{test}"));
    database.drop().await.unwrap();
    bootstrap(&database).await.unwrap();
    Some(database)
}

fn connection(database: &mongodb::Database) -> DatabaseConnectionWithContext<'static> {
    DatabaseConnectionWithContext::new_mongo(
        MongoConnection::new(database.clone()),
        None,
        Arc::new(NoOpEventEmitter),
        None,
    )
}

fn error_of<T: std::fmt::Debug>(result: diesel_models::StorageResult<T>) -> DatabaseError {
    *result.expect_err("expected an error").current_context()
}

/// The error type of a transaction, which `transaction_async` builds from a database failure.
#[derive(Debug)]
struct TransactionError;

#[cfg(feature = "postgres")]
impl From<diesel::result::Error> for TransactionError {
    fn from(_: diesel::result::Error) -> Self {
        Self
    }
}

#[cfg(not(feature = "postgres"))]
impl From<DatabaseError> for TransactionError {
    fn from(_: DatabaseError) -> Self {
        Self
    }
}

impl From<error_stack::Report<DatabaseError>> for TransactionError {
    fn from(_: error_stack::Report<DatabaseError>) -> Self {
        Self
    }
}

#[tokio::test]
async fn bootstrap_is_repeatable() {
    let Some(database) = database("bootstrap").await else {
        return;
    };
    bootstrap(&database).await.unwrap();
    let indexes = database
        .collection::<Document>("payment_intent")
        .list_index_names()
        .await
        .unwrap();
    assert!(
        indexes.contains(&"payment_intent_pkey".to_owned()),
        "{indexes:?}"
    );
}

#[tokio::test]
async fn bootstrap_skips_a_database_already_set_up() {
    let Some(database) = database("bootstrap_skip").await else {
        return;
    };
    let intents = database.collection::<Document>("payment_intent");
    intents.drop_index("payment_intent_pkey").await.unwrap();

    // Set up from this binary's schema: a start leaves it as it is.
    bootstrap(&database).await.unwrap();
    let indexes = intents.list_index_names().await.unwrap();
    assert!(
        !indexes.contains(&"payment_intent_pkey".to_owned()),
        "{indexes:?}"
    );

    // Set up by another binary: a start sets it up again.
    database
        .collection::<Document>("_hs_schema")
        .update_one(
            doc! { "_id": "runtime" },
            doc! { "$set": { "fingerprint": "another binary" } },
        )
        .await
        .unwrap();
    bootstrap(&database).await.unwrap();
    let indexes = intents.list_index_names().await.unwrap();
    assert!(
        indexes.contains(&"payment_intent_pkey".to_owned()),
        "{indexes:?}"
    );
}

/// A database set up before a collection was sharded holds its unique keys with the shard key
/// not first; setting it up again puts the shard key in front.
#[tokio::test]
async fn setup_reorders_a_unique_key_the_shard_key_must_lead() {
    let Some(database) = database("index_order").await else {
        return;
    };
    let disputes = database.collection::<Document>("dispute");
    let name = "merchant_id_payment_id_connector_dispute_id_index";
    // Unsharded, as before this build, with the key in its Postgres order.
    disputes.drop().await.unwrap();
    disputes
        .create_index(
            mongodb::IndexModel::builder()
                .keys(doc! { "merchant_id": 1, "payment_id": 1, "connector_dispute_id": 1 })
                .options(
                    mongodb::options::IndexOptions::builder()
                        .name(name.to_owned())
                        .unique(true)
                        .build(),
                )
                .build(),
        )
        .await
        .unwrap();
    database
        .collection::<Document>("_hs_schema")
        .update_one(
            doc! { "_id": "runtime" },
            doc! { "$set": { "fingerprint": "another binary" } },
        )
        .await
        .unwrap();
    bootstrap(&database).await.unwrap();
    let index = disputes
        .list_indexes()
        .await
        .unwrap()
        .try_collect::<Vec<_>>()
        .await
        .unwrap()
        .into_iter()
        .find(|index| index.options.as_ref().and_then(|o| o.name.as_deref()) == Some(name))
        .unwrap();
    let keys: Vec<_> = index.keys.keys().map(String::as_str).collect();
    assert_eq!(keys, ["payment_id", "merchant_id", "connector_dispute_id"]);
}

#[tokio::test]
async fn configs_follow_postgres() {
    let Some(database) = database("configs").await else {
        return;
    };
    let conn = connection(&database);

    let config = ConfigNew {
        key: "k1".to_owned(),
        config: "v1".to_owned(),
    };
    let inserted: Config = config.clone().insert(&conn).await.unwrap();
    assert_eq!(inserted.config, "v1");

    // The primary key is unique.
    assert!(matches!(
        error_of(config.insert(&conn).await),
        DatabaseError::UniqueViolation
    ));

    // `id` comes from its sequence, as `nextval` gives it in Postgres: the failed duplicate
    // insert used 2, which is not given out again.
    ConfigNew {
        key: "k2".to_owned(),
        config: "v2".to_owned(),
    }
    .insert(&conn)
    .await
    .unwrap();
    let ids: Vec<i64> = database
        .collection::<Document>("configs")
        .find(doc! {})
        .sort(doc! { "key": 1 })
        .await
        .unwrap()
        .try_collect::<Vec<_>>()
        .await
        .unwrap()
        .iter()
        .map(|document| document.get_i64("id").unwrap())
        .collect();
    assert_eq!(ids, vec![1, 3]);

    let found = Config::find_by_key(&conn, "k1").await.unwrap();
    assert_eq!(found.config, "v1");
    assert!(matches!(
        error_of(Config::find_by_key(&conn, "missing").await),
        DatabaseError::NotFound
    ));

    let updated = Config::update_by_key(
        &conn,
        "k1",
        ConfigUpdate::Update {
            config: Some("v1b".to_owned()),
        },
    )
    .await
    .unwrap();
    assert_eq!(updated.config, "v1b");

    assert!(Config::delete_by_key(&conn, "k1").await.is_ok());
    assert!(matches!(
        error_of(Config::find_by_key(&conn, "k1").await),
        DatabaseError::NotFound
    ));
}

#[tokio::test]
async fn validator_rejects_what_postgres_rejects() {
    let Some(database) = database("validator").await else {
        return;
    };
    let configs = database.collection::<Document>("configs");
    // NOT NULL column missing.
    assert!(configs.insert_one(doc! { "key": "k" }).await.is_err());
    // Unknown column.
    assert!(configs
        .insert_one(doc! { "id": 1_i64, "key": "k", "config": "c", "extra": 1 })
        .await
        .is_err());
    // Too long for varchar(255).
    assert!(configs
        .insert_one(doc! { "id": 1_i64, "key": "k".repeat(256), "config": "c" })
        .await
        .is_err());
    configs
        .insert_one(doc! { "id": 1_i64, "key": "k", "config": "c" })
        .await
        .unwrap();
}

#[tokio::test]
async fn batch_insert_is_one_statement() {
    let Some(database) = database("reverse_lookup").await else {
        return;
    };
    let conn = connection(&database);
    let lookup = |id: &str| ReverseLookupNew {
        lookup_id: id.to_owned(),
        pk_id: "pk".to_owned(),
        sk_id: "sk".to_owned(),
        source: "test".to_owned(),
        updated_by: "test".to_owned(),
    };
    ReverseLookupNew::batch_insert(vec![lookup("a"), lookup("b")], &conn)
        .await
        .unwrap();
    // A duplicate inside the batch rolls the whole batch back.
    assert!(
        ReverseLookupNew::batch_insert(vec![lookup("c"), lookup("a")], &conn)
            .await
            .is_err()
    );
    assert!(matches!(
        error_of(ReverseLookup::find_by_lookup_id("c", &conn).await),
        DatabaseError::NotFound
    ));
    ReverseLookup::find_by_lookup_id("b", &conn).await.unwrap();
}

fn payment_intent(payment_id: &str) -> PaymentIntentNew {
    serde_json::from_value(serde_json::json!({
        "payment_id": payment_id,
        "merchant_id": "merchant_1",
        "processor_merchant_id": "merchant_1",
        "status": "requires_payment_method",
        "amount": 1000,
        "currency": "USD",
        "created_at": "2026-12-21T10:00:00.123456Z",
        "modified_at": "2026-12-21T10:00:00.123456Z",
        "active_attempt_id": format!("{payment_id}_1"),
        "attempt_count": 1,
        "updated_by": "postgres_only",
        "organization_id": "org_1",
        "profile_id": "profile_1",
        "metadata": { "$date": "stays text", "order.id": 7 },
    }))
    .unwrap()
}

#[tokio::test]
async fn payment_intent_round_trips() {
    let Some(database) = database("payment_intent").await else {
        return;
    };
    let conn = connection(&database);
    let new = payment_intent("pay_1");
    let inserted = new.clone().insert(&conn).await.unwrap();
    assert_eq!(inserted.amount, new.amount);
    assert_eq!(inserted.metadata, new.metadata);

    let found = PaymentIntent::find_by_payment_id_processor_merchant_id(
        &conn,
        &new.payment_id,
        &new.merchant_id,
    )
    .await
    .unwrap();
    assert_eq!(found, inserted);

    let updated = found
        .clone()
        .update(
            &conn,
            PaymentIntentUpdate::MerchantStatusUpdate {
                status: common_enums::IntentStatus::Cancelled,
                shipping_address_id: None,
                billing_address_id: None,
                updated_by: "postgres_only".to_owned(),
            },
        )
        .await
        .unwrap();
    assert_eq!(updated.status, common_enums::IntentStatus::Cancelled);
    assert_eq!(updated.payment_id, found.payment_id);

    assert!(matches!(
        error_of(payment_intent("pay_1").insert(&conn).await),
        DatabaseError::UniqueViolation
    ));

    // A platform's two providers may share a payment_id and a processor: updating one
    // provider's intent leaves the other's alone.
    let mut other = payment_intent("pay_1");
    other.merchant_id = serde_json::from_value(serde_json::json!("merchant_2")).unwrap();
    let other = other.insert(&conn).await.unwrap();
    let updated = updated
        .update(
            &conn,
            PaymentIntentUpdate::MerchantStatusUpdate {
                status: common_enums::IntentStatus::Failed,
                shipping_address_id: None,
                billing_address_id: None,
                updated_by: "postgres_only".to_owned(),
            },
        )
        .await
        .unwrap();
    assert_eq!(updated.status, common_enums::IntentStatus::Failed);
    assert_eq!(updated.merchant_id, new.merchant_id);
    let untouched = database
        .collection::<Document>("payment_intent")
        .find_one(mongodb::bson::doc! { "payment_id": "pay_1", "merchant_id": "merchant_2" })
        .projection(mongodb::bson::doc! { "status": 1 })
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        untouched.get_str("status").unwrap(),
        "requires_payment_method"
    );
    assert_eq!(
        other.status,
        common_enums::IntentStatus::RequiresPaymentMethod
    );
}

#[tokio::test]
async fn transactions_commit_and_abort() {
    let Some(database) = database("transactions").await else {
        return;
    };
    let conn = connection(&database);
    conn.transaction_async(|conn| async move {
        ConfigNew {
            key: "kept".to_owned(),
            config: "1".to_owned(),
        }
        .insert(conn)
        .await?;
        Ok::<_, TransactionError>(())
    })
    .await
    .unwrap();

    let aborted = conn
        .transaction_async(|conn| async move {
            ConfigNew {
                key: "dropped".to_owned(),
                config: "1".to_owned(),
            }
            .insert(conn)
            .await?;
            Err::<(), _>(TransactionError)
        })
        .await;
    assert!(aborted.is_err());

    Config::find_by_key(&conn, "kept").await.unwrap();
    assert!(matches!(
        error_of(Config::find_by_key(&conn, "dropped").await),
        DatabaseError::NotFound
    ));
}

/// `generic_update_with_results` on `configs`, setting `config`.
macro_rules! update_configs {
    ($conn:expr, $filter:expr, $config:expr) => {
        diesel_models::query::generics::generic_update_with_results::<
            <Config as diesel_models::backend::HasTable>::Table,
            _,
            _,
            Config,
        >(
            $conn,
            $filter,
            diesel_models::configs::ConfigUpdateInternal::from(ConfigUpdate::Update {
                config: Some($config.to_owned()),
            }),
        )
    };
}

/// `UPDATE … RETURNING`: one matching row takes a findAndModify, several take a transaction, and
/// both return every row they changed, inside an open transaction too.
#[tokio::test]
async fn updates_return_the_rows_they_change() {
    use diesel_models::backend::schema::configs::dsl;
    let Some(database) = database("update_with_results").await else {
        return;
    };
    let conn = connection(&database);
    for (key, config) in [("a", "shared"), ("b", "shared"), ("c", "own")] {
        ConfigNew {
            key: key.to_owned(),
            config: config.to_owned(),
        }
        .insert(&conn)
        .await
        .unwrap();
    }
    let configs = |mut rows: Vec<Config>| {
        rows.sort_by(|x, y| x.key.cmp(&y.key));
        rows.into_iter()
            .map(|row| (row.key, row.config))
            .collect::<Vec<_>>()
    };

    let none = update_configs!(&conn, dsl::config.eq("missing".to_owned()), "x").await;
    assert!(none.unwrap().is_empty());

    let one = update_configs!(&conn, dsl::config.eq("own".to_owned()), "own2").await;
    assert_eq!(
        configs(one.unwrap()),
        vec![("c".to_owned(), "own2".to_owned())]
    );

    let two = update_configs!(&conn, dsl::config.eq("shared".to_owned()), "both").await;
    assert_eq!(
        configs(two.unwrap()),
        vec![
            ("a".to_owned(), "both".to_owned()),
            ("b".to_owned(), "both".to_owned())
        ]
    );

    // Inside a transaction that then aborts, the single-row update is undone with it.
    let aborted = conn
        .transaction_async(|conn| async move {
            let one = update_configs!(conn, dsl::key.eq("c".to_owned()), "dropped").await?;
            assert_eq!(one.len(), 1);
            Err::<(), _>(TransactionError)
        })
        .await;
    assert!(aborted.is_err());
    assert_eq!(
        Config::find_by_key(&conn, "c").await.unwrap().config,
        "own2"
    );
}

/// An update by a predicate the caller declares unique: one findAndModify, the row it changed,
/// `NotFound` when nothing matches, and undone with a transaction that aborts.
#[tokio::test]
async fn unique_updates_return_the_row_they_change() {
    let Some(database) = database("update_unique").await else {
        return;
    };
    let conn = connection(&database);
    for key in ["a", "b"] {
        ConfigNew {
            key: key.to_owned(),
            config: "old".to_owned(),
        }
        .insert(&conn)
        .await
        .unwrap();
    }
    async fn update(
        conn: &DatabaseConnectionWithContext<'_>,
        key: &str,
        config: &str,
    ) -> diesel_models::StorageResult<Config> {
        diesel_models::query::generics::generic_update_with_unique_predicate_get_result::<
            <Config as diesel_models::backend::HasTable>::Table,
            _,
            _,
            Config,
        >(
            conn,
            diesel_models::backend::schema::configs::dsl::key.eq(key.to_owned()),
            diesel_models::configs::ConfigUpdateInternal::from(ConfigUpdate::Update {
                config: Some(config.to_owned()),
            }),
        )
        .await
    }

    let row = update(&conn, "a", "new").await.unwrap();
    assert_eq!((row.key.as_str(), row.config.as_str()), ("a", "new"));
    assert_eq!(Config::find_by_key(&conn, "b").await.unwrap().config, "old");

    let missing = update(&conn, "missing", "x").await.unwrap_err();
    assert!(matches!(missing.current_context(), DatabaseError::NotFound));

    let aborted = conn
        .transaction_async(|conn| async move {
            update(conn, "b", "dropped").await?;
            Err::<(), _>(TransactionError)
        })
        .await;
    assert!(aborted.is_err());
    assert_eq!(Config::find_by_key(&conn, "b").await.unwrap().config, "old");
}

fn at(minute: u8) -> time::PrimitiveDateTime {
    time::PrimitiveDateTime::new(
        time::Date::from_calendar_date(2026, time::Month::December, 21).unwrap(),
        time::Time::from_hms(10, minute, 0).unwrap(),
    )
}

#[tokio::test]
async fn payment_intents_list_newest_first_by_page() {
    use diesel_models::backend::schema::payment_intent::dsl;
    let Some(database) = database("payment_intent_list").await else {
        return;
    };
    let conn = connection(&database);
    for (id, minute, merchant) in [
        ("pay_a", 1, "merchant_1"),
        ("pay_b", 3, "merchant_1"),
        ("pay_c", 2, "merchant_1"),
        ("pay_other", 4, "merchant_2"),
    ] {
        let mut intent = payment_intent(id);
        intent.created_at = at(minute);
        intent.processor_merchant_id = Some(id_type(merchant));
        intent.merchant_id = id_type(merchant);
        intent.insert(&conn).await.unwrap();
    }
    let scope = || {
        dsl::processor_merchant_id
            .eq(id_type("merchant_1"))
            .and(dsl::created_at.ge(at(1)))
            .boxed()
    };
    let ids = |intents: Vec<PaymentIntent>| {
        intents
            .into_iter()
            .map(|intent| intent.payment_id.get_string_repr().to_owned())
            .collect::<Vec<_>>()
    };

    let first =
        PaymentIntent::filter_ordered(&conn, scope(), dsl::created_at.desc(), Some(2), Some(0))
            .await
            .unwrap();
    assert_eq!(ids(first), ["pay_b", "pay_c"]);
    let second =
        PaymentIntent::filter_ordered(&conn, scope(), dsl::created_at.desc(), Some(2), Some(2))
            .await
            .unwrap();
    assert_eq!(ids(second), ["pay_a"]);
    let all = PaymentIntent::filter_ordered(&conn, scope(), dsl::created_at.desc(), None, None)
        .await
        .unwrap();
    assert_eq!(all.len(), 3);
}

fn id_type(merchant: &str) -> common_utils::id_type::MerchantId {
    common_utils::id_type::MerchantId::try_from(std::borrow::Cow::from(merchant.to_owned()))
        .unwrap()
}

#[tokio::test]
async fn refunds_count_with_the_legacy_merchant_scope() {
    use diesel_models::{
        backend::schema::refund::dsl,
        refund::{Refund, RefundNew},
    };
    let Some(database) = database("refund_count").await else {
        return;
    };
    let conn = connection(&database);
    // `processor_merchant_id` NULL falls back to `merchant_id`, as rows written before the
    // column existed do.
    // Postgres orders `Currency` by its labels' order, where ZAR comes before AOA.
    for (refund_id, processor, merchant, currency) in [
        ("ref_1", Some("merchant_1"), "merchant_1", "AOA"),
        ("ref_2", None, "merchant_1", "ZAR"),
        ("ref_3", None, "merchant_2", "USD"),
        ("ref_4", Some("merchant_2"), "merchant_1", "USD"),
    ] {
        let refund: RefundNew = serde_json::from_value(serde_json::json!({
            "refund_id": refund_id,
            "payment_id": "pay_1",
            "merchant_id": merchant,
            "processor_merchant_id": processor,
            "internal_reference_id": format!("{refund_id}_internal"),
            "connector_transaction_id": { "TxnId": "pi_1" },
            "connector": "stripe",
            "refund_type": "instant_refund",
            "total_amount": 1000,
            "currency": currency,
            "refund_amount": 100,
            "refund_status": "pending",
            "sent_to_gateway": false,
            "created_at": "2026-12-21T10:00:00Z",
            "modified_at": "2026-12-21T10:00:00Z",
            "attempt_id": "pay_1_1",
            "updated_by": "postgres_only",
            "organization_id": "org_1",
        }))
        .unwrap();
        refund.insert(&conn).await.unwrap();
    }
    let scope = || {
        dsl::processor_merchant_id
            .eq(id_type("merchant_1"))
            .or(dsl::processor_merchant_id
                .is_null()
                .and(dsl::merchant_id.eq(id_type("merchant_1"))))
            .boxed()
    };
    assert_eq!(Refund::count_matching(&conn, scope()).await.unwrap(), 2);
    assert_eq!(
        Refund::count_grouped(&conn, scope()).await.unwrap(),
        [(diesel_models::enums::RefundStatus::Pending, 2)]
    );
    let listed = Refund::filter_ordered(
        &conn,
        dsl::refund_amount
            .between(
                common_utils::types::MinorUnit::new(50),
                common_utils::types::MinorUnit::new(150),
            )
            .boxed(),
        dsl::created_at.desc(),
        Some(10),
        Some(0),
    )
    .await
    .unwrap();
    assert_eq!(listed.len(), 4);
    let day = time::Date::from_calendar_date(2026, time::Month::December, 21).unwrap();
    assert_eq!(
        Refund::filter_values(
            &conn,
            &id_type("merchant_1"),
            day.midnight(),
            day.next_day().unwrap().midnight(),
        )
        .await
        .unwrap(),
        (
            vec!["stripe".to_owned()],
            vec![
                diesel_models::enums::Currency::ZAR,
                diesel_models::enums::Currency::AOA
            ],
            vec![diesel_models::enums::RefundStatus::Pending],
        )
    );
}

#[tokio::test]
async fn payout_ids_and_count_follow_the_postgres_joins() {
    use diesel_models::{
        backend::schema::payouts::dsl,
        customers::CustomerNew,
        payout_attempt::PayoutAttemptNew,
        payouts::{Payouts, PayoutsNew},
    };
    let Some(database) = database("payout_joins").await else {
        return;
    };
    let conn = connection(&database);
    // The same customer id under another merchant must not join.
    for merchant in ["merchant_1", "merchant_2"] {
        let customer: CustomerNew = serde_json::from_value(serde_json::json!({
            "customer_id": "cus_1",
            "merchant_id": merchant,
            "created_at": at(0),
            "modified_at": at(0),
            "version": "v1",
        }))
        .unwrap();
        customer.insert(&conn).await.unwrap();
    }
    // po_3 has no customer and po_4 no attempt: the id join drops both.
    for (minute, payout_id, customer_id) in [
        (1, "po_1", Some("cus_1")),
        (2, "po_2", Some("cus_1")),
        (3, "po_3", None),
        (4, "po_4", Some("cus_1")),
    ] {
        let payout: PayoutsNew = serde_json::from_value(serde_json::json!({
            "payout_id": payout_id,
            "merchant_id": "merchant_1",
            "customer_id": customer_id,
            "amount": 100,
            "destination_currency": "USD",
            "source_currency": "USD",
            "recurring": false,
            "auto_fulfill": false,
            "entity_type": "Individual",
            "created_at": format!("2026-12-21T10:0{minute}:00Z"),
            "last_modified_at": format!("2026-12-21T10:0{minute}:00Z"),
            "attempt_count": 1,
            "profile_id": "pro_1",
            "status": "success",
        }))
        .unwrap();
        payout.insert(&conn).await.unwrap();
    }
    for (attempt_id, payout_id, connector) in [
        ("poa_1", "po_1", "stripe"),
        ("poa_2", "po_1", "stripe"),
        ("poa_3", "po_2", "adyen"),
        ("poa_4", "po_3", "stripe"),
    ] {
        let attempt: PayoutAttemptNew = serde_json::from_value(serde_json::json!({
            "payout_attempt_id": attempt_id,
            "payout_id": payout_id,
            "merchant_id": "merchant_1",
            "connector": connector,
            "status": "success",
            "created_at": "2026-12-21T10:00:00Z",
            "last_modified_at": "2026-12-21T10:00:00Z",
            "profile_id": "pro_1",
        }))
        .unwrap();
        attempt.insert(&conn).await.unwrap();
    }

    // One id per attempt, newest payout first.
    let ids = Payouts::active_payout_ids(
        &conn,
        dsl::merchant_id.eq(id_type("merchant_1")).boxed(),
        &id_type("merchant_1"),
    )
    .await
    .unwrap();
    assert_eq!(ids, ["po_2", "po_1", "po_1"]);

    let payout_ids: Vec<common_utils::id_type::PayoutId> = ["po_1", "po_2", "po_3"]
        .into_iter()
        .map(|id| {
            common_utils::id_type::PayoutId::try_from(std::borrow::Cow::Borrowed(id)).unwrap()
        })
        .collect();
    let merchant = id_type("merchant_1");
    for (connector, expected) in [(None, 4), (Some(vec!["adyen".to_owned()]), 1)] {
        let count = Payouts::get_total_count_of_payouts(
            &conn,
            &merchant,
            &payout_ids,
            None,
            connector,
            None,
            None,
            None,
        )
        .await
        .unwrap();
        assert_eq!(count, expected);
    }

    // Rows of the four-table join: one per attempt, customer joined, no address, paged after
    // the join.
    let scope = || dsl::merchant_id.eq(id_type("merchant_1")).boxed();
    let rows = Payouts::filter_with_attempts(&conn, scope(), None, &merchant, None, None)
        .await
        .unwrap();
    let summary: Vec<_> = rows
        .iter()
        .map(|(payout, _, customer, address)| {
            (
                payout.payout_id.get_string_repr().to_owned(),
                customer.is_some(),
                address.is_some(),
            )
        })
        .collect();
    let row = |payout_id: &str| (payout_id.to_owned(), true, false);
    assert_eq!(summary, [row("po_2"), row("po_1"), row("po_1")]);
    let page = Payouts::filter_with_attempts(&conn, scope(), None, &merchant, Some(1), Some(2))
        .await
        .unwrap();
    let page: Vec<_> = page
        .iter()
        .map(|(payout, ..)| payout.payout_id.get_string_repr())
        .collect();
    assert_eq!(page, ["po_1"]);
    let adyen = Payouts::filter_with_attempts(
        &conn,
        scope(),
        Some(
            diesel_models::backend::schema::payout_attempt::dsl::connector
                .eq_any(vec!["adyen".to_owned()])
                .boxed(),
        ),
        &merchant,
        None,
        None,
    )
    .await
    .unwrap();
    assert_eq!(adyen.len(), 1);

    // DISTINCT values over the listed payouts and their latest attempts (`<payout>_<count>`).
    let payouts = Payouts::filter_ordered(&conn, scope(), dsl::created_at.desc(), None, None)
        .await
        .unwrap();
    let (connector, currency, _, payout_type) =
        diesel_models::payout_attempt::PayoutAttempt::get_filters_for_payouts(
            &conn, &payouts, &merchant,
        )
        .await
        .unwrap();
    assert!(connector.is_empty());
    assert_eq!(currency, [diesel_models::enums::Currency::USD]);
    assert!(payout_type.is_empty());
}

fn event(
    event_id: &str,
    initial_attempt_id: Option<&str>,
    minute: u8,
) -> diesel_models::events::EventNew {
    diesel_models::events::EventNew {
        event_id: event_id.to_owned(),
        event_type: diesel_models::enums::EventType::PaymentSucceeded,
        event_class: diesel_models::enums::EventClass::Payments,
        is_webhook_notified: false,
        primary_object_id: "pay_1".to_owned(),
        primary_object_type: diesel_models::enums::EventObjectType::PaymentDetails,
        created_at: at(minute),
        merchant_id: Some(id_type("merchant_1")),
        business_profile_id: None,
        primary_object_created_at: None,
        idempotent_event_id: Some(event_id.to_owned()),
        initial_attempt_id: initial_attempt_id.map(str::to_owned),
        request: None,
        response: None,
        delivery_attempt: None,
        metadata: None,
        is_overall_delivery_successful: None,
        processor_merchant_id: None,
        initiator_merchant_id: None,
        recipient: None,
    }
}

/// An initial attempt is an event that is its own `initial_attempt_id`: SQL `=` is never true
/// on NULL, so a legacy row without one is not an initial attempt.
#[tokio::test]
async fn events_list_initial_attempts_only() {
    use diesel_models::events::Event;
    let Some(database) = database("events_initial_attempts").await else {
        return;
    };
    let conn = connection(&database);
    for (event_id, initial, minute) in [
        ("evt_initial", Some("evt_initial"), 1),
        ("evt_retry", Some("evt_initial"), 2),
        ("evt_legacy", None, 3),
    ] {
        event(event_id, initial, minute)
            .insert(&conn)
            .await
            .unwrap();
    }
    let merchant = id_type("merchant_1");
    let listed = Event::list_initial_attempts_by_merchant_id_constraints(
        &conn,
        &merchant,
        at(0),
        at(59),
        Some(10),
        None,
        Default::default(),
        None,
        None,
    )
    .await
    .unwrap();
    assert_eq!(
        listed
            .into_iter()
            .map(|event| event.event_id)
            .collect::<Vec<_>>(),
        ["evt_initial"]
    );
    let count = Event::count_initial_attempts_by_constraints(
        &conn,
        &merchant,
        None,
        at(0),
        at(59),
        Default::default(),
        None,
        None,
    )
    .await
    .unwrap();
    assert_eq!(count, 1);
    let attempts =
        Event::list_by_merchant_id_initial_attempt_id(&conn, &merchant, "evt_initial", None)
            .await
            .unwrap();
    assert_eq!(
        attempts
            .into_iter()
            .map(|event| event.event_id)
            .collect::<Vec<_>>(),
        ["evt_retry", "evt_initial"]
    );
}

/// A batch skips the rows a unique index refuses, as `ON CONFLICT DO NOTHING` does, and the
/// count groups by fingerprint length in characters.
#[tokio::test]
async fn blocklist_batch_skips_duplicates_and_counts_by_length() {
    use diesel_models::blocklist::{Blocklist, BlocklistNew};
    let Some(database) = database("blocklist_batch").await else {
        return;
    };
    let conn = connection(&database);
    let merchant = id_type("merchant_1");
    let profile =
        common_utils::id_type::ProfileId::try_from(std::borrow::Cow::from("pro_1")).unwrap();
    let entries = || {
        ["424242", "42424242", "411111"]
            .into_iter()
            .map(|fingerprint| BlocklistNew {
                merchant_id: merchant.clone(),
                fingerprint_id: fingerprint.to_owned(),
                data_kind: common_enums::BlocklistDataKind::CardBin,
                metadata: None,
                created_at: at(1),
                processor_merchant_id: Some(merchant.clone()),
                created_by: None,
                profile_id: Some(profile.clone()),
                transaction_type: common_enums::BlocklistTransactionType::Payment,
            })
            .collect::<Vec<_>>()
    };
    assert_eq!(
        BlocklistNew::bulk_insert_on_conflict_do_nothing(&conn, entries())
            .await
            .unwrap(),
        3
    );
    assert_eq!(
        BlocklistNew::bulk_insert_on_conflict_do_nothing(&conn, entries())
            .await
            .unwrap(),
        0
    );
    let mut counts =
        Blocklist::count_all_by_fingerprint_length_processor_merchant_id_profile_id_data_kind(
            &conn,
            &merchant,
            &profile,
            common_enums::BlocklistDataKind::CardBin,
        )
        .await
        .unwrap();
    counts.sort();
    assert_eq!(counts, [(6, 2), (8, 1)]);
}

fn payment_attempt(
    payment_id: &str,
    attempt_id: &str,
    connector: &str,
) -> diesel_models::payment_attempt::PaymentAttemptNew {
    serde_json::from_value(serde_json::json!({
        "payment_id": payment_id,
        "merchant_id": "merchant_1",
        "processor_merchant_id": "merchant_1",
        "attempt_id": attempt_id,
        "status": "charged",
        "amount": 1000,
        "confirm": true,
        "connector": connector,
        "created_at": "2026-12-21T10:00:00.123456Z",
        "modified_at": "2026-12-21T10:00:00.123456Z",
        "amount_capturable": 0,
        "updated_by": "postgres_only",
        "profile_id": "profile_1",
        "organization_id": "org_1",
    }))
    .unwrap()
}

/// The payments list's inner join: each intent with its active attempt only, dropped when that
/// attempt fails the attempt filter, in the intent order and one page at a time.
#[tokio::test]
async fn payments_join_their_active_attempts() {
    use diesel_models::backend::schema::{payment_attempt::dsl as pa, payment_intent::dsl as pi};
    let Some(database) = database("payments_join").await else {
        return;
    };
    let conn = connection(&database);
    for (payment_id, amount) in [("pay_a", 300), ("pay_b", 100), ("pay_c", 200)] {
        let mut intent = payment_intent(payment_id);
        intent.amount = common_utils::types::MinorUnit::new(amount);
        intent.insert(&conn).await.unwrap();
    }
    for (payment_id, attempt_id, connector) in [
        ("pay_a", "pay_a_1", "stripe"),
        ("pay_b", "pay_b_1", "stripe"),
        ("pay_c", "pay_c_1", "adyen"),
        // Not active: the join must not pick it up.
        ("pay_a", "pay_a_0", "stripe"),
    ] {
        payment_attempt(payment_id, attempt_id, connector)
            .insert(&conn)
            .await
            .unwrap();
    }
    let scope = || pi::processor_merchant_id.eq(id_type("merchant_1")).boxed();
    let stripe = || {
        pa::processor_merchant_id
            .eq(id_type("merchant_1"))
            .and(pa::connector.eq("stripe".to_owned()))
            .boxed()
    };
    let rows = PaymentIntent::filter_with_active_attempts(
        &conn,
        scope(),
        stripe(),
        Some(pi::amount.asc().boxed()),
        Some(10),
        Some(0),
    )
    .await
    .unwrap();
    assert_eq!(
        rows.iter()
            .map(|(intent, attempt)| (
                intent.payment_id.get_string_repr(),
                attempt.attempt_id.as_str()
            ))
            .collect::<Vec<_>>(),
        [("pay_b", "pay_b_1"), ("pay_a", "pay_a_1")]
    );
    let page = PaymentIntent::filter_with_active_attempts(
        &conn,
        scope(),
        stripe(),
        Some(pi::amount.desc().boxed()),
        Some(1),
        Some(1),
    )
    .await
    .unwrap();
    assert_eq!(
        page.iter()
            .map(|(intent, _)| intent.payment_id.get_string_repr())
            .collect::<Vec<_>>(),
        ["pay_b"]
    );
    assert_eq!(
        PaymentIntent::count_with_active_attempts(&conn, scope(), stripe())
            .await
            .unwrap(),
        2
    );
    let none = || pa::connector.eq("nobody".to_owned()).boxed();
    assert_eq!(
        PaymentIntent::count_with_active_attempts(&conn, scope(), none())
            .await
            .unwrap(),
        0
    );
}

/// A later setup keeps `process_tracker`'s shard key index (on Atlas it was sharded by hand,
/// and setup drops every index it does not build), and the producer's lookup by status and
/// schedule time reads an index, not the whole collection.
#[tokio::test]
async fn process_tracker_keeps_its_shard_index_and_the_producer_reads_an_index() {
    let Some(database) = database("process_tracker_indexes").await else {
        return;
    };
    database
        .collection::<Document>("_hs_schema")
        .update_one(
            doc! { "_id": "runtime" },
            doc! { "$set": { "fingerprint": "another binary" } },
        )
        .await
        .unwrap();
    bootstrap(&database).await.unwrap();

    let indexes = database
        .collection::<Document>("process_tracker")
        .list_index_names()
        .await
        .unwrap();
    assert!(
        indexes.contains(&"process_tracker_status_version_schedule_time".to_owned()),
        "{indexes:?}"
    );
    let sharded = database
        .client()
        .database("admin")
        .run_command(doc! { "hello": 1 })
        .await
        .unwrap()
        .get_str("msg")
        .is_ok_and(|msg| msg == "isdbgrid");
    if sharded {
        assert!(indexes.contains(&"id_hashed".to_owned()), "{indexes:?}");
    }

    let plan = database
        .run_command(doc! {
            "explain": {
                "find": "process_tracker",
                "filter": {
                    "status": "new",
                    "version": "v1",
                    "schedule_time": { "$gte": 0_i64, "$lte": i64::MAX },
                },
            },
            "verbosity": "queryPlanner",
        })
        .await
        .unwrap()
        .to_string();
    assert!(
        plan.contains("IXSCAN") && !plan.contains("COLLSCAN"),
        "{plan}"
    );
}

/// A payment's authorizations are read through an index led by the merchant and the payment,
/// not by walking every authorization of the merchant.
#[tokio::test]
async fn incremental_authorizations_of_a_payment_read_an_index() {
    let Some(database) = database("incremental_authorization_index").await else {
        return;
    };
    let plan = database
        .run_command(doc! {
            "explain": {
                "find": "incremental_authorization",
                "filter": { "processor_merchant_id": "m", "payment_id": "p" },
                "sort": { "created_at": 1 },
            },
            "verbosity": "queryPlanner",
        })
        .await
        .unwrap()
        .to_string();
    assert!(
        plan.contains("incremental_authorization_processor_merchant_id_payment_id")
            && !plan.contains("COLLSCAN"),
        "{plan}"
    );
}

fn dispute(payment: &str, n: u8) -> diesel_models::dispute::DisputeNew {
    let now = common_utils::date_time::now();
    diesel_models::dispute::DisputeNew {
        dispute_id: format!("dp_{payment}_{n}"),
        amount: serde_json::from_value(serde_json::json!("100")).unwrap(),
        currency: "USD".to_owned(),
        dispute_stage: common_enums::DisputeStage::Dispute,
        dispute_status: common_enums::DisputeStatus::DisputeOpened,
        payment_id: common_utils::id_type::PaymentId::try_from(std::borrow::Cow::from(
            payment.to_owned(),
        ))
        .unwrap(),
        attempt_id: format!("{payment}_1"),
        merchant_id: id_type("merchant_1"),
        connector_status: "needs_response".to_owned(),
        connector_dispute_id: format!("cd_{n}"),
        connector_reason: None,
        connector_reason_code: None,
        challenge_required_by: None,
        connector_created_at: None,
        connector_updated_at: None,
        connector: "stripe".to_owned(),
        evidence: serde_json::json!({}).into(),
        profile_id: None,
        merchant_connector_id: None,
        dispute_amount: common_utils::types::MinorUnit::new(100),
        organization_id: common_utils::id_type::OrganizationId::try_from(std::borrow::Cow::from(
            "org_1",
        ))
        .unwrap(),
        dispute_currency: None,
        processor_merchant_id: Some(id_type("merchant_1")),
        created_by: None,
        created_at: now + time::Duration::seconds(n.into()),
        modified_at: now,
        additional_details: None,
    }
}

fn authorization(payment: &str, n: u8) -> diesel_models::authorization::AuthorizationNew {
    let now = common_utils::date_time::now();
    diesel_models::authorization::AuthorizationNew {
        authorization_id: format!("auth_{payment}_{n}"),
        merchant_id: id_type("merchant_1"),
        payment_id: common_utils::id_type::PaymentId::try_from(std::borrow::Cow::from(
            payment.to_owned(),
        ))
        .unwrap(),
        amount: common_utils::types::MinorUnit::new(100),
        status: common_enums::AuthorizationStatus::Processing,
        error_code: None,
        error_message: None,
        connector_authorization_id: None,
        previously_authorized_amount: common_utils::types::MinorUnit::new(50),
        processor_merchant_id: Some(id_type("merchant_1")),
        created_at: now + time::Duration::seconds(n.into()),
        modified_at: now,
    }
}

/// Every dispute and incremental authorization query the router runs, on these collections
/// sharded on `payment_id` (when the server is a sharded cluster): the ones naming the payment
/// and the ones that do not (by dispute or authorization id, lists, counts, updates).
#[tokio::test]
async fn disputes_and_authorizations_behave_the_same_sharded() {
    use diesel_models::{
        authorization::{Authorization, AuthorizationUpdate},
        backend::schema::dispute::dsl as d,
        dispute::{Dispute, DisputeUpdate},
    };
    let Some(database) = database("dispute_authorization_sharded").await else {
        return;
    };
    let conn = connection(&database);
    let merchant = id_type("merchant_1");
    let pay = |p: &str| {
        common_utils::id_type::PaymentId::try_from(std::borrow::Cow::from(p.to_owned())).unwrap()
    };

    // Disputes on six payments, so they spread over the shards.
    for n in 1..=6 {
        dispute(&format!("pay_{n}"), n).insert(&conn).await.unwrap();
    }
    // The same connector dispute on the same payment is still refused.
    let mut repeat = dispute("pay_1", 1);
    repeat.dispute_id = "dp_other".to_owned();
    assert!(matches!(
        error_of(repeat.insert(&conn).await),
        DatabaseError::UniqueViolation
    ));

    // By dispute id alone (no payment_id: every shard is asked).
    let found = Dispute::find_by_processor_merchant_id_dispute_id(&conn, &merchant, "dp_pay_4_4")
        .await
        .unwrap();
    assert_eq!(found.payment_id, pay("pay_4"));
    let found = Dispute::find_by_merchant_id_dispute_id(&conn, &merchant, "dp_pay_5_5")
        .await
        .unwrap();
    assert_eq!(found.payment_id, pay("pay_5"));
    assert!(matches!(
        error_of(Dispute::find_by_merchant_id_dispute_id(&conn, &merchant, "dp_none").await),
        DatabaseError::NotFound
    ));

    // By payment.
    let by_payment =
        Dispute::find_by_processor_merchant_id_payment_id(&conn, &merchant, &pay("pay_2"))
            .await
            .unwrap();
    assert_eq!(by_payment.len(), 1);
    assert!(
        Dispute::find_optional_by_processor_merchant_id_payment_id_connector_dispute_id(
            &conn,
            &merchant,
            &pay("pay_3"),
            "cd_3",
        )
        .await
        .unwrap()
        .is_some()
    );

    // Update by dispute id alone.
    let updated = found
        .update(
            &conn,
            DisputeUpdate::StatusUpdate {
                dispute_status: common_enums::DisputeStatus::DisputeWon,
                connector_status: Some("won".to_owned()),
            },
        )
        .await
        .unwrap();
    assert_eq!(
        updated.dispute_status,
        common_enums::DisputeStatus::DisputeWon
    );
    let reread = Dispute::find_by_merchant_id_dispute_id(&conn, &merchant, "dp_pay_5_5")
        .await
        .unwrap();
    assert_eq!(
        reread.dispute_status,
        common_enums::DisputeStatus::DisputeWon
    );

    // A page of the merchant's disputes, newest first, across shards.
    let page = Dispute::filter_ordered(
        &conn,
        d::merchant_id.eq(merchant.clone()).boxed(),
        d::created_at.desc(),
        Some(2),
        Some(1),
    )
    .await
    .unwrap();
    let ids: Vec<_> = page.iter().map(|x| x.dispute_id.as_str()).collect();
    assert_eq!(ids, ["dp_pay_5_5", "dp_pay_4_4"]);
    let mut counts = Dispute::count_grouped(&conn, d::merchant_id.eq(merchant.clone()).boxed())
        .await
        .unwrap();
    counts.sort_by_key(|(status, _)| status.to_string());
    assert_eq!(
        counts,
        [
            (common_enums::DisputeStatus::DisputeOpened, 5),
            (common_enums::DisputeStatus::DisputeWon, 1),
        ]
    );

    // Lookups by the dispute or authorization id alone read an index on every shard.
    for (collection, filter) in [
        (
            "dispute",
            doc! { "merchant_id": "merchant_1", "dispute_id": "dp_pay_5_5" },
        ),
        (
            "dispute",
            doc! { "processor_merchant_id": "merchant_1", "dispute_id": "dp_pay_5_5" },
        ),
        (
            "incremental_authorization",
            doc! { "merchant_id": "merchant_1", "authorization_id": "a" },
        ),
        (
            "incremental_authorization",
            doc! { "processor_merchant_id": "merchant_1", "authorization_id": "a" },
        ),
    ] {
        let plan = database
            .run_command(doc! {
                "explain": { "find": collection, "filter": filter },
                "verbosity": "queryPlanner",
            })
            .await
            .unwrap()
            .to_string();
        assert!(
            plan.contains("IXSCAN") && !plan.contains("COLLSCAN"),
            "{collection}: {plan}"
        );
    }

    // Incremental authorizations: two on one payment, one on another.
    for (payment, n) in [("pay_1", 1), ("pay_1", 2), ("pay_2", 3)] {
        authorization(payment, n).insert(&conn).await.unwrap();
    }
    assert!(matches!(
        error_of(authorization("pay_1", 1).insert(&conn).await),
        DatabaseError::UniqueViolation
    ));
    let listed =
        Authorization::find_by_processor_merchant_id_payment_id(&conn, &merchant, &pay("pay_1"))
            .await
            .unwrap();
    let ids: Vec<_> = listed.iter().map(|x| x.authorization_id.as_str()).collect();
    assert_eq!(ids, ["auth_pay_1_1", "auth_pay_1_2"]);
    let listed = Authorization::find_by_merchant_id_payment_id(&conn, &merchant, &pay("pay_2"))
        .await
        .unwrap();
    assert_eq!(listed.len(), 1);

    // Update by authorization id alone.
    let updated = Authorization::update_by_processor_merchant_id_authorization_id(
        &conn,
        merchant.clone(),
        "auth_pay_1_2".to_owned(),
        AuthorizationUpdate::StatusUpdate {
            status: common_enums::AuthorizationStatus::Success,
            error_code: None,
            error_message: None,
            connector_authorization_id: Some("ca_2".to_owned()),
        },
    )
    .await
    .unwrap();
    assert_eq!(updated.status, common_enums::AuthorizationStatus::Success);
    let updated = Authorization::update_by_merchant_id_authorization_id(
        &conn,
        merchant.clone(),
        "auth_pay_2_3".to_owned(),
        AuthorizationUpdate::StatusUpdate {
            status: common_enums::AuthorizationStatus::Failure,
            error_code: Some("e".to_owned()),
            error_message: None,
            connector_authorization_id: None,
        },
    )
    .await
    .unwrap();
    assert_eq!(updated.status, common_enums::AuthorizationStatus::Failure);
    assert!(matches!(
        error_of(
            Authorization::update_by_merchant_id_authorization_id(
                &conn,
                merchant,
                "auth_none".to_owned(),
                AuthorizationUpdate::StatusUpdate {
                    status: common_enums::AuthorizationStatus::Failure,
                    error_code: None,
                    error_message: None,
                    connector_authorization_id: None,
                },
            )
            .await
        ),
        DatabaseError::NotFound
    ));
}
