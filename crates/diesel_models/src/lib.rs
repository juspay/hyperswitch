pub mod address;
pub mod api_keys;
pub mod batch_blocklist_job;
pub mod blocklist_lookup;
pub mod business_profile;
pub mod capture;
pub mod card_issuer;
pub mod cards_info;
pub mod configs;
#[cfg(feature = "v2")]
pub mod revenue_recovery_payment_processor_token;
#[cfg(feature = "v2")]
pub mod revenue_recovery_retry_stats;

pub mod authentication;
pub mod authorization;
pub mod blocklist;
pub mod blocklist_fingerprint;
pub mod callback_mapper;
pub mod client_secret;
pub mod customers;
pub mod dispute;
pub mod dynamic_routing_stats;
pub mod enums;
pub mod errors;
pub mod events;
pub mod file;
#[allow(unused)]
pub mod fraud_check;
pub mod generic_link;
pub mod gsm;
pub mod hierarchical_resource;
pub mod invoice;
#[cfg(feature = "kv_store")]
pub mod kv;
pub mod list;
pub mod locker_mock_up;
pub mod mandate;
pub mod merchant_account;
pub mod merchant_connector_account;
pub mod merchant_key_store;
pub mod organization;
pub mod payment_attempt;
pub mod payment_intent;
pub mod payment_link;
pub mod payment_method;
pub mod payout_attempt;
pub mod payouts;
pub mod process_tracker;
pub mod query;
pub mod refund;
pub mod relay;
pub mod reverse_lookup;
pub mod role;
pub mod routing_algorithm;
pub mod subscription;
pub mod types;
pub mod unified_translations;

#[cfg(feature = "v2")]
pub mod payment_methods_session;

#[allow(unused_qualifications)]
pub mod schema;
#[allow(unused_qualifications)]
pub mod schema_v2;

pub mod user;
pub mod user_authentication_method;
pub mod user_key_store;
pub mod user_role;

use std::sync::Arc;

use common_utils::external_service::ExternalServiceEventEmitter;
use diesel_impl::{DieselArray, OptionalDieselArray};
#[cfg(feature = "v2")]
use diesel_impl::{RequiredFromNullable, RequiredFromNullableWithDefault};

pub type StorageResult<T> = error_stack::Result<T, errors::DatabaseError>;

/// The MongoDB connection behind the `mongo` feature, for the crates that set it up at start.
#[cfg(feature = "mongo")]
pub use mongo_interface;

/// The concrete diesel connection type every pg pool in the workspace is built
/// over. Under `deja` it is a delegating wrapper that captures each result
/// row's wire bytes before `FromSql` consumes them; feature-off it is exactly
/// `diesel::PgConnection`.
///
/// Under `mongo` it is `mongo_interface::MongoConnection`, which still presents the PostgreSQL
/// backend to Diesel but runs each statement on MongoDB. Every pool and query in the workspace
/// refers to this alias, so nothing else changes.
///
/// `deja` and `mongo` can be enabled together: Deja's wrapper is generic over the connection it
/// records, so it wraps the MongoDB connection the same way it wraps the PostgreSQL one.
#[cfg(all(feature = "deja", feature = "mongo"))]
pub type DejaPgConnection = deja::DejaLoadConnection<mongo_interface::MongoConnection>;
#[cfg(all(feature = "deja", not(feature = "mongo")))]
pub type DejaPgConnection = deja::DejaLoadConnection<diesel::PgConnection>;
#[cfg(all(feature = "mongo", not(feature = "deja")))]
pub type DejaPgConnection = mongo_interface::MongoConnection;
#[cfg(not(any(feature = "deja", feature = "mongo")))]
pub type DejaPgConnection = diesel::PgConnection;

pub type RawPgConnection = async_bb8_diesel::Connection<DejaPgConnection>;
pub type PgPooledConn = async_bb8_diesel::Connection<DejaPgConnection>;

