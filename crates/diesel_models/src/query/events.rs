use std::collections::HashSet;

use diesel::associations::HasTable;
use error_stack::ResultExt;

use super::generics;
use crate::{
    backend::{schema::events::dsl, BoxedPred},
    errors::DatabaseError,
    events::{Event, EventNew, EventUpdateInternal},
    DatabaseConnectionWithContext, StorageResult,
};

impl EventNew {
    pub async fn insert(self, conn: &DatabaseConnectionWithContext<'_>) -> StorageResult<Event> {
        generics::generic_insert(conn, self).await
    }
}

impl_list_queries!(Event, "events");

impl Event {
    pub async fn find_by_event_id(
        conn: &DatabaseConnectionWithContext<'_>,
        event_id: &str,
    ) -> StorageResult<Self> {
        generics::generic_find_one::<<Self as HasTable>::Table, _, _>(
            conn,
            dsl::event_id.eq(event_id.to_owned()),
        )
        .await
    }

    pub async fn find_by_merchant_id_event_id(
        conn: &DatabaseConnectionWithContext<'_>,
        merchant_id: &common_utils::id_type::MerchantId,
        event_id: &str,
    ) -> StorageResult<Self> {
        generics::generic_find_one::<<Self as HasTable>::Table, _, _>(
            conn,
            dsl::merchant_id
                .eq(merchant_id.to_owned())
                .and(dsl::event_id.eq(event_id.to_owned())),
        )
        .await
    }

    pub async fn find_by_merchant_id_idempotent_event_id(
        conn: &DatabaseConnectionWithContext<'_>,
        merchant_id: &common_utils::id_type::MerchantId,
        idempotent_event_id: &str,
    ) -> StorageResult<Self> {
        generics::generic_find_one::<<Self as HasTable>::Table, _, _>(
            conn,
            dsl::merchant_id
                .eq(merchant_id.to_owned())
                .and(dsl::idempotent_event_id.eq(idempotent_event_id.to_owned())),
        )
        .await
    }

    pub async fn find_by_initiator_merchant_id_idempotent_event_id(
        conn: &DatabaseConnectionWithContext<'_>,
        initiator_merchant_id: &common_utils::id_type::MerchantId,
        idempotent_event_id: &str,
    ) -> StorageResult<Self> {
        // Fallback on merchant_id for rows with NULL initiator_merchant_id to
        // handle events created during staggered rollout by older code.
        generics::generic_find_one::<<Self as HasTable>::Table, _, _>(
            conn,
            dsl::idempotent_event_id
                .eq(idempotent_event_id.to_owned())
                .and(
                    dsl::initiator_merchant_id
                        .eq(initiator_merchant_id.to_owned())
                        .or(dsl::initiator_merchant_id
                            .is_null()
                            .and(dsl::merchant_id.eq(initiator_merchant_id.to_owned()))),
                ),
        )
        .await
    }

    pub async fn list_initial_attempts_by_merchant_id_primary_object_id(
        conn: &DatabaseConnectionWithContext<'_>,
        merchant_id: &common_utils::id_type::MerchantId,
        primary_object_id: &str,
        event_recipient: Option<common_enums::EventRecipient>,
    ) -> StorageResult<Vec<Self>> {
        let predicate = initial_attempts()
            .and(dsl::merchant_id.eq(merchant_id.to_owned()))
            .and(dsl::primary_object_id.eq(primary_object_id.to_owned()))
            .boxed();
        Self::newest_first(conn, with_recipient(predicate, event_recipient), None, None).await
    }

