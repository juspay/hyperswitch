//! The generic query helpers when only MongoDB is compiled in: the same names, generic parameters
//! and results as the Postgres ones, so the query functions built on them are unchanged.

use error_stack::ResultExt;

use super::{table_name, to_optional};
use crate::{
    backend::{Changes, InsertRows, Ordering, Predicate, Row, Ser, Value},
    errors,
    mongo::{exec, MongoConnection},
    DatabaseConnectionWithContext, StorageResult,
};

/// Without Postgres every connection is a MongoDB one.
pub(crate) fn mongo<'a>(conn: &'a DatabaseConnectionWithContext<'_>) -> &'a MongoConnection {
    conn.mongo_only()
}

/// The error of a query's Postgres arm, which no connection reaches without Postgres: each such
/// query returns early on its MongoDB connection.
pub(crate) fn no_postgres() -> error_stack::Report<errors::DatabaseError> {
    error_stack::report!(errors::DatabaseError::Others)
        .attach_printable("this build has no Postgres; the query was expected to run on MongoDB")
}

/// The error of a query that has no MongoDB form yet, as a build with Postgres reports it.
pub(crate) fn no_mongo_form() -> error_stack::Report<errors::DatabaseError> {
    error_stack::report!(errors::DatabaseError::Others)
        .attach_printable("this query has no MongoDB form yet")
}

pub async fn generic_insert<T, V, R>(
    conn: &DatabaseConnectionWithContext<'_>,
    values: V,
) -> StorageResult<R>
where
    T: 'static,
    V: InsertRows + crate::backend::HasTable<Table = T>,
    R: Row,
{
    exec::insert(conn, mongo(conn), table_name::<T>(), values.to_documents()).await
}

pub async fn generic_update<T, V, P>(
    conn: &DatabaseConnectionWithContext<'_>,
    predicate: P,
    values: V,
) -> StorageResult<usize>
where
    T: 'static,
    V: Changes,
    P: Predicate,
{
    exec::update(
        conn,
        mongo(conn),
        table_name::<T>(),
        predicate.mongo_filter(),
        values.to_set(),
    )
    .await
}

pub async fn generic_update_with_results<T, V, P, R>(
    conn: &DatabaseConnectionWithContext<'_>,
    predicate: P,
    values: V,
) -> StorageResult<Vec<R>>
where
    T: 'static,
    V: Changes,
    P: Predicate,
    R: Row,
{
    exec::update_with_results(
        conn,
        mongo(conn),
        table_name::<T>(),
        predicate.mongo_filter(),
        values.to_set(),
    )
    .await
}

pub async fn generic_update_with_unique_predicate_get_result<T, V, P, R>(
    conn: &DatabaseConnectionWithContext<'_>,
    predicate: P,
    values: V,
) -> StorageResult<R>
where
    T: 'static,
    V: Changes,
    P: Predicate,
    R: Row,
{
    let mut rows = generic_update_with_results::<T, _, _, R>(conn, predicate, values).await?;
    match rows.len() {
        0 => Err(errors::DatabaseError::NotFound),
        1 => rows.pop().ok_or(errors::DatabaseError::Others),
        _ => Err(errors::DatabaseError::Others),
    }
    .attach_printable("Maybe not queried using a unique key")
}

pub async fn generic_update_by_id<T, V, Pk, R>(
    conn: &DatabaseConnectionWithContext<'_>,
    id: Pk,
    values: V,
) -> StorageResult<R>
where
    T: 'static,
    V: Changes,
    Pk: Value<Ser>,
    R: Row,
{
    exec::update_by_id(conn, mongo(conn), table_name::<T>(), &id, values.to_set()).await
}

pub async fn generic_delete<T, P>(
    conn: &DatabaseConnectionWithContext<'_>,
    predicate: P,
) -> StorageResult<bool>
where
    T: 'static,
    P: Predicate,
{
    exec::delete(
        conn,
        mongo(conn),
        table_name::<T>(),
        predicate.mongo_filter(),
    )
    .await
}

pub async fn generic_delete_one_with_result<T, P, R>(
    conn: &DatabaseConnectionWithContext<'_>,
    predicate: P,
) -> StorageResult<R>
where
    T: 'static,
    P: Predicate,
    R: Row,
{
    exec::delete_one_with_result(
        conn,
        mongo(conn),
        table_name::<T>(),
        predicate.mongo_filter(),
    )
    .await
}

pub async fn generic_find_by_id<T, Pk, R>(
    conn: &DatabaseConnectionWithContext<'_>,
    id: Pk,
) -> StorageResult<R>
where
    T: 'static,
    Pk: Value<Ser>,
    R: Row,
{
    exec::find_by_id(conn, mongo(conn), table_name::<T>(), &id).await
}

pub async fn generic_find_by_id_optional<T, Pk, R>(
    conn: &DatabaseConnectionWithContext<'_>,
    id: Pk,
) -> StorageResult<Option<R>>
where
    T: 'static,
    Pk: Value<Ser>,
    R: Row,
{
    to_optional(generic_find_by_id::<T, _, _>(conn, id).await)
}

pub async fn generic_find_one<T, P, R>(
    conn: &DatabaseConnectionWithContext<'_>,
    predicate: P,
) -> StorageResult<R>
where
    T: 'static,
    P: Predicate,
    R: Row,
{
    exec::find_one(
        conn,
        mongo(conn),
        table_name::<T>(),
        predicate.mongo_filter(),
    )
    .await
}

pub async fn generic_find_one_optional<T, P, R>(
    conn: &DatabaseConnectionWithContext<'_>,
    predicate: P,
) -> StorageResult<Option<R>>
where
    T: 'static,
    P: Predicate,
    R: Row,
{
    to_optional(generic_find_one::<T, _, _>(conn, predicate).await)
}

pub(in crate::query) async fn generic_filter<T, P, O, R>(
    conn: &DatabaseConnectionWithContext<'_>,
    predicate: P,
    limit: Option<i64>,
    offset: Option<i64>,
    order: Option<O>,
) -> StorageResult<Vec<R>>
where
    T: 'static,
    P: Predicate,
    O: Ordering,
    R: Row,
{
    exec::filter(
        conn,
        mongo(conn),
        table_name::<T>(),
        predicate.mongo_filter(),
        limit,
        offset,
        order.as_ref().map(Ordering::mongo_sort),
    )
    .await
}

pub async fn generic_count<T, P>(
    conn: &DatabaseConnectionWithContext<'_>,
    predicate: P,
) -> StorageResult<usize>
where
    T: 'static,
    P: Predicate,
{
    exec::count(
        conn,
        mongo(conn),
        table_name::<T>(),
        predicate.mongo_filter(),
    )
    .await
}