/// A connection held for one piece of work.
///
/// On PostgreSQL it is leased from a `bb8` pool and returned to it when dropped.
///
/// Under `mongo` it is a connection of its own, made for this piece of work and dropped with
/// it; see [`DirectConnection`].
#[cfg(not(feature = "mongo"))]
pub type LeasedConnection<'pool> =
    bb8::PooledConnection<'pool, async_bb8_diesel::ConnectionManager<DejaPgConnection>>;
#[cfg(feature = "mongo")]
pub type LeasedConnection<'pool> = DirectConnection<'pool>;

/// Why a connection could not be had.
#[cfg(not(feature = "mongo"))]
pub type LeaseError = bb8::RunError<async_bb8_diesel::ConnectionError>;
#[cfg(feature = "mongo")]
pub type LeaseError = diesel::ConnectionError;

/// A MongoDB connection made for one piece of work, with no pool in front of it.
///
/// A `MongoConnection` opens no socket. It is a handle onto one MongoDB client that the whole
/// process shares, and that client keeps the sockets, opens more under load up to its own
/// limit, and makes a statement wait when all are busy. A second pool in front of it has
/// nothing left to ration. It only added a queue with a size and a time limit of its own, and
/// before every lease a `ping` to the database, sent one at a time for the whole pool.
///
/// So each piece of work makes its handle here, which costs a few microseconds, and the
/// MongoDB client alone decides how many statements run at once. The lifetime is the one a
/// pool lease would carry, so query signatures are the same on both databases.
#[cfg(feature = "mongo")]
pub struct DirectConnection<'pool> {
    connection: RawPgConnection,
    pool: std::marker::PhantomData<&'pool ()>,
}

#[cfg(feature = "mongo")]
impl DirectConnection<'_> {
    /// Make a connection from the URL a pool would have been given.
    pub fn establish(database_url: &str) -> Result<Self, LeaseError> {
        use diesel::Connection;
        Ok(Self {
            connection: RawPgConnection::new(DejaPgConnection::establish(database_url)?),
            pool: std::marker::PhantomData,
        })
    }
}

#[cfg(feature = "mongo")]
impl std::ops::Deref for DirectConnection<'_> {
    type Target = RawPgConnection;

    fn deref(&self) -> &Self::Target {
        &self.connection
    }
}

#[cfg(feature = "mongo")]
impl std::ops::DerefMut for DirectConnection<'_> {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.connection
    }
}

/// A connection held for one piece of work, along with the request context that queries run on
/// it are attributed to. The connection is given up when this value is dropped: returned to
/// its pool on PostgreSQL, closed on MongoDB.
///
/// Every query in this crate is issued through this type, so a query cannot be run without first
/// stating whether a request context exists for it.
///
/// The lease borrows the pool it was acquired from through `bb8::Pool::get`, so this wrapper
/// cannot outlive that pool. The pool lifetime is carried through query signatures in this crate.
pub struct DatabaseConnectionWithContext<'pool> {
    connection: LeasedConnection<'pool>,
    request_id: Option<String>,
    event_emitter: Arc<dyn ExternalServiceEventEmitter>,
    read_ledger: Option<Arc<common_utils::read_ledger::ReadLedger>>,
    /// Set when a query on this connection lost to a concurrent transaction. See
    /// `transaction_async_with_retry`.
    #[cfg(feature = "mongo")]
    transaction_conflict: std::sync::atomic::AtomicBool,
}

impl<'pool> DatabaseConnectionWithContext<'pool> {
    pub fn new(
        connection: LeasedConnection<'pool>,
        request_id: Option<String>,
        event_emitter: Arc<dyn ExternalServiceEventEmitter>,
        read_ledger: Option<Arc<common_utils::read_ledger::ReadLedger>>,
    ) -> Self {
        Self {
            connection,
            request_id,
            event_emitter,
            read_ledger,
            #[cfg(feature = "mongo")]
            transaction_conflict: std::sync::atomic::AtomicBool::new(false),
        }
    }

    #[cfg(feature = "mongo")]
    pub(crate) fn set_transaction_conflict(&self, seen: bool) {
        self.transaction_conflict
            .store(seen, std::sync::atomic::Ordering::Relaxed);
    }

