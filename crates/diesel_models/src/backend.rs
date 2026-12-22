//! Columns that build a query for Postgres and MongoDB at once.
//!
//! `backend::schema::<table>::dsl` mirrors diesel's `schema::<table>::dsl`: `dsl::payment_id.eq(id)`
//! gives a [`Pred`] holding the diesel expression and, with the `mongodb` feature, the MongoDB
//! filter with the same SQL meaning. The generic query helpers run whichever one the connection
//! needs, so every query is written once.

use std::marker::PhantomData;

#[cfg(feature = "postgres")]
pub use diesel::{associations::HasTable, Table};
#[cfg(feature = "postgres")]
use diesel::{
    expression::{AsExpression, Expression},
    sql_types::{
        self, is_nullable::IsOneNullable, BoolOrNullableBool, MaybeNullableType, OneIsNullable,
        SqlType,
    },
    BoolExpressionMethods, ExpressionMethods, TextExpressionMethods,
};

#[cfg(feature = "mongodb")]
use crate::mongo::filter::{self, Filter};
#[cfg(feature = "mongodb")]
pub use crate::mongo::filter::{MongoList, MongoValue, Ser, SortKey, Ts};

/// Marks a column whose values go through serde.
#[cfg(not(feature = "mongodb"))]
#[derive(Debug, Clone, Copy)]
pub struct Ser;

/// Marks a `timestamp` column.
#[cfg(not(feature = "mongodb"))]
#[derive(Debug, Clone, Copy)]
pub struct Ts;

/// A value that can be compared with a column of kind `K`.
#[cfg(feature = "mongodb")]
pub trait Value<K>: MongoValue<K> {}
#[cfg(feature = "mongodb")]
impl<K, T: MongoValue<K>> Value<K> for T {}
#[cfg(not(feature = "mongodb"))]
pub trait Value<K> {}
#[cfg(not(feature = "mongodb"))]
impl<K, T> Value<K> for T {}

/// A list that can be compared with a column of kind `K`.
#[cfg(feature = "mongodb")]
pub trait List<K>: MongoList<K> {}
#[cfg(feature = "mongodb")]
impl<K, T: MongoList<K>> List<K> for T {}
#[cfg(not(feature = "mongodb"))]
pub trait List<K> {}
#[cfg(not(feature = "mongodb"))]
impl<K, T> List<K> for T {}

/// A table column. `C` is the diesel column; `K` says how MongoDB stores its values.
#[derive(Debug)]
pub struct Column<C, K> {
    name: &'static str,
    nullable: bool,
    pg: C,
    kind: PhantomData<K>,
}

impl<C: Clone, K> Clone for Column<C, K> {
    fn clone(&self) -> Self {
        Self {
            name: self.name,
            nullable: self.nullable,
            pg: self.pg.clone(),
            kind: PhantomData,
        }
    }
}

impl<C: Copy, K> Copy for Column<C, K> {}

/// A `WHERE` condition for both stores.
#[derive(Debug, Clone)]
pub struct Pred<P> {
    pg: P,
    #[cfg(feature = "mongodb")]
    mongo: Filter,
    /// `col = value` also serves as `SET col = value` in an update.
    #[cfg(feature = "mongodb")]
    assignment: Option<(&'static str, Result<bson::Bson, String>)>,
}

/// An `ORDER BY` key for both stores.
#[derive(Debug, Clone)]
pub struct Order<O> {
    pg: O,
    #[cfg(feature = "mongodb")]
    key: SortKey,
}

macro_rules! pred {
    ($pg:expr, $mongo:expr) => {
        Pred {
            pg: $pg,
            #[cfg(feature = "mongodb")]
            mongo: $mongo,
            #[cfg(feature = "mongodb")]
            assignment: None,
        }
    };
}

impl<C, K> Column<C, K> {
    pub const fn new(name: &'static str, nullable: bool, pg: C) -> Self {
        Self {
            name,
            nullable,
            pg,
            kind: PhantomData,
        }
    }

