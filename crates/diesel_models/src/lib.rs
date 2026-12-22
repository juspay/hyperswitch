// shortcut: update-changeset structs are only read by the Postgres query code; drop this allow once
// a non-Postgres store (MongoStore) consumes them.
#![cfg_attr(not(feature = "postgres"), allow(dead_code))]

pub mod address;
pub mod api_keys;
#[cfg(any(feature = "postgres", feature = "mongodb"))]
pub mod backend;
pub mod batch_blocklist_job;
pub mod blocklist_lookup;
pub mod business_profile;
pub mod capture;
pub mod card_issuer;
pub mod cards_info;
pub mod configs;
#[cfg(feature = "mongodb")]
pub mod mongo;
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
#[cfg(any(feature = "postgres", feature = "mongodb"))]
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

#[cfg(feature = "postgres")]
#[allow(unused_qualifications)]
pub mod schema;
#[cfg(feature = "postgres")]
#[allow(unused_qualifications)]
pub mod schema_v2;

pub mod user;
pub mod user_authentication_method;
pub mod user_key_store;
pub mod user_role;

#[cfg(any(feature = "postgres", feature = "mongodb"))]
use std::sync::Arc;

#[cfg(any(feature = "postgres", feature = "mongodb"))]
use common_utils::external_service::ExternalServiceEventEmitter;
#[cfg(feature = "postgres")]
use diesel_impl::{DieselArray, OptionalDieselArray};
#[cfg(all(feature = "v2", feature = "postgres"))]
use diesel_impl::{RequiredFromNullable, RequiredFromNullableWithDefault};

pub type StorageResult<T> = error_stack::Result<T, errors::DatabaseError>;

/// The concrete diesel connection type every pg pool in the workspace is built
/// over. Under `deja` it is a delegating wrapper that captures each result
/// row's wire bytes before `FromSql` consumes them; feature-off it is exactly
/// `diesel::PgConnection`.
#[cfg(all(feature = "postgres", feature = "deja"))]
pub type DejaPgConnection = deja::DejaLoadConnection<diesel::PgConnection>;
#[cfg(all(feature = "postgres", not(feature = "deja")))]
pub type DejaPgConnection = diesel::PgConnection;

#[cfg(feature = "postgres")]
pub type RawPgConnection = async_bb8_diesel::Connection<DejaPgConnection>;
#[cfg(feature = "postgres")]
pub type PgPooledConn = async_bb8_diesel::Connection<DejaPgConnection>;

/// A connection leased from a database pool, along with the request context that queries run on
/// it are attributed to. The connection is returned to the pool when this value is dropped.
///
/// Every query in this crate is issued through this type, so a query cannot be run without first
/// stating whether a request context exists for it.
///
/// The lease borrows the pool it was acquired from through `bb8::Pool::get`, so this wrapper
/// cannot outlive that pool. The pool lifetime is carried through query signatures in this crate.
#[cfg(any(feature = "postgres", feature = "mongodb"))]
pub struct DatabaseConnectionWithContext<'pool> {
    connection: Connection<'pool>,
    request_id: Option<String>,
    event_emitter: Arc<dyn ExternalServiceEventEmitter>,
    read_ledger: Option<Arc<common_utils::read_ledger::ReadLedger>>,
}

/// The store a [`DatabaseConnectionWithContext`] runs its queries on.
#[cfg(any(feature = "postgres", feature = "mongodb"))]
enum Connection<'pool> {
    #[cfg(feature = "postgres")]
    Postgres(bb8::PooledConnection<'pool, async_bb8_diesel::ConnectionManager<DejaPgConnection>>),
    #[cfg(feature = "mongodb")]
    Mongo(Box<mongo::MongoConnection>),
    /// Holds the pool lifetime when only MongoDB is compiled in.
    #[cfg(not(feature = "postgres"))]
    #[allow(dead_code)]
    Never(
        std::convert::Infallible,
        std::marker::PhantomData<&'pool ()>,
    ),
}

#[cfg(any(feature = "postgres", feature = "mongodb"))]
impl<'pool> DatabaseConnectionWithContext<'pool> {
    #[cfg(feature = "postgres")]
    pub fn new(
        connection: bb8::PooledConnection<
            'pool,
            async_bb8_diesel::ConnectionManager<DejaPgConnection>,
        >,
        request_id: Option<String>,
        event_emitter: Arc<dyn ExternalServiceEventEmitter>,
        read_ledger: Option<Arc<common_utils::read_ledger::ReadLedger>>,
    ) -> Self {
        Self {
            connection: Connection::Postgres(connection),
            request_id,
            event_emitter,
            read_ledger,
        }
    }

    /// A connection whose queries run on MongoDB.
    #[cfg(feature = "mongodb")]
    pub fn new_mongo(
        connection: mongo::MongoConnection,
        request_id: Option<String>,
        event_emitter: Arc<dyn ExternalServiceEventEmitter>,
        read_ledger: Option<Arc<common_utils::read_ledger::ReadLedger>>,
    ) -> Self {
        Self {
            connection: Connection::Mongo(Box::new(connection)),
            request_id,
            event_emitter,
            read_ledger,
        }
    }

    /// The MongoDB connection, when queries run on MongoDB.
    #[cfg(feature = "mongodb")]
    pub(crate) fn mongo(&self) -> Option<&mongo::MongoConnection> {
        match &self.connection {
            Connection::Mongo(connection) => Some(connection),
            #[cfg(feature = "postgres")]
            Connection::Postgres(_) => None,
            #[cfg(not(feature = "postgres"))]
            Connection::Never(never, _) => match *never {},
        }
    }

    /// The MongoDB connection: without Postgres every connection is one.
    #[cfg(not(feature = "postgres"))]
    pub(crate) fn mongo_only(&self) -> &mongo::MongoConnection {
        match &self.connection {
            Connection::Mongo(connection) => connection,
            Connection::Never(never, _) => match *never {},
        }
    }

    /// Whether queries run on MongoDB, for the joins a caller writes once per backend.
    #[cfg(feature = "mongodb")]
    pub fn is_mongo(&self) -> bool {
        self.mongo().is_some()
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
#[cfg(feature = "postgres")]
#[doc(hidden)]
pub(crate) mod diesel_impl {
    #[cfg(feature = "v2")]
    use common_utils::{id_type, types};
    #[cfg(feature = "postgres")]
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

#[cfg(any(feature = "postgres", feature = "mongodb"))]
pub(crate) mod metrics {
    use router_env::{counter_metric, global_meter, histogram_metric_f64};

    global_meter!(GLOBAL_METER, "ROUTER_API");

    counter_metric!(DATABASE_CALLS_COUNT, GLOBAL_METER);
    counter_metric!(DUPLICATE_DB_READ_COUNT, GLOBAL_METER);
    histogram_metric_f64!(DATABASE_CALL_TIME, GLOBAL_METER);
}

#[cfg(feature = "tokenization_v2")]
pub mod tokenization;