    #[cfg(feature = "mongo")]
    pub(crate) fn saw_transaction_conflict(&self) -> bool {
        self.transaction_conflict
            .load(std::sync::atomic::Ordering::Relaxed)
    }

    pub fn request_id(&self) -> Option<&str> {
        self.request_id.as_deref()
    }

    pub fn event_emitter(&self) -> &dyn ExternalServiceEventEmitter {
        self.event_emitter.as_ref()
    }

    /// The read ledger of the session behind this call, absent for background
    /// work that is not a session.
    pub fn read_ledger(&self) -> Option<&common_utils::read_ledger::ReadLedger> {
        self.read_ledger.as_deref()
    }
}

#[cfg(feature = "v2")]
pub use self::client_secret::*;
pub use self::{
    address::*, api_keys::*, callback_mapper::*, capture::*, cards_info::*, configs::*,
    customers::*, dispute::*, events::*, file::*, generic_link::*, locker_mock_up::*, mandate::*,
    merchant_account::*, merchant_connector_account::*, payment_attempt::*, payment_intent::*,
    payment_method::*, payout_attempt::*, payouts::*, process_tracker::*, refund::*,
    reverse_lookup::*, user_authentication_method::*,
};
/// The types and implementations provided by this module are required for the schema generated by
/// `diesel_cli` 2.0 to work with the types defined in Rust code. This is because
/// [`diesel`][diesel] 2.0 [changed the nullability of array elements][diesel-2.0-array-nullability],
/// which causes [`diesel`][diesel] to deserialize arrays as `Vec<Option<T>>`. To prevent declaring
/// array elements as `Option<T>`, this module provides types and implementations to deserialize
/// arrays as `Vec<T>`, considering only non-null values (`Some(T)`) among the deserialized
/// `Option<T>` values.
///
/// [diesel-2.0-array-nullability]: https://diesel.rs/guides/migration_guide.html#2-0-0-nullability-of-array-elements
#[doc(hidden)]
pub(crate) mod diesel_impl {
    #[cfg(feature = "v2")]
    use common_utils::{id_type, types};
    use diesel::{
        deserialize::FromSql,
        pg::Pg,
        sql_types::{Array, Nullable},
        Queryable,
    };

    #[cfg(feature = "v2")]
    use crate::enums;

    pub struct DieselArray<T>(Vec<Option<T>>);

    impl<T> From<DieselArray<T>> for Vec<T> {
        fn from(array: DieselArray<T>) -> Self {
            array.0.into_iter().flatten().collect()
        }
    }

    impl<T, U> Queryable<Array<Nullable<U>>, Pg> for DieselArray<T>
    where
        T: FromSql<U, Pg>,
        Vec<Option<T>>: FromSql<Array<Nullable<U>>, Pg>,
    {
        type Row = Vec<Option<T>>;

        fn build(row: Self::Row) -> diesel::deserialize::Result<Self> {
            Ok(Self(row))
        }
    }

    pub struct OptionalDieselArray<T>(Option<Vec<Option<T>>>);

    impl<T> From<OptionalDieselArray<T>> for Option<Vec<T>> {
        fn from(option_array: OptionalDieselArray<T>) -> Self {
            option_array
                .0
                .map(|array| array.into_iter().flatten().collect())
        }
    }

    impl<T, U> Queryable<Nullable<Array<Nullable<U>>>, Pg> for OptionalDieselArray<T>
    where
        Option<Vec<Option<T>>>: FromSql<Nullable<Array<Nullable<U>>>, Pg>,
    {
        type Row = Option<Vec<Option<T>>>;

        fn build(row: Self::Row) -> diesel::deserialize::Result<Self> {
            Ok(Self(row))
        }
    }
    #[cfg(feature = "v2")]
    /// If the DB value is null, this wrapper will return an error when deserializing.
    ///
    /// This is useful when you want to ensure that a field is always present, even if the database
    /// value is NULL. If the database column contains a NULL value, an error will be returned.
    pub struct RequiredFromNullable<T>(T);

    #[cfg(feature = "v2")]
    impl<T> RequiredFromNullable<T> {
        /// Extracts the inner value from the wrapper
        pub fn into_inner(self) -> T {
            self.0
        }
    }