    pub const fn name(&self) -> &'static str {
        self.name
    }

    /// The diesel column, for queries only Postgres runs.
    pub fn pg(self) -> C {
        self.pg
    }
}

#[cfg(feature = "postgres")]
impl<C, K> Column<C, K>
where
    C: Expression + ExpressionMethods,
    C::SqlType: SqlType,
{
    pub fn eq<V>(self, value: V) -> Pred<diesel::dsl::Eq<C, V>>
    where
        V: AsExpression<C::SqlType> + Value<K>,
    {
        #[cfg(feature = "mongodb")]
        let stored = value.to_mongo();
        #[cfg(feature = "mongodb")]
        let mongo = filter::eq(self.name, stored.clone());
        Pred {
            #[cfg(feature = "mongodb")]
            assignment: Some((self.name, stored)),
            ..pred!(self.pg.eq(value), mongo)
        }
    }

    pub fn is_not_distinct_from<V>(self, value: V) -> Pred<diesel::dsl::IsNotDistinctFrom<C, V>>
    where
        V: AsExpression<C::SqlType> + Value<K>,
        diesel::dsl::IsNotDistinctFrom<C, V>: Expression,
    {
        #[cfg(feature = "mongodb")]
        let mongo = filter::not_distinct(self.name, value.to_mongo());
        pred!(
            diesel::PgExpressionMethods::is_not_distinct_from(self.pg, value),
            mongo
        )
    }

    pub fn is_null(self) -> Pred<diesel::dsl::IsNull<C>> {
        pred!(self.pg.is_null(), filter::is_null(self.name))
    }

    pub fn is_not_null(self) -> Pred<diesel::dsl::IsNotNull<C>> {
        pred!(self.pg.is_not_null(), filter::is_not_null(self.name))
    }

    pub fn eq_any<V>(self, values: V) -> Pred<diesel::dsl::EqAny<C, V>>
    where
        V: diesel::expression::array_comparison::AsInExpression<C::SqlType> + List<K>,
    {
        #[cfg(feature = "mongodb")]
        let mongo = filter::eq_any(self.name, values.to_mongo_list());
        pred!(self.pg.eq_any(values), mongo)
    }

    pub fn ne_all<V>(self, values: V) -> Pred<diesel::dsl::NeAny<C, V>>
    where
        V: diesel::expression::array_comparison::AsInExpression<C::SqlType> + List<K>,
    {
        #[cfg(feature = "mongodb")]
        let mongo = filter::ne_all(self.name, values.to_mongo_list());
        pred!(self.pg.ne_all(values), mongo)
    }

    pub fn gt<V>(self, value: V) -> Pred<diesel::dsl::Gt<C, V>>
    where
        V: AsExpression<C::SqlType> + Value<K>,
    {
        #[cfg(feature = "mongodb")]
        let mongo = filter::compare(self.name, "$gt", value.to_mongo());
        pred!(self.pg.gt(value), mongo)
    }

    pub fn ge<V>(self, value: V) -> Pred<diesel::dsl::GtEq<C, V>>
    where
        V: AsExpression<C::SqlType> + Value<K>,
    {
        #[cfg(feature = "mongodb")]
        let mongo = filter::compare(self.name, "$gte", value.to_mongo());
        pred!(self.pg.ge(value), mongo)
    }

    pub fn lt<V>(self, value: V) -> Pred<diesel::dsl::Lt<C, V>>
    where
        V: AsExpression<C::SqlType> + Value<K>,
    {
        #[cfg(feature = "mongodb")]
        let mongo = filter::compare(self.name, "$lt", value.to_mongo());
        pred!(self.pg.lt(value), mongo)
    }

    pub fn le<V>(self, value: V) -> Pred<diesel::dsl::LtEq<C, V>>
    where
        V: AsExpression<C::SqlType> + Value<K>,
    {
        #[cfg(feature = "mongodb")]
        let mongo = filter::compare(self.name, "$lte", value.to_mongo());
        pred!(self.pg.le(value), mongo)
    }

    pub fn between<L, U>(self, low: L, high: U) -> Pred<diesel::dsl::Between<C, L, U>>
    where
        L: AsExpression<C::SqlType> + Value<K>,
        U: AsExpression<C::SqlType> + Value<K>,
    {
        #[cfg(feature = "mongodb")]
        let mongo = filter::between(self.name, low.to_mongo(), high.to_mongo());
        pred!(self.pg.between(low, high), mongo)
    }

    pub fn asc(self) -> Order<diesel::dsl::Asc<C>> {
        Order {
            #[cfg(feature = "mongodb")]
            key: SortKey {
                column: self.name,
                descending: false,
                nullable: self.nullable,
            },
            pg: self.pg.asc(),
        }
    }

    pub fn desc(self) -> Order<diesel::dsl::Desc<C>> {
        Order {
            #[cfg(feature = "mongodb")]
            key: SortKey {
                column: self.name,
                descending: true,
                nullable: self.nullable,
            },
            pg: self.pg.desc(),
        }
    }
}