    pub async fn find_initial_attempt_by_merchant_id_initial_attempt_id(
        conn: &DatabaseConnectionWithContext<'_>,
        merchant_id: &common_utils::id_type::MerchantId,
        initial_attempt_id: &str,
    ) -> StorageResult<Option<Self>> {
        let predicate = dsl::merchant_id
            .eq(merchant_id.to_owned())
            .and(dsl::event_id.eq(initial_attempt_id.to_owned()));

        let result =
            generics::generic_find_one::<<Self as HasTable>::Table, _, _>(conn, predicate).await;

        match result {
            Ok(event) => Ok(Some(event)),
            Err(err) => match err.current_context() {
                DatabaseError::NotFound => Ok(None),
                _ => Err(err).attach_printable("Error finding event by initial_attempt_id"),
            },
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub async fn list_initial_attempts_by_merchant_id_constraints(
        conn: &DatabaseConnectionWithContext<'_>,
        merchant_id: &common_utils::id_type::MerchantId,
        created_after: time::PrimitiveDateTime,
        created_before: time::PrimitiveDateTime,
        limit: Option<i64>,
        offset: Option<i64>,
        event_types: HashSet<common_enums::EventType>,
        is_delivered: Option<bool>,
        event_recipient: Option<common_enums::EventRecipient>,
    ) -> StorageResult<Vec<Self>> {
        let predicate = initial_attempts()
            .and(dsl::merchant_id.eq(merchant_id.to_owned()))
            .boxed();
        let predicate = with_constraints(
            predicate,
            None,
            created_after,
            created_before,
            event_types,
            is_delivered,
            event_recipient,
        );
        Self::newest_first(conn, predicate, limit, offset).await
    }

    pub async fn list_by_merchant_id_initial_attempt_id(
        conn: &DatabaseConnectionWithContext<'_>,
        merchant_id: &common_utils::id_type::MerchantId,
        initial_attempt_id: &str,
        event_recipient: Option<common_enums::EventRecipient>,
    ) -> StorageResult<Vec<Self>> {
        let predicate = dsl::merchant_id
            .eq(merchant_id.to_owned())
            .and(dsl::initial_attempt_id.eq(initial_attempt_id.to_owned()))
            .boxed();
        Self::newest_first(conn, with_recipient(predicate, event_recipient), None, None).await
    }

    pub async fn list_initial_attempts_by_initiator_merchant_id_primary_object_id(
        conn: &DatabaseConnectionWithContext<'_>,
        initiator_merchant_id: &common_utils::id_type::MerchantId,
        primary_object_id: &str,
        profile_id: Option<common_utils::id_type::ProfileId>,
        recipient: Option<common_enums::EventRecipient>,
    ) -> StorageResult<Vec<Self>> {
        let predicate = initial_attempts()
            .and(initiated_by(initiator_merchant_id))
            .and(dsl::primary_object_id.eq(primary_object_id.to_owned()))
            .boxed();
        let mut predicate = with_recipient(predicate, recipient);

        if let Some(profile_id) = profile_id {
            predicate = predicate
                .and(dsl::business_profile_id.eq(profile_id))
                .boxed();
        }

        Self::newest_first(conn, predicate, None, None)
            .await
            .attach_printable(
                "Error filtering initial events by initiator merchant ID and primary object ID",
            )
    }

    #[allow(clippy::too_many_arguments)]
    pub async fn list_initial_attempts_by_initiator_merchant_id_constraints(
        conn: &DatabaseConnectionWithContext<'_>,
        initiator_merchant_id: &common_utils::id_type::MerchantId,
        created_after: time::PrimitiveDateTime,
        created_before: time::PrimitiveDateTime,
        limit: Option<i64>,
        offset: Option<i64>,
        event_types: HashSet<common_enums::EventType>,
        is_delivered: Option<bool>,
        event_recipient: Option<common_enums::EventRecipient>,
    ) -> StorageResult<Vec<Self>> {
        let predicate = initial_attempts()
            .and(initiated_by(initiator_merchant_id))
            .boxed();
        let predicate = with_constraints(
            predicate,
            None,
            created_after,
            created_before,
            event_types,
            is_delivered,
            event_recipient,
        );
        Self::newest_first(conn, predicate, limit, offset).await
    }

    pub async fn list_by_initiator_merchant_id_initial_attempt_id(
        conn: &DatabaseConnectionWithContext<'_>,
        initial_attempt_id: &str,
        initiator_merchant_id: &common_utils::id_type::MerchantId,
        event_recipient: Option<common_enums::EventRecipient>,
    ) -> StorageResult<Vec<Self>> {
        let predicate = dsl::initial_attempt_id
            .eq(initial_attempt_id.to_owned())
            .and(initiated_by(initiator_merchant_id))
            .boxed();
        Self::newest_first(conn, with_recipient(predicate, event_recipient), None, None).await
    }

    pub async fn list_initial_attempts_by_profile_id_primary_object_id(
        conn: &DatabaseConnectionWithContext<'_>,
        profile_id: &common_utils::id_type::ProfileId,
        primary_object_id: &str,
        event_recipient: Option<common_enums::EventRecipient>,
    ) -> StorageResult<Vec<Self>> {
        let predicate = initial_attempts()
            .and(dsl::business_profile_id.eq(profile_id.to_owned()))
            .and(dsl::primary_object_id.eq(primary_object_id.to_owned()))
            .boxed();
        Self::newest_first(conn, with_recipient(predicate, event_recipient), None, None).await
    }

    pub async fn find_initial_attempt_by_profile_id_initial_attempt_id(
        conn: &DatabaseConnectionWithContext<'_>,
        profile_id: &common_utils::id_type::ProfileId,
        initial_attempt_id: &str,
    ) -> StorageResult<Option<Self>> {
        let predicate = dsl::business_profile_id
            .eq(profile_id.to_owned())
            .and(dsl::event_id.eq(initial_attempt_id.to_owned()));

        let result =
            generics::generic_find_one::<<Self as HasTable>::Table, _, _>(conn, predicate).await;

        match result {
            Ok(event) => Ok(Some(event)),
            Err(err) => match err.current_context() {
                DatabaseError::NotFound => Ok(None),
                _ => Err(err).attach_printable("Error finding event by initial_attempt_id"),
            },
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub async fn list_initial_attempts_by_profile_id_constraints(
        conn: &DatabaseConnectionWithContext<'_>,
        profile_id: &common_utils::id_type::ProfileId,
        created_after: time::PrimitiveDateTime,
        created_before: time::PrimitiveDateTime,
        limit: Option<i64>,
        offset: Option<i64>,
        event_types: HashSet<common_enums::EventType>,
        is_delivered: Option<bool>,
        event_recipient: Option<common_enums::EventRecipient>,
    ) -> StorageResult<Vec<Self>> {
        let predicate = initial_attempts()
            .and(dsl::business_profile_id.eq(profile_id.to_owned()))
            .boxed();
        let predicate = with_constraints(
            predicate,
            None,
            created_after,
            created_before,
            event_types,
            is_delivered,
            event_recipient,
        );
        Self::newest_first(conn, predicate, limit, offset).await
    }

    pub async fn list_by_profile_id_initial_attempt_id(
        conn: &DatabaseConnectionWithContext<'_>,
        profile_id: &common_utils::id_type::ProfileId,
        initial_attempt_id: &str,
    ) -> StorageResult<Vec<Self>> {
        generics::generic_filter::<<Self as HasTable>::Table, _, _, _>(
            conn,
            dsl::business_profile_id
                .eq(profile_id.to_owned())
                .and(dsl::initial_attempt_id.eq(initial_attempt_id.to_owned())),
            None,
            None,
            Some(dsl::created_at.desc()),
        )
        .await
    }

    pub async fn update_by_event_id(
        conn: &DatabaseConnectionWithContext<'_>,
        event_id: &str,
        event: EventUpdateInternal,
    ) -> StorageResult<Self> {
        generics::generic_update_with_unique_predicate_get_result::<
            <Self as HasTable>::Table,
            _,
            _,
            _,
        >(conn, dsl::event_id.eq(event_id.to_owned()), event)
        .await
    }

    pub async fn update_by_merchant_id_event_id(
        conn: &DatabaseConnectionWithContext<'_>,
        merchant_id: &common_utils::id_type::MerchantId,
        event_id: &str,
        event: EventUpdateInternal,
    ) -> StorageResult<Self> {
        generics::generic_update_with_unique_predicate_get_result::<
            <Self as HasTable>::Table,
            _,
            _,
            _,
        >(
            conn,
            dsl::merchant_id
                .eq(merchant_id.to_owned())
                .and(dsl::event_id.eq(event_id.to_owned())),
            event,
        )
        .await
    }

    /// Events matching `predicate`, newest first, one page at a time.
    async fn newest_first(
        conn: &DatabaseConnectionWithContext<'_>,
        predicate: EventPredicate,
        limit: Option<i64>,
        offset: Option<i64>,
    ) -> StorageResult<Vec<Self>> {
        // Query returns empty Vec when no records are found
        Self::filter_ordered(conn, predicate, dsl::created_at.desc(), limit, offset)
            .await
            .attach_printable("Error filtering events by constraints")
    }

    async fn count(
        conn: &DatabaseConnectionWithContext<'_>,
        predicate: EventPredicate,
    ) -> StorageResult<i64> {
        let count = Self::count_matching(conn, predicate)
            .await
            .attach_printable("Error counting events by constraints")?;
        i64::try_from(count)
            .change_context(DatabaseError::Others)
            .attach_printable("Event count does not fit in an i64")
    }

    #[allow(clippy::too_many_arguments)]
    pub async fn count_initial_attempts_by_constraints(
        conn: &DatabaseConnectionWithContext<'_>,
        merchant_id: &common_utils::id_type::MerchantId,
        profile_id: Option<common_utils::id_type::ProfileId>,
        created_after: time::PrimitiveDateTime,
        created_before: time::PrimitiveDateTime,
        event_types: HashSet<common_enums::EventType>,
        is_delivered: Option<bool>,
        event_recipient: Option<common_enums::EventRecipient>,
    ) -> StorageResult<i64> {
        let predicate = initial_attempts()
            .and(dsl::merchant_id.eq(merchant_id.to_owned()))
            .boxed();
        let predicate = with_constraints(
            predicate,
            profile_id,
            created_after,
            created_before,
            event_types,
            is_delivered,
            event_recipient,
        );
        Self::count(conn, predicate).await
    }

    pub async fn count_initial_attempts_by_profile_id_constraints(
        conn: &DatabaseConnectionWithContext<'_>,
        profile_id: &common_utils::id_type::ProfileId,
        created_after: time::PrimitiveDateTime,
        created_before: time::PrimitiveDateTime,
        event_types: HashSet<common_enums::EventType>,
        is_delivered: Option<bool>,
        event_recipient: Option<common_enums::EventRecipient>,
    ) -> StorageResult<i64> {
        let predicate = initial_attempts()
            .and(dsl::business_profile_id.eq(profile_id.to_owned()))
            .boxed();
        let predicate = with_constraints(
            predicate,
            None,
            created_after,
            created_before,
            event_types,
            is_delivered,
            event_recipient,
        );
        Self::count(conn, predicate)
            .await
            .attach_printable("Error counting events by profile_id constraints")
    }

    #[allow(clippy::too_many_arguments)]
    pub async fn count_initial_attempts_by_initiator_merchant_id_constraints(
        conn: &DatabaseConnectionWithContext<'_>,
        initiator_merchant_id: &common_utils::id_type::MerchantId,
        profile_id: Option<common_utils::id_type::ProfileId>,
        created_after: time::PrimitiveDateTime,
        created_before: time::PrimitiveDateTime,
        event_types: HashSet<common_enums::EventType>,
        is_delivered: Option<bool>,
        event_recipient: Option<common_enums::EventRecipient>,
    ) -> StorageResult<i64> {
        let predicate = initial_attempts()
            .and(initiated_by(initiator_merchant_id))
            .boxed();
        let predicate = with_constraints(
            predicate,
            profile_id,
            created_after,
            created_before,
            event_types,
            is_delivered,
            event_recipient,
        );
        Self::count(conn, predicate).await
    }
}

type EventPredicate = BoxedPred<<Event as HasTable>::Table>;

/// Initial attempts only: an initial attempt is its own `initial_attempt_id`.
fn initial_attempts() -> EventPredicate {
    dsl::event_id
        .eq_nullable_column(dsl::initial_attempt_id)
        .boxed()
}

/// Events initiated by `initiator_merchant_id`. Falls back on merchant_id for rows with NULL
/// initiator_merchant_id to handle events created during staggered rollout by older code. This
/// fallback is correct for standard merchants where merchant_id equals the webhook recipient.
fn initiated_by(initiator_merchant_id: &common_utils::id_type::MerchantId) -> EventPredicate {
    dsl::initiator_merchant_id
        .eq(initiator_merchant_id.to_owned())
        .or(dsl::initiator_merchant_id
            .is_null()
            .and(dsl::merchant_id.eq(initiator_merchant_id.to_owned())))
        .boxed()
}

fn with_constraints(
    mut predicate: EventPredicate,
    profile_id: Option<common_utils::id_type::ProfileId>,
    created_after: time::PrimitiveDateTime,
    created_before: time::PrimitiveDateTime,
    event_types: HashSet<common_enums::EventType>,
    is_delivered: Option<bool>,
    event_recipient: Option<common_enums::EventRecipient>,
) -> EventPredicate {
    if let Some(profile_id) = profile_id {
        predicate = predicate
            .and(dsl::business_profile_id.eq(profile_id))
            .boxed();
    }

    predicate = predicate
        .and(dsl::created_at.ge(created_after))
        .and(dsl::created_at.le(created_before))
        .boxed();

    if !event_types.is_empty() {
        predicate = predicate.and(dsl::event_type.eq_any(event_types)).boxed();
    }

    if let Some(is_delivered) = is_delivered {
        predicate = predicate
            .and(dsl::is_overall_delivery_successful.eq(is_delivered))
            .boxed();
    }

    with_recipient(predicate, event_recipient)
}

fn with_recipient(
    predicate: EventPredicate,
    event_recipient: Option<common_enums::EventRecipient>,
) -> EventPredicate {
    match event_recipient {
        Some(common_enums::EventRecipient::Merchant) => predicate
            .and(
                dsl::recipient
                    .eq(common_enums::EventRecipient::Merchant.to_string())
                    .or(
                        dsl::recipient.is_null(), // Treat NULL recipient as Merchant for backward compatibility
                    ),
            )
            .boxed(),
        Some(common_enums::EventRecipient::Connector) => predicate
            .and(dsl::recipient.eq(common_enums::EventRecipient::Connector.to_string()))
            .boxed(),
        None => predicate,
    }
}