    #[cfg(feature = "v2")]
    impl<T, ST, DB> Queryable<Nullable<ST>, DB> for RequiredFromNullable<T>
    where
        DB: diesel::backend::Backend,
        T: Queryable<ST, DB>,
        Option<T::Row>: FromSql<Nullable<ST>, DB>,
        ST: diesel::sql_types::SingleValue,
    {
        type Row = Option<T::Row>;

        fn build(row: Self::Row) -> diesel::deserialize::Result<Self> {
            match row {
                Some(inner_row) => {
                    let value = T::build(inner_row)?;
                    Ok(Self(value))
                }
                None => Err("Cannot deserialize NULL value for required field. Check if the database column that should not be NULL contains a NULL value.".into()),
            }
        }
    }

    #[cfg(feature = "v2")]
    /// If the DB value is null, this wrapper will provide a default value for the type `T`.
    ///
    /// This is useful when you want to ensure that a field is always present, even if the database
    /// value is NULL. The default value is provided by the `Default` trait implementation of `T`.
    pub struct RequiredFromNullableWithDefault<T>(T);
    #[cfg(feature = "v2")]
    impl<T> RequiredFromNullableWithDefault<T> {
        /// Extracts the inner value from the wrapper
        pub fn into_inner(self) -> T {
            self.0
        }
    }
    #[cfg(feature = "v2")]
    impl<T, ST, DB> Queryable<Nullable<ST>, DB> for RequiredFromNullableWithDefault<T>
    where
        DB: diesel::backend::Backend,
        T: Queryable<ST, DB>,
        T: Default,
        Option<T::Row>: FromSql<Nullable<ST>, DB>,
        ST: diesel::sql_types::SingleValue,
    {
        type Row = Option<T::Row>;

        fn build(row: Self::Row) -> diesel::deserialize::Result<Self> {
            match row {
                Some(inner_row) => {
                    let value = T::build(inner_row)?;
                    Ok(Self(value))
                }
                None => Ok(Self(T::default())),
            }
        }
    }

    #[cfg(feature = "v2")]
    /// Macro to implement From trait for types wrapped in RequiredFromNullable
    #[macro_export]
    macro_rules! impl_from_required_from_nullable {
        ($($type:ty),* $(,)?) => {
            $(
                impl From<$crate::RequiredFromNullable<$type>> for $type {
                    fn from(wrapper: $crate::RequiredFromNullable<$type>) -> Self {
                        wrapper.into_inner()
                    }
                }
            )*
        };
    }

    #[cfg(feature = "v2")]
    /// Macro to implement From trait for types wrapped in RequiredFromNullableWithDefault
    #[macro_export]
    macro_rules! impl_from_required_from_nullable_with_default {
        ($($type:ty),* $(,)?) => {
            $(
                impl From<$crate::RequiredFromNullableWithDefault<$type>> for $type {
                    fn from(wrapper: $crate::RequiredFromNullableWithDefault<$type>) -> Self {
                        wrapper.into_inner()
                    }
                }
            )*
        };
    }
    #[cfg(feature = "v2")]
    crate::impl_from_required_from_nullable_with_default!(enums::DeleteStatus);

    #[cfg(feature = "v2")]
    crate::impl_from_required_from_nullable!(
        enums::AuthenticationType,
        types::MinorUnit,
        enums::PaymentMethod,
        enums::Currency,
        id_type::ProfileId,
        time::PrimitiveDateTime,
        id_type::RefundReferenceId,
    );
}

pub(crate) mod metrics {
    use router_env::{counter_metric, global_meter, histogram_metric_f64};

    global_meter!(GLOBAL_METER, "ROUTER_API");

    counter_metric!(DATABASE_CALLS_COUNT, GLOBAL_METER);
    counter_metric!(DUPLICATE_DB_READ_COUNT, GLOBAL_METER);
    histogram_metric_f64!(DATABASE_CALL_TIME, GLOBAL_METER);
}

#[cfg(feature = "tokenization_v2")]
pub mod tokenization;