#[cfg(feature = "postgres")]
impl<C: Expression, K> Column<C, K> {
    /// `self = other`, for a column `other` of the nullable form of `self`'s type.
    pub fn eq_nullable_column<O, L>(
        self,
        other: Column<O, L>,
    ) -> Pred<diesel::dsl::Eq<diesel::dsl::Nullable<C>, O>>
    where
        C: diesel::NullableExpressionMethods,
        diesel::dsl::Nullable<C>: ExpressionMethods,
        <diesel::dsl::Nullable<C> as Expression>::SqlType: SqlType,
        O: AsExpression<<diesel::dsl::Nullable<C> as Expression>::SqlType>,
    {
        pred!(
            self.pg.nullable().eq(other.pg),
            filter::columns_equal(self.name, other.name)
        )
    }
}

#[cfg(feature = "postgres")]
impl<C, K> Column<C, K>
where
    C: Expression + TextExpressionMethods,
    C::SqlType: SqlType,
{
    pub fn like<V>(self, pattern: V) -> Pred<diesel::dsl::Like<C, V>>
    where
        V: AsExpression<C::SqlType> + Value<K>,
    {
        #[cfg(feature = "mongodb")]
        let mongo = filter::like(self.name, pattern.to_mongo());
        pred!(self.pg.like(pattern), mongo)
    }
}

impl<P> Pred<P> {
    /// The same condition with its diesel expression changed, such as boxed for a query built at
    /// run time. `map` must not change what the expression selects.
    pub fn map_pg<Q>(self, map: impl FnOnce(P) -> Q) -> Pred<Q> {
        Pred {
            pg: map(self.pg),
            #[cfg(feature = "mongodb")]
            mongo: self.mongo,
            #[cfg(feature = "mongodb")]
            assignment: self.assignment,
        }
    }
}

#[cfg(feature = "postgres")]
/// A condition built at run time, as diesel's boxed expressions are.
pub type BoxedPred<QS> = Pred<
    Box<
        dyn diesel::BoxableExpression<
                QS,
                diesel::pg::Pg,
                SqlType = sql_types::Nullable<sql_types::Bool>,
            > + 'static,
    >,
>;

#[cfg(feature = "postgres")]
impl<P: diesel::NullableExpressionMethods> Pred<P> {
    /// Boxes the condition, as nullable so that every branch of a run-time condition has one type.
    pub fn boxed<QS>(self) -> BoxedPred<QS>
    where
        diesel::dsl::Nullable<P>: diesel::BoxableExpression<
                QS,
                diesel::pg::Pg,
                SqlType = sql_types::Nullable<sql_types::Bool>,
            > + 'static,
    {
        self.map_pg(
            |pg| -> Box<dyn diesel::BoxableExpression<_, _, SqlType = _>> {
                Box::new(pg.nullable())
            },
        )
    }
}

#[cfg(feature = "postgres")]
/// An `ORDER BY` key chosen at run time.
pub type BoxedOrder<QS> = Order<
    Box<
        dyn diesel::BoxableExpression<
                QS,
                diesel::pg::Pg,
                SqlType = diesel::expression::expression_types::NotSelectable,
            > + 'static,
    >,
>;

#[cfg(feature = "postgres")]
impl<O> Order<O> {
    /// Boxes the key, so that every branch of a run-time order has one type.
    pub fn boxed<QS>(self) -> BoxedOrder<QS>
    where
        O: diesel::BoxableExpression<
                QS,
                diesel::pg::Pg,
                SqlType = diesel::expression::expression_types::NotSelectable,
            > + 'static,
    {
        Order {
            pg: Box::new(self.pg),
            #[cfg(feature = "mongodb")]
            key: self.key,
        }
    }
}

/// An expression built for table `T`, used in a query on `QS`, a source that holds `T` once,
/// such as an inner join of `T`. Its SQL names every column with its table, so it means the same
/// there.
#[cfg(feature = "postgres")]
pub struct OnSource<E, T>(E, PhantomData<fn() -> T>);

#[cfg(feature = "postgres")]
mod on_source {
    use diesel::{
        expression::{AppearsOnTable, Expression, SelectableExpression, ValidGrouping},
        pg::Pg,
        query_builder::{AstPass, QueryFragment, QueryId},
        query_source::{AppearsInFromClause, Once},
        QueryResult,
    };

    use super::OnSource;

    impl<E: Expression, T> Expression for OnSource<E, T> {
        type SqlType = E::SqlType;
    }

    impl<E: QueryFragment<Pg>, T> QueryFragment<Pg> for OnSource<E, T> {
        fn walk_ast<'b>(&'b self, pass: AstPass<'_, 'b, Pg>) -> QueryResult<()> {
            self.0.walk_ast(pass)
        }
    }

    impl<E, T> QueryId for OnSource<E, T> {
        type QueryId = ();
        const HAS_STATIC_QUERY_ID: bool = false;
    }

    impl<E: ValidGrouping<()>, T> ValidGrouping<()> for OnSource<E, T> {
        type IsAggregate = E::IsAggregate;
    }

    impl<E, T, QS> AppearsOnTable<QS> for OnSource<E, T>
    where
        E: AppearsOnTable<T>,
        QS: AppearsInFromClause<T, Count = Once>,
    {
    }

    impl<E, T, QS> SelectableExpression<QS> for OnSource<E, T>
    where
        E: SelectableExpression<T>,
        QS: AppearsInFromClause<T, Count = Once>,
    {
    }
}

#[cfg(feature = "postgres")]
impl<T: 'static> BoxedPred<T> {
    /// The condition in a query on `QS`, a source that holds table `T` once.
    pub fn on<QS>(self) -> BoxedPred<QS>
    where
        QS: diesel::query_source::AppearsInFromClause<T, Count = diesel::query_source::Once>
            + 'static,
    {
        self.map_pg(
            |pg| -> Box<dyn diesel::BoxableExpression<_, _, SqlType = _>> {
                Box::new(OnSource(pg, PhantomData))
            },
        )
    }
}

#[cfg(feature = "postgres")]
impl<T: 'static> BoxedOrder<T> {
    /// The key in a query on `QS`, a source that holds table `T` once.
    pub fn on<QS>(self) -> BoxedOrder<QS>
    where
        QS: diesel::query_source::AppearsInFromClause<T, Count = diesel::query_source::Once>
            + 'static,
    {
        Order {
            pg: Box::new(OnSource(self.pg, PhantomData)),
            #[cfg(feature = "mongodb")]
            key: self.key,
        }
    }
}

#[cfg(feature = "postgres")]
impl<P> Pred<P>
where
    P: Expression + BoolExpressionMethods,
    P::SqlType: SqlType,
{
    pub fn and<Q>(self, other: Pred<Q>) -> Pred<diesel::dsl::And<P, Q, Q::SqlType>>
    where
        Q: Expression + AsExpression<<Q as Expression>::SqlType>,
        Q::SqlType: SqlType + diesel::expression::TypedExpressionType + BoolOrNullableBool,
        <P::SqlType as SqlType>::IsNull: OneIsNullable<<Q::SqlType as SqlType>::IsNull>,
        IsOneNullable<P::SqlType, Q::SqlType>: MaybeNullableType<sql_types::Bool>,
    {
        #[cfg(feature = "mongodb")]
        let mongo = filter::and(self.mongo, other.mongo);
        pred!(self.pg.and(other.pg), mongo)
    }

    pub fn or<Q>(self, other: Pred<Q>) -> Pred<diesel::dsl::Or<P, Q, Q::SqlType>>
    where
        Q: Expression + AsExpression<<Q as Expression>::SqlType>,
        Q::SqlType: SqlType + diesel::expression::TypedExpressionType + BoolOrNullableBool,
        <P::SqlType as SqlType>::IsNull: OneIsNullable<<Q::SqlType as SqlType>::IsNull>,
        IsOneNullable<P::SqlType, Q::SqlType>: MaybeNullableType<sql_types::Bool>,
    {
        #[cfg(feature = "mongodb")]
        let mongo = filter::or(self.mongo, other.mongo);
        pred!(self.pg.or(other.pg), mongo)
    }
}

/// A `WHERE` condition the generic query helpers accept.
pub trait Predicate {
    #[cfg(feature = "postgres")]
    type Pg;
    #[cfg(feature = "postgres")]
    fn into_pg(self) -> Self::Pg;
    #[cfg(feature = "mongodb")]
    fn mongo_filter(&self) -> Filter;
}

impl<P> Predicate for Pred<P> {
    #[cfg(feature = "postgres")]
    type Pg = P;
    #[cfg(feature = "postgres")]
    fn into_pg(self) -> P {
        self.pg
    }
    #[cfg(feature = "mongodb")]
    fn mongo_filter(&self) -> Filter {
        self.mongo.clone()
    }
}

/// An `ORDER BY` the generic query helpers accept.
pub trait Ordering {
    #[cfg(feature = "postgres")]
    type Pg;
    #[cfg(feature = "postgres")]
    fn into_pg(self) -> Self::Pg;
    #[cfg(feature = "mongodb")]
    fn mongo_sort(&self) -> Result<Vec<SortKey>, String>;
}

impl<O> Ordering for Order<O> {
    #[cfg(feature = "postgres")]
    type Pg = O;
    #[cfg(feature = "postgres")]
    fn into_pg(self) -> O {
        self.pg
    }
    #[cfg(feature = "mongodb")]
    fn mongo_sort(&self) -> Result<Vec<SortKey>, String> {
        Ok(vec![self.key.clone()])
    }
}

impl<C, K> Ordering for Column<C, K> {
    #[cfg(feature = "postgres")]
    type Pg = C;
    #[cfg(feature = "postgres")]
    fn into_pg(self) -> C {
        self.pg
    }
    #[cfg(feature = "mongodb")]
    fn mongo_sort(&self) -> Result<Vec<SortKey>, String> {
        Ok(vec![SortKey {
            column: self.name,
            descending: false,
            nullable: self.nullable,
        }])
    }
}

/// The ordering type of a call that passes no ordering (`None`), named by a diesel type. It has
/// no values, so the ordering is never used.
#[derive(Debug, Clone, Copy)]
pub enum NoOrder<O> {
    #[doc(hidden)]
    Never(std::convert::Infallible, PhantomData<O>),
}

impl<O> Ordering for NoOrder<O> {
    #[cfg(feature = "postgres")]
    type Pg = O;
    #[cfg(feature = "postgres")]
    fn into_pg(self) -> O {
        match self {
            Self::Never(never, _) => match never {},
        }
    }
    #[cfg(feature = "mongodb")]
    fn mongo_sort(&self) -> Result<Vec<SortKey>, String> {
        Ok(Vec::new())
    }
}

impl<A: Ordering, B: Ordering> Ordering for (A, B) {
    #[cfg(feature = "postgres")]
    type Pg = (A::Pg, B::Pg);
    #[cfg(feature = "postgres")]
    fn into_pg(self) -> Self::Pg {
        (self.0.into_pg(), self.1.into_pg())
    }
    #[cfg(feature = "mongodb")]
    fn mongo_sort(&self) -> Result<Vec<SortKey>, String> {
        let mut keys = self.0.mongo_sort()?;
        keys.extend(self.1.mongo_sort()?);
        Ok(keys)
    }
}

/// Columns of the v1 tables.
pub mod schema {
    include!(concat!(env!("OUT_DIR"), "/backend_schema.rs"));
}

/// Columns of the v2 tables.
pub mod schema_v2 {
    include!(concat!(env!("OUT_DIR"), "/backend_schema_v2.rs"));
}

/// A row type the generic query helpers can read or write on either store.
#[cfg(feature = "mongodb")]
pub trait Row: crate::mongo::MongoDocument {}
#[cfg(feature = "mongodb")]
impl<T: crate::mongo::MongoDocument> Row for T {}
#[cfg(not(feature = "mongodb"))]
pub trait Row {}
#[cfg(not(feature = "mongodb"))]
impl<T> Row for T {}

#[cfg(feature = "postgres")]
/// `col = value` as an assignment in diesel's `.set((…))`.
impl<P: diesel::query_builder::AsChangeset> diesel::query_builder::AsChangeset for Pred<P> {
    type Target = P::Target;
    type Changeset = P::Changeset;

    fn as_changeset(self) -> Self::Changeset {
        self.pg.as_changeset()
    }
}

/// What the generic insert accepts: one row or a batch.
#[cfg(feature = "mongodb")]
pub trait InsertRows {
    fn to_documents(&self) -> Result<Vec<bson::Document>, String>;
}
#[cfg(feature = "mongodb")]
impl<T: crate::mongo::MongoDocument> InsertRows for T {
    fn to_documents(&self) -> Result<Vec<bson::Document>, String> {
        self.to_document()
            .map(|document| vec![document])
            .map_err(|error| error.to_string())
    }
}
#[cfg(feature = "mongodb")]
impl<T: crate::mongo::MongoDocument> InsertRows for Vec<T> {
    fn to_documents(&self) -> Result<Vec<bson::Document>, String> {
        self.iter()
            .map(|row| row.to_document().map_err(|error| error.to_string()))
            .collect()
    }
}
#[cfg(not(feature = "mongodb"))]
pub trait InsertRows {}
#[cfg(not(feature = "mongodb"))]
impl<T> InsertRows for T {}

/// What the generic updates accept: a changeset struct, or `col = value` assignments.
#[cfg(feature = "mongodb")]
pub trait Changes {
    /// The columns to set, following diesel's `AsChangeset` rules.
    fn to_set(&self) -> Result<bson::Document, String>;
}
#[cfg(feature = "mongodb")]
impl<T: crate::mongo::MongoDocument> Changes for T {
    fn to_set(&self) -> Result<bson::Document, String> {
        self.to_changeset().map_err(|error| error.to_string())
    }
}
#[cfg(feature = "mongodb")]
impl<P> Changes for Pred<P> {
    fn to_set(&self) -> Result<bson::Document, String> {
        let (column, value) = self
            .assignment
            .as_ref()
            .ok_or("only `column.eq(value)` can be assigned")?;
        Ok(bson::doc! { *column: value.clone()? })
    }
}
#[cfg(feature = "mongodb")]
macro_rules! tuple_changes {
    ($($name:ident),+) => {
        impl<$($name: Changes),+> Changes for ($($name,)+) {
            #[allow(non_snake_case)]
            fn to_set(&self) -> Result<bson::Document, String> {
                let ($($name,)+) = self;
                let mut set = bson::Document::new();
                $(set.extend($name.to_set()?);)+
                Ok(set)
            }
        }
    };
}
#[cfg(feature = "mongodb")]
tuple_changes!(A, B);
#[cfg(feature = "mongodb")]
tuple_changes!(A, B, C);
#[cfg(feature = "mongodb")]
tuple_changes!(A, B, C, D);
#[cfg(feature = "mongodb")]
tuple_changes!(A, B, C, D, E);
#[cfg(feature = "mongodb")]
tuple_changes!(A, B, C, D, E, F);
#[cfg(not(feature = "mongodb"))]
pub trait Changes {}
#[cfg(not(feature = "mongodb"))]
impl<T> Changes for T {}

/// `Column`, `Pred` and `Order` are the diesel expressions they wrap, so queries that only
/// Postgres runs (boxed queries, selects, joins) take them unchanged.
#[cfg(feature = "postgres")]
macro_rules! delegate_to_diesel {
    ($wrapper:ident<$inner:ident $(, $extra:ident)?>, $field:ident) => {
        impl<$inner: Expression $(, $extra)?> Expression for $wrapper<$inner $(, $extra)?> {
            type SqlType = $inner::SqlType;
        }

        impl<DB, $inner $(, $extra)?> diesel::query_builder::QueryFragment<DB>
            for $wrapper<$inner $(, $extra)?>
        where
            DB: diesel::backend::Backend,
            $inner: diesel::query_builder::QueryFragment<DB>,
        {
            fn walk_ast<'b>(
                &'b self,
                pass: diesel::query_builder::AstPass<'_, 'b, DB>,
            ) -> diesel::QueryResult<()> {
                self.$field.walk_ast(pass)
            }
        }

        impl<$inner: diesel::query_builder::QueryId $(, $extra)?> diesel::query_builder::QueryId
            for $wrapper<$inner $(, $extra)?>
        {
            type QueryId = $inner::QueryId;
            const HAS_STATIC_QUERY_ID: bool = $inner::HAS_STATIC_QUERY_ID;
        }

        impl<QS: ?Sized, $inner $(, $extra)?> diesel::AppearsOnTable<QS>
            for $wrapper<$inner $(, $extra)?>
        where
            $inner: diesel::AppearsOnTable<QS>,
        {
        }

        impl<QS: ?Sized, $inner $(, $extra)?> diesel::SelectableExpression<QS>
            for $wrapper<$inner $(, $extra)?>
        where
            $inner: diesel::SelectableExpression<QS>,
        {
        }

        impl<GB, $inner $(, $extra)?> diesel::expression::ValidGrouping<GB>
            for $wrapper<$inner $(, $extra)?>
        where
            $inner: diesel::expression::ValidGrouping<GB>,
        {
            type IsAggregate = $inner::IsAggregate;
        }
    };
}

#[cfg(feature = "postgres")]
delegate_to_diesel!(Column<C, K>, pg);
#[cfg(feature = "postgres")]
delegate_to_diesel!(Pred<P>, pg);
#[cfg(feature = "postgres")]
delegate_to_diesel!(Order<O>, pg);

#[cfg(feature = "postgres")]
impl<C: diesel::Column, K> diesel::Column for Column<C, K> {
    type Table = C::Table;
    const NAME: &'static str = C::NAME;
}

/// The table a row type is stored in, as diesel's `HasTable` names it.
#[cfg(not(feature = "postgres"))]
pub trait HasTable {
    type Table;
    fn table() -> Self::Table;
}

/// A batch insert goes to its rows' table.
#[cfg(not(feature = "postgres"))]
impl<V: HasTable> HasTable for Vec<V> {
    type Table = V::Table;
    fn table() -> Self::Table {
        V::table()
    }
}

/// A table; its primary key names the ordering type of a call that passes no ordering.
#[cfg(not(feature = "postgres"))]
pub trait Table {
    type PrimaryKey;
}

/// A condition built at run time. Without Postgres a condition is its MongoDB filter, so every
/// condition on a table has this one type.
#[cfg(not(feature = "postgres"))]
pub type BoxedPred<QS> = Pred<PhantomData<fn() -> QS>>;

/// The same operators as with Postgres, building only the MongoDB filter.
#[cfg(not(feature = "postgres"))]
impl<C, K> Column<C, K> {
    pub fn eq<V: Value<K>>(self, value: V) -> Pred<()> {
        let stored = value.to_mongo();
        Pred {
            assignment: Some((self.name, stored.clone())),
            ..pred!((), filter::eq(self.name, stored))
        }
    }

    pub fn is_not_distinct_from<V: Value<K>>(self, value: V) -> Pred<()> {
        pred!((), filter::not_distinct(self.name, value.to_mongo()))
    }

    pub fn is_null(self) -> Pred<()> {
        pred!((), filter::is_null(self.name))
    }

    pub fn is_not_null(self) -> Pred<()> {
        pred!((), filter::is_not_null(self.name))
    }

    pub fn eq_any<V: List<K>>(self, values: V) -> Pred<()> {
        pred!((), filter::eq_any(self.name, values.to_mongo_list()))
    }

    pub fn ne_all<V: List<K>>(self, values: V) -> Pred<()> {
        pred!((), filter::ne_all(self.name, values.to_mongo_list()))
    }

    pub fn gt<V: Value<K>>(self, value: V) -> Pred<()> {
        pred!((), filter::compare(self.name, "$gt", value.to_mongo()))
    }

    pub fn ge<V: Value<K>>(self, value: V) -> Pred<()> {
        pred!((), filter::compare(self.name, "$gte", value.to_mongo()))
    }

    pub fn lt<V: Value<K>>(self, value: V) -> Pred<()> {
        pred!((), filter::compare(self.name, "$lt", value.to_mongo()))
    }

    pub fn le<V: Value<K>>(self, value: V) -> Pred<()> {
        pred!((), filter::compare(self.name, "$lte", value.to_mongo()))
    }

    pub fn between<L: Value<K>, U: Value<K>>(self, low: L, high: U) -> Pred<()> {
        pred!(
            (),
            filter::between(self.name, low.to_mongo(), high.to_mongo())
        )
    }

    pub fn like<V: Value<K>>(self, pattern: V) -> Pred<()> {
        pred!((), filter::like(self.name, pattern.to_mongo()))
    }

    /// `self = other`, never true when either is NULL.
    pub fn eq_nullable_column<O, L>(self, other: Column<O, L>) -> Pred<()> {
        pred!((), filter::columns_equal(self.name, other.name))
    }

    pub fn asc(self) -> Order<()> {
        self.order(false)
    }

    pub fn desc(self) -> Order<()> {
        self.order(true)
    }

    fn order(self, descending: bool) -> Order<()> {
        Order {
            pg: (),
            key: SortKey {
                column: self.name,
                descending,
                nullable: self.nullable,
            },
        }
    }
}

#[cfg(not(feature = "postgres"))]
pub type BoxedOrder<QS> = Order<PhantomData<fn() -> QS>>;

#[cfg(not(feature = "postgres"))]
impl<O> Order<O> {
    pub fn boxed<QS>(self) -> BoxedOrder<QS> {
        Order {
            pg: PhantomData,
            key: self.key,
        }
    }
}

#[cfg(not(feature = "postgres"))]
impl<P> Pred<P> {
    pub fn boxed<QS>(self) -> BoxedPred<QS> {
        self.map_pg(|_| PhantomData)
    }

    pub fn and<Q>(self, other: Pred<Q>) -> Pred<()> {
        pred!((), filter::and(self.mongo, other.mongo))
    }

    pub fn or<Q>(self, other: Pred<Q>) -> Pred<()> {
        pred!((), filter::or(self.mongo, other.mongo))
    }
}
