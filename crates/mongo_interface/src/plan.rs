//! Resolves a statement against the catalog and its bind values into a plan.
//!
//! This is the second parsing step. A [`Plan`] holds only things that have been checked: every
//! table and column exists, every bind value is present, NOT NULL columns have values, defaults
//! are chosen, and each write knows whether it names one row or many. The executor takes a plan
//! and cannot fail on the statement itself, only on MongoDB.
//!
//! Keeping all of this before the first command matters for writes. A statement that turns out
//! to be invalid half-way must not already have drawn a sequence number or inserted its first row.

use error_stack::report;
use mongodb::bson::{doc, Bson, Document, Regex};

use crate::{
    catalog::{Catalog, Column, ColumnDefault, Table},
    errors::{CustomResult, MongoInterfaceError},
    sql::{self, Comparison, Direction, JoinKind, Operand, Predicate, SelectItem, Statement},
    types::{ColumnName, Datum, NonEmpty, TableName},
};

/// Where a column's value lives in a result document.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ColumnPath {
    /// A column of the statement's first table: a top-level field.
    Base(ColumnName),
    /// A column of a joined table: a field of the sub-document named after that table.
    Joined {
        /// The joined table.
        table: TableName,
        /// The column in it.
        column: ColumnName,
    },
}

impl ColumnPath {
    /// The MongoDB field path.
    pub fn field(&self) -> String {
        match self {
            Self::Base(column) => column.to_string(),
            Self::Joined { table, column } => format!("{table}.{column}"),
        }
    }

    /// The column name without its table.
    pub fn column(&self) -> &ColumnName {
        match self {
            Self::Base(column) | Self::Joined { column, .. } => column,
        }
    }

    /// Whether the column comes from a joined table.
    pub fn is_joined(&self) -> bool {
        matches!(self, Self::Joined { .. })
    }
}

/// What a result column holds when the stored row has no such field.
///
/// NULL is stored as an absent field, so for a nullable column absent simply means NULL. A NOT
/// NULL column can only be absent in a row written before the column existed.
#[derive(Debug, Clone, PartialEq)]
pub enum WhenAbsent {
    /// The column may be NULL.
    Null,
    /// NOT NULL with a fixed default. PostgreSQL shows that default for rows that predate the
    /// column, and so does this.
    Default(Bson),
    /// NOT NULL with no fixed default: the row lacks a value it must have, which only the
    /// prepare step can supply.
    Missing,
}

/// One column of a result.
#[derive(Debug, Clone, PartialEq)]
pub struct Output {
    /// Where the value is.
    pub path: ColumnPath,
    /// What to give when it is not there.
    pub when_absent: WhenAbsent,
}

impl Output {
    fn new(path: ColumnPath, column: &Column) -> Self {
        let when_absent = match column.default() {
            _ if column.is_nullable() => WhenAbsent::Null,
            ColumnDefault::Constant(value) => WhenAbsent::Default(value.clone()),
            ColumnDefault::None | ColumnDefault::Now | ColumnDefault::EpochText | ColumnDefault::Sequence => WhenAbsent::Missing,
        };
        Self { path, when_absent }
    }
}

/// A `WHERE` condition with every column resolved and every value present.
#[derive(Debug, Clone, PartialEq)]
pub enum Filter {
    /// All of these.
    And(Vec<Self>),
    /// Any of these.
    Or(Vec<Self>),
    /// `column <op> value`, with a value that is not NULL.
    Compare {
        /// The column.
        column: ColumnPath,
        /// The operator.
        op: Comparison,
        /// The value.
        value: Bson,
    },
    /// `column <op> other_column`. Not true when either column is NULL.
    CompareColumns {
        /// Left-hand column.
        left: ColumnPath,
        /// The operator.
        op: Comparison,
        /// Right-hand column.
        right: ColumnPath,
    },
    /// A comparison with NULL, which is true for no row in SQL.
    Never,
    /// `column IS [NOT] NULL`
    IsNull {
        /// The column.
        column: ColumnPath,
        /// True for `IS NOT NULL`.
        negated: bool,
    },
    /// `column [NOT] IN (values)`, NULLs already removed.
    In {
        /// The column.
        column: ColumnPath,
        /// The values.
        values: Vec<Bson>,
        /// True for `NOT IN`.
        negated: bool,
    },
    /// `column [NOT] LIKE pattern`, the pattern already turned into a regular expression.
    Like {
        /// The column.
        column: ColumnPath,
        /// Anchored regular expression equal to the SQL pattern.
        regex: String,
        /// True for `NOT LIKE`.
        negated: bool,
    },
}

impl Filter {
    /// The MongoDB filter. It keeps SQL's rule that a comparison with a NULL column is never
    /// true: NULL is an absent field, and each operator below excludes absent fields.
    pub fn document(&self) -> Document {
        match self {
            Self::And(parts) => doc! { "$and": parts.iter().map(Self::document).collect::<Vec<_>>() },
            Self::Or(parts) => doc! { "$or": parts.iter().map(Self::document).collect::<Vec<_>>() },
            Self::Never => doc! { "_id": { "$exists": false } },
            Self::Compare { column, op, value } => {
                let condition = match op {
                    Comparison::Eq => doc! { "$eq": value },
                    // `$ne` alone would match rows where the field is absent.
                    Comparison::Ne => doc! { "$nin": [value, Bson::Null] },
                    Comparison::Lt => doc! { "$lt": value },
                    Comparison::Lte => doc! { "$lte": value },
                    Comparison::Gt => doc! { "$gt": value },
                    Comparison::Gte => doc! { "$gte": value },
                };
                doc! { column.field(): condition }
            }
            Self::CompareColumns { left, op, right } => {
                let operator = match op {
                    Comparison::Eq => "$eq",
                    Comparison::Ne => "$ne",
                    Comparison::Lt => "$lt",
                    Comparison::Lte => "$lte",
                    Comparison::Gt => "$gt",
                    Comparison::Gte => "$gte",
                };
                // MongoDB would call two absent fields equal; SQL says NULL equals nothing.
                doc! { "$and": [
                    { left.field(): { "$exists": true } },
                    { right.field(): { "$exists": true } },
                    { "$expr": { operator: [format!("${}", left.field()), format!("${}", right.field())] } },
                ] }
            }
            Self::IsNull { column, negated } => doc! { column.field(): { "$exists": *negated } },
            Self::In { column, values, negated: false } => doc! { column.field(): { "$in": values } },
            Self::In { column, values, negated: true } => {
                let mut excluded = values.clone();
                excluded.push(Bson::Null);
                doc! { column.field(): { "$nin": excluded } }
            }
            Self::Like { column, regex, negated } => {
                // `s` lets a wildcard match a line break, as LIKE does.
                let pattern = Bson::RegularExpression(Regex {
                    pattern: regex.clone(),
                    options: "s".to_string(),
                });
                if *negated {
                    doc! { column.field(): { "$type": "string", "$not": pattern } }
                } else {
                    doc! { column.field(): pattern }
                }
            }
        }
    }

    /// Whether the condition reads a column of a joined table.
    pub fn uses_join(&self) -> bool {
        match self {
            Self::And(parts) | Self::Or(parts) => parts.iter().any(Self::uses_join),
            Self::Never => false,
            Self::CompareColumns { left, right, .. } => left.is_joined() || right.is_joined(),
            Self::Compare { column, .. }
            | Self::IsNull { column, .. }
            | Self::In { column, .. }
            | Self::Like { column, .. } => column.is_joined(),
        }
    }

    /// Split into the part that reads only the first table, which can run before any join, and
    /// the rest.
    pub fn split_for_join(self) -> (Option<Self>, Option<Self>) {
        let parts = match self {
            Self::And(parts) => parts,
            other => vec![other],
        };
        let (late, early): (Vec<_>, Vec<_>) = parts.into_iter().partition(Self::uses_join);
        let combine = |mut parts: Vec<Self>| match parts.len() {
            0 => None,
            1 => parts.pop(),
            _ => Some(Self::And(parts)),
        };
        (combine(early), combine(late))
    }

    /// Columns of the first table that the condition pins to a single value.
    fn pinned<'f>(&'f self, out: &mut Vec<&'f ColumnName>) {
        match self {
            Self::And(parts) => parts.iter().for_each(|part| part.pinned(out)),
            Self::Compare {
                column: ColumnPath::Base(column),
                op: Comparison::Eq,
                ..
            } => out.push(column),
            _ => {}
        }
    }

    /// Whether the condition can match at most one row: it pins every column of a unique key.
    fn names_one_row(&self, table: &Table) -> bool {
        let mut pinned = Vec::new();
        self.pinned(&mut pinned);
        table
            .unique_keys()
            .iter()
            .any(|key| key.columns().iter().all(|column| pinned.contains(&column)))
    }
}

/// A join, resolved.
#[derive(Debug, Clone, PartialEq)]
pub struct Join {
    /// The table joined in.
    pub table: TableName,
    /// Inner or left.
    pub kind: JoinKind,
    /// Pairs of a column already available and the column of the joined table it must equal.
    pub on: NonEmpty<(ColumnPath, ColumnName)>,
}

/// The tables a read draws from.
#[derive(Debug, Clone, PartialEq)]
pub struct Source {
    /// The first table.
    pub table: TableName,
    /// Joins, in order.
    pub joins: Vec<Join>,
}

/// One `ORDER BY` entry.
#[derive(Debug, Clone, PartialEq)]
pub struct SortKey {
    /// The column.
    pub column: ColumnPath,
    /// Largest first.
    pub descending: bool,
    /// Whether the column can be NULL. PostgreSQL and MongoDB order NULLs on opposite sides, so
    /// a nullable sort column needs an explicit rule.
    pub nullable: bool,
}

/// `LIMIT` and `OFFSET`, checked to be whole and not negative.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Page {
    /// Maximum number of rows.
    pub limit: Option<i64>,
    /// Rows to skip first.
    pub skip: Option<u64>,
}

/// Read rows.
#[derive(Debug, Clone, PartialEq)]
pub struct Find {
    /// Tables.
    pub source: Source,
    /// Condition.
    pub filter: Option<Filter>,
    /// Output columns, in order.
    pub columns: Vec<Output>,
    /// Sort order.
    pub order: Vec<SortKey>,
    /// Page.
    pub page: Page,
}

/// Count rows.
#[derive(Debug, Clone, PartialEq)]
pub struct Count {
    /// Tables.
    pub source: Source,
    /// Condition.
    pub filter: Option<Filter>,
}

/// What rows are grouped by.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GroupKey {
    /// A column's value.
    Column(ColumnName),
    /// The length in characters of a text column.
    Length(ColumnName),
}

/// One output column of a grouped read.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GroupOutput {
    /// The group key at this position.
    Key(usize),
    /// The number of rows in the group.
    Count,
}

/// Read one row per distinct combination of keys: `DISTINCT` and `GROUP BY`.
#[derive(Debug, Clone, PartialEq)]
pub struct Group {
    /// The table.
    pub table: TableName,
    /// Condition applied before grouping.
    pub filter: Option<Filter>,
    /// Group keys.
    pub keys: NonEmpty<GroupKey>,
    /// Output columns, each referring to a key or the count.
    pub outputs: Vec<GroupOutput>,
    /// Sort order, as key positions and whether descending.
    pub order: Vec<(usize, bool)>,
    /// Page.
    pub page: Page,
}

/// The value of one cell of a new row.
#[derive(Debug, Clone, PartialEq)]
pub enum Cell {
    /// A known value.
    Value(Bson),
    /// The time of the insert.
    Now,
    /// The time of the insert as seconds, in text.
    EpochText,
    /// The next number of the column's sequence, drawn when the row is written.
    Sequence,
}

/// A new row. NULL cells are left out, and every NOT NULL column has a cell.
#[derive(Debug, Clone, PartialEq)]
pub struct NewRow(pub Vec<(ColumnName, Cell)>);

/// One change an upsert makes to a row that already exists.
#[derive(Debug, Clone, PartialEq)]
pub enum UpsertChange {
    /// Set to a value.
    Set(Bson),
    /// Set to NULL.
    Unset,
    /// Add to the current value.
    Increment(Bson),
    /// Set to what the new row holds in this column.
    FromNewRow(ColumnName),
}

/// What an insert does when the row already exists.
#[derive(Debug, Clone, PartialEq)]
pub enum OnConflict {
    /// Fail with a unique violation.
    Fail,
    /// Skip the row.
    Skip,
    /// Change the existing row.
    Update {
        /// The unique key that identifies the existing row. Every new row has a value for it.
        key: NonEmpty<ColumnName>,
        /// The changes.
        changes: Vec<(ColumnName, UpsertChange)>,
    },
}

/// Insert rows.
#[derive(Debug, Clone, PartialEq)]
pub struct Insert {
    /// The table.
    pub table: TableName,
    /// The rows.
    pub rows: NonEmpty<NewRow>,
    /// Behaviour when a row exists.
    pub on_conflict: OnConflict,
    /// Columns to return; empty when nothing is asked back.
    pub returning: Vec<Output>,
}

/// Changes to existing rows. NOT NULL columns are never unset.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Changes {
    /// Fields to set.
    pub set: Document,
    /// Fields to remove, which is how a column becomes NULL.
    pub unset: Vec<ColumnName>,
    /// Fields to add to.
    pub increment: Document,
}

impl Changes {
    /// The MongoDB update document.
    pub fn document(&self) -> Document {
        let mut update = Document::new();
        if !self.set.is_empty() {
            update.insert("$set", self.set.clone());
        }
        if !self.unset.is_empty() {
            let unset: Document = self.unset.iter().map(|column| (column.to_string(), Bson::from(""))).collect();
            update.insert("$unset", unset);
        }
        if !self.increment.is_empty() {
            update.insert("$inc", self.increment.clone());
        }
        update
    }
}

/// Which rows a write touches.
#[derive(Debug, Clone, PartialEq)]
pub enum Target {
    /// At most one row: the condition pins a unique key. Runs as one atomic command.
    OneRow(Filter),
    /// Any number of rows. Two or more are written inside a transaction, so the write stays all
    /// or nothing. A write that returns its rows looks them up first and skips the transaction
    /// when there is at most one.
    ManyRows(Option<Filter>),
}

/// Update rows.
#[derive(Debug, Clone, PartialEq)]
pub struct Update {
    /// The table.
    pub table: TableName,
    /// Which rows.
    pub target: Target,
    /// What to change.
    pub changes: Changes,
    /// Columns to return; empty when nothing is asked back.
    pub returning: Vec<Output>,
}

/// Delete rows.
#[derive(Debug, Clone, PartialEq)]
pub struct Delete {
    /// The table.
    pub table: TableName,
    /// Which rows.
    pub target: Target,
    /// Columns to return; empty when nothing is asked back.
    pub returning: Vec<Output>,
}

/// A statement that is ready to run.
#[derive(Debug, Clone, PartialEq)]
pub enum Plan {
    /// Answer with a fixed integer.
    Constant(i64),
    /// Read rows.
    Find(Find),
    /// Count rows.
    Count(Count),
    /// Read grouped rows.
    Group(Group),
    /// Insert rows.
    Insert(Insert),
    /// Update rows.
    Update(Update),
    /// Delete rows.
    Delete(Delete),
}

type Planned<T> = CustomResult<T, MongoInterfaceError>;

fn unsupported<T>(construct: &str) -> Planned<T> {
    Err(report!(MongoInterfaceError::unsupported(construct)))
}

/// The tables in scope while resolving column names.
struct Scope<'c> {
    base: &'c Table,
    joined: Vec<&'c Table>,
}

impl<'c> Scope<'c> {
    fn column_of(table: &'c Table, name: &str) -> Planned<&'c Column> {
        table.column(name).ok_or_else(|| {
            report!(MongoInterfaceError::UnknownColumn {
                table: table.name().to_string(),
                column: name.to_string(),
            })
        })
    }

    fn resolve(&self, column: &sql::ColumnRef) -> Planned<(ColumnPath, &'c Column)> {
        match column.table.as_deref() {
            None => Self::column_of(self.base, &column.column).map(|found| (ColumnPath::Base(found.name().clone()), found)),
            Some(table) if table == self.base.name().as_str() => {
                Self::column_of(self.base, &column.column).map(|found| (ColumnPath::Base(found.name().clone()), found))
            }
            Some(table) => {
                let joined = self
                    .joined
                    .iter()
                    .find(|joined| joined.name().as_str() == table)
                    .ok_or_else(|| report!(MongoInterfaceError::UnknownTable { table: table.to_string() }))?;
                let found = Self::column_of(joined, &column.column)?;
                Ok((
                    ColumnPath::Joined {
                        table: joined.name().clone(),
                        column: found.name().clone(),
                    },
                    found,
                ))
            }
        }
    }

    /// A column that must belong to the first table.
    fn base_column(&self, column: &sql::ColumnRef) -> Planned<&'c Column> {
        match self.resolve(column)? {
            (ColumnPath::Base(_), found) => Ok(found),
            (ColumnPath::Joined { .. }, _) => unsupported("a joined column in this position"),
        }
    }
}

/// Turn a SQL `LIKE` pattern into an anchored regular expression.
fn like_to_regex(pattern: &str) -> String {
    let mut regex = String::from("^");
    let mut characters = pattern.chars();
    while let Some(character) = characters.next() {
        match character {
            '%' => regex.push_str(".*"),
            '_' => regex.push('.'),
            // A backslash makes the next character literal.
            '\\' => {
                if let Some(literal) = characters.next() {
                    push_literal(&mut regex, literal);
                }
            }
            literal => push_literal(&mut regex, literal),
        }
    }
    regex.push('$');
    regex
}

fn push_literal(regex: &mut String, character: char) {
    if !character.is_alphanumeric() && character != '_' && character != ' ' {
        regex.push('\\');
    }
    regex.push(character);
}

/// Resolves statements against a catalog and one statement's bind values.
#[derive(Debug, Clone, Copy)]
pub struct Planner<'a> {
    catalog: &'a Catalog,
    binds: &'a [Datum],
}

impl<'a> Planner<'a> {
    /// A planner for one statement's bind values.
    pub fn new(catalog: &'a Catalog, binds: &'a [Datum]) -> Self {
        Self { catalog, binds }
    }

    /// Resolve a statement. Every error a statement can cause is raised here.
    pub fn plan(&self, statement: &Statement) -> Planned<Plan> {
        match statement {
            Statement::Constant(value) => Ok(Plan::Constant(*value)),
            Statement::Select(select) => self.select(select),
            Statement::Insert(insert) => self.insert(insert).map(Plan::Insert),
            Statement::Update(update) => self.update(update).map(Plan::Update),
            Statement::Delete(delete) => self.delete(delete).map(Plan::Delete),
        }
    }

    fn operand(&self, operand: &Operand) -> Planned<Datum> {
        Ok(match operand {
            Operand::Bind(index) => self
                .binds
                .get(*index)
                .cloned()
                .ok_or_else(|| report!(MongoInterfaceError::MissingBind { number: index + 1 }))?,
            Operand::Null => Datum::Null,
            Operand::Integer(number) => Datum::Value(Bson::Int64(*number)),
            Operand::Text(text) => Datum::Value(Bson::String(text.clone())),
            Operand::Boolean(flag) => Datum::Value(Bson::Boolean(*flag)),
        })
    }

    fn whole_number(&self, operand: Option<&Operand>) -> Planned<Option<u64>> {
        let Some(operand) = operand else {
            return Ok(None);
        };
        let number = match self.operand(operand)? {
            Datum::Null => return Ok(None),
            Datum::Value(Bson::Int32(number)) => i64::from(number),
            Datum::Value(Bson::Int64(number)) => number,
            Datum::Value(_) => return unsupported("a LIMIT or OFFSET that is not an integer"),
        };
        u64::try_from(number)
            .map(Some)
            .or_else(|_| unsupported("a negative LIMIT or OFFSET"))
    }

    fn page(&self, limit: Option<&Operand>, offset: Option<&Operand>) -> Planned<Page> {
        let limit = self
            .whole_number(limit)?
            .map(|limit| i64::try_from(limit).or_else(|_| unsupported("a LIMIT this large")))
            .transpose()?;
        Ok(Page {
            limit,
            skip: self.whole_number(offset)?,
        })
    }

    fn filter(&self, predicate: &Predicate, scope: &Scope<'_>) -> Planned<Filter> {
        Ok(match predicate {
            Predicate::And(parts) => Filter::And(parts.iter().map(|part| self.filter(part, scope)).collect::<Planned<_>>()?),
            Predicate::Or(parts) => Filter::Or(parts.iter().map(|part| self.filter(part, scope)).collect::<Planned<_>>()?),
            Predicate::Compare { column, op, value } => {
                let (column, _) = scope.resolve(column)?;
                match self.operand(value)? {
                    Datum::Null => Filter::Never,
                    Datum::Value(value) => Filter::Compare { column, op: *op, value },
                }
            }
            Predicate::CompareColumns { left, op, right } => Filter::CompareColumns {
                left: scope.resolve(left)?.0,
                op: *op,
                right: scope.resolve(right)?.0,
            },
            Predicate::NullSafeEquals { column, value, negated } => {
                let (column, _) = scope.resolve(column)?;
                match (self.operand(value)?, negated) {
                    // Against NULL this is exactly IS NULL / IS NOT NULL.
                    (Datum::Null, negated) => Filter::IsNull { column, negated: *negated },
                    (Datum::Value(value), false) => Filter::Compare {
                        column,
                        op: Comparison::Eq,
                        value,
                    },
                    // Distinct from a value: a different value, or NULL.
                    (Datum::Value(value), true) => Filter::Or(vec![
                        Filter::Compare {
                            column: column.clone(),
                            op: Comparison::Ne,
                            value,
                        },
                        Filter::IsNull { column, negated: false },
                    ]),
                }
            }
            Predicate::IsNull { column, negated } => Filter::IsNull {
                column: scope.resolve(column)?.0,
                negated: *negated,
            },
            Predicate::InList { column, values, negated } => {
                let (column, _) = scope.resolve(column)?;
                let mut items = Vec::new();
                for value in values {
                    match self.operand(value)? {
                        Datum::Null => {}
                        // `= ANY($1)` binds the whole list as one array.
                        Datum::Value(Bson::Array(array)) => {
                            items.extend(array.into_iter().filter(|item| !matches!(item, Bson::Null)));
                        }
                        Datum::Value(value) => items.push(value),
                    }
                }
                Filter::In {
                    column,
                    values: items,
                    negated: *negated,
                }
            }
            Predicate::Like { column, pattern, negated } => {
                let (column, _) = scope.resolve(column)?;
                match self.operand(pattern)? {
                    Datum::Null => Filter::Never,
                    Datum::Value(Bson::String(pattern)) => Filter::Like {
                        column,
                        regex: like_to_regex(&pattern),
                        negated: *negated,
                    },
                    Datum::Value(_) => return unsupported("a LIKE pattern that is not text"),
                }
            }
        })
    }

    fn source(&self, from: &sql::From) -> Planned<(Source, Scope<'a>)> {
        let mut scope = Scope {
            base: self.catalog.table(&from.table)?,
            joined: Vec::new(),
        };
        let mut joins = Vec::new();
        for join in &from.joins {
            let table = self.catalog.table(&join.table)?;
            let mut on = Vec::new();
            for (left, right) in &join.on {
                let names_joined = |column: &sql::ColumnRef| column.table.as_deref() == Some(join.table.as_str());
                let (foreign, local) = match (names_joined(left), names_joined(right)) {
                    (true, false) => (left, right),
                    (false, true) => (right, left),
                    _ => return unsupported("a join condition that does not compare the joined table with an earlier one"),
                };
                let foreign = Scope::column_of(table, &foreign.column)?.name().clone();
                on.push((scope.resolve(local)?.0, foreign));
            }
            let on = NonEmpty::new(on).ok_or_else(|| report!(MongoInterfaceError::unsupported("a join with no condition")))?;
            joins.push(Join {
                table: table.name().clone(),
                kind: join.kind,
                on,
            });
            scope.joined.push(table);
        }
        Ok((
            Source {
                table: scope.base.name().clone(),
                joins,
            },
            scope,
        ))
    }

    fn select(&self, select: &sql::Select) -> Planned<Plan> {
        let (source, scope) = self.source(&select.from)?;
        let filter = select.filter.as_ref().map(|predicate| self.filter(predicate, &scope)).transpose()?;
        let page = self.page(select.limit.as_ref(), select.offset.as_ref())?;
        let grouped = select.distinct || !select.group_by.is_empty();

        if !grouped && select.items.as_slice() == [SelectItem::CountStar] {
            return Ok(Plan::Count(Count { source, filter }));
        }

        if !grouped && select.items.iter().all(|item| matches!(item, SelectItem::Column(_))) {
            let columns = select
                .items
                .iter()
                .map(|item| match item {
                    SelectItem::Column(column) => scope.resolve(column).map(|(path, found)| Output::new(path, found)),
                    SelectItem::CountStar | SelectItem::Length(_) => unsupported("an expression in a plain select"),
                })
                .collect::<Planned<Vec<_>>>()?;
            let order = select
                .order
                .iter()
                .map(|(column, direction)| {
                    let (path, found) = scope.resolve(column)?;
                    Ok(SortKey {
                        // A column of a left-joined table is NULL when there is no match.
                        nullable: found.is_nullable() || path.is_joined(),
                        column: path,
                        descending: *direction == Direction::Descending,
                    })
                })
                .collect::<Planned<Vec<_>>>()?;
            return Ok(Plan::Find(Find {
                source,
                filter,
                columns,
                order,
                page,
            }));
        }

        if !source.joins.is_empty() {
            return unsupported("DISTINCT or GROUP BY over a join");
        }
        if !grouped {
            return unsupported("an aggregate mixed with columns without GROUP BY");
        }
        let base_name = |column: &sql::ColumnRef| scope.base_column(column).map(|found| found.name().clone());
        let length_name = |column: &str| Scope::column_of(scope.base, column).map(|found| found.name().clone());
        let keys = if select.group_by.is_empty() {
            // DISTINCT groups by everything it selects.
            select
                .items
                .iter()
                .map(|item| match item {
                    SelectItem::Column(column) => base_name(column).map(GroupKey::Column),
                    SelectItem::Length(column) => length_name(column).map(GroupKey::Length),
                    SelectItem::CountStar => unsupported("COUNT with DISTINCT"),
                })
                .collect::<Planned<Vec<_>>>()?
        } else {
            select
                .group_by
                .iter()
                .map(|key| match key {
                    sql::GroupKey::Column(column) => base_name(column).map(GroupKey::Column),
                    sql::GroupKey::Length(column) => length_name(column).map(GroupKey::Length),
                })
                .collect::<Planned<Vec<_>>>()?
        };
        let position = |wanted: &GroupKey| {
            keys.iter()
                .position(|key| key == wanted)
                .ok_or_else(|| report!(MongoInterfaceError::unsupported("selecting or sorting by a column that is not grouped")))
        };
        let outputs = select
            .items
            .iter()
            .map(|item| match item {
                SelectItem::CountStar => Ok(GroupOutput::Count),
                SelectItem::Column(column) => position(&GroupKey::Column(base_name(column)?)).map(GroupOutput::Key),
                SelectItem::Length(column) => position(&GroupKey::Length(length_name(column)?)).map(GroupOutput::Key),
            })
            .collect::<Planned<Vec<_>>>()?;
        let order = select
            .order
            .iter()
            .map(|(column, direction)| {
                Ok((position(&GroupKey::Column(base_name(column)?))?, *direction == Direction::Descending))
            })
            .collect::<Planned<Vec<_>>>()?;
        let keys = NonEmpty::new(keys.clone()).ok_or_else(|| report!(MongoInterfaceError::unsupported("grouping by nothing")))?;
        Ok(Plan::Group(Group {
            table: source.table,
            filter,
            keys,
            outputs,
            order,
            page,
        }))
    }

    fn returning(table: &Table, columns: &[sql::ColumnRef]) -> Planned<Vec<Output>> {
        let scope = Scope {
            base: table,
            joined: Vec::new(),
        };
        columns
            .iter()
            .map(|column| scope.base_column(column).map(|found| Output::new(ColumnPath::Base(found.name().clone()), found)))
            .collect()
    }

    fn not_null(column: &Column) -> Planned<()> {
        if column.is_nullable() {
            Ok(())
        } else {
            Err(report!(MongoInterfaceError::NotNullViolation {
                column: column.name().to_string()
            }))
        }
    }

    fn insert(&self, insert: &sql::Insert) -> Planned<Insert> {
        let table = self.catalog.table(&insert.table)?;
        for name in &insert.columns {
            Scope::column_of(table, name)?;
        }
        let mut rows = Vec::with_capacity(insert.rows.len());
        for row in &insert.rows {
            let mut cells = Vec::new();
            for column in table.columns() {
                let given = insert
                    .columns
                    .iter()
                    .position(|name| name == column.name().as_str())
                    .and_then(|position| row.get(position));
                let cell = match given {
                    Some(sql::InsertValue::Operand(operand)) => self.operand(operand)?.into_value().map(Cell::Value),
                    Some(sql::InsertValue::Default) | None => match column.default() {
                        ColumnDefault::None => None,
                        ColumnDefault::Now => Some(Cell::Now),
                        ColumnDefault::EpochText => Some(Cell::EpochText),
                        ColumnDefault::Sequence => Some(Cell::Sequence),
                        ColumnDefault::Constant(value) => Some(Cell::Value(value.clone())),
                    },
                };
                match cell {
                    Some(cell) => cells.push((column.name().clone(), cell)),
                    None => Self::not_null(column)?,
                }
            }
            rows.push(NewRow(cells));
        }
        let rows = NonEmpty::new(rows).ok_or_else(|| report!(MongoInterfaceError::unsupported("an insert of no rows")))?;
        let on_conflict = match &insert.conflict {
            None => OnConflict::Fail,
            Some(sql::Conflict::Nothing) => OnConflict::Skip,
            Some(sql::Conflict::Update { target, assignments }) => {
                let key = target
                    .iter()
                    .map(|name| Scope::column_of(table, name).map(|column| column.name().clone()))
                    .collect::<Planned<Vec<_>>>()?;
                let key = NonEmpty::new(key).ok_or_else(|| report!(MongoInterfaceError::unsupported("an upsert without a conflict target")))?;
                // PostgreSQL refuses a conflict target that no unique index backs. Without one,
                // two sessions could each find no row and each insert it.
                let backed = table.unique_keys().iter().any(|unique| {
                    unique.columns().iter().count() == key.iter().count()
                        && unique.columns().iter().all(|column| key.iter().any(|own| own == column))
                });
                if !backed {
                    return unsupported("an upsert whose conflict target is not a unique key");
                }
                let has_key = |row: &NewRow| key.iter().all(|column| row.0.iter().any(|(name, _)| name == column));
                if !rows.iter().all(has_key) {
                    return unsupported("an upsert whose conflict key is NULL");
                }
                let changes = assignments
                    .iter()
                    .map(|(name, assignment)| {
                        let column = Scope::column_of(table, name)?;
                        let change = match assignment {
                            sql::UpsertAssignment::Set(operand) => match self.operand(operand)? {
                                Datum::Value(value) => UpsertChange::Set(value),
                                Datum::Null => {
                                    Self::not_null(column)?;
                                    UpsertChange::Unset
                                }
                            },
                            sql::UpsertAssignment::Increment(operand) => match self.operand(operand)? {
                                Datum::Value(value) => UpsertChange::Increment(value),
                                Datum::Null => return unsupported("adding NULL to a column"),
                            },
                            sql::UpsertAssignment::Excluded(source) => {
                                UpsertChange::FromNewRow(Scope::column_of(table, source)?.name().clone())
                            }
                        };
                        Ok((column.name().clone(), change))
                    })
                    .collect::<Planned<Vec<_>>>()?;
                OnConflict::Update { key, changes }
            }
        };
        Ok(Insert {
            table: table.name().clone(),
            rows,
            on_conflict,
            returning: Self::returning(table, &insert.returning)?,
        })
    }

    fn target(&self, table: &Table, predicate: Option<&Predicate>) -> Planned<Target> {
        let scope = Scope {
            base: table,
            joined: Vec::new(),
        };
        Ok(match predicate.map(|predicate| self.filter(predicate, &scope)).transpose()? {
            Some(filter) if filter.names_one_row(table) => Target::OneRow(filter),
            filter => Target::ManyRows(filter),
        })
    }

    fn update(&self, update: &sql::Update) -> Planned<Update> {
        let table = self.catalog.table(&update.table)?;
        let mut changes = Changes::default();
        for (name, assignment) in &update.assignments {
            let column = Scope::column_of(table, name)?;
            match assignment {
                sql::Assignment::Set(operand) => match self.operand(operand)? {
                    Datum::Value(value) => {
                        changes.set.insert(column.name().as_str(), value);
                    }
                    Datum::Null => {
                        Self::not_null(column)?;
                        changes.unset.push(column.name().clone());
                    }
                },
                sql::Assignment::Increment(operand) => match self.operand(operand)? {
                    Datum::Value(value) => {
                        changes.increment.insert(column.name().as_str(), value);
                    }
                    Datum::Null => return unsupported("adding NULL to a column"),
                },
            }
        }
        Ok(Update {
            table: table.name().clone(),
            target: self.target(table, update.filter.as_ref())?,
            changes,
            returning: Self::returning(table, &update.returning)?,
        })
    }

    fn delete(&self, delete: &sql::Delete) -> Planned<Delete> {
        let table = self.catalog.table(&delete.table)?;
        Ok(Delete {
            table: table.name().clone(),
            target: self.target(table, delete.filter.as_ref())?,
            returning: Self::returning(table, &delete.returning)?,
        })
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::panic)]
    use super::*;

    const CATALOG: &str = r#"{
      "intent": {"columns": [
        {"name": "payment_id", "type": "varchar", "not_null": true},
        {"name": "merchant_id", "type": "varchar", "not_null": true},
        {"name": "status", "type": "varchar", "not_null": true, "default": "'pending'::varchar"},
        {"name": "note", "type": "varchar"},
        {"name": "id", "type": "int4", "not_null": true, "default": "nextval('s'::regclass)"}],
        "primary_key": ["payment_id", "merchant_id"]},
      "attempt": {"columns": [
        {"name": "attempt_id", "type": "varchar", "not_null": true},
        {"name": "payment_id", "type": "varchar", "not_null": true},
        {"name": "status", "type": "varchar", "not_null": true}],
        "primary_key": ["attempt_id"]}
    }"#;

    fn plan(sql: &str, binds: &[Datum]) -> Planned<Plan> {
        let catalog = Catalog::from_json(CATALOG).unwrap();
        Planner::new(&catalog, binds).plan(&sql::parse(sql).unwrap())
    }

    #[test]
    fn an_upsert_needs_a_unique_key_as_its_conflict_target() {
        let upsert = |target: &str| {
            plan(
                &format!(r#"INSERT INTO "intent" ("payment_id", "merchant_id", "note") VALUES ($1, $2, $3) ON CONFLICT ({target}) DO UPDATE SET "note" = excluded."note""#),
                &[text("p"), text("m"), text("n")],
            )
        };
        assert!(upsert(r#""payment_id", "merchant_id""#).is_ok());
        assert!(upsert(r#""merchant_id", "payment_id""#).is_ok());
        // Half of the primary key, and a column with no unique index at all.
        assert!(upsert(r#""payment_id""#).is_err());
        assert!(upsert(r#""note""#).is_err());
    }

    fn text(value: &str) -> Datum {
        Datum::Value(Bson::String(value.to_string()))
    }

    #[test]
    fn unknown_names_and_missing_binds_fail_before_anything_runs() {
        let unknown_column = plan(r#"SELECT "intent"."nope" FROM "intent""#, &[]).unwrap_err();
        assert!(matches!(unknown_column.current_context(), MongoInterfaceError::UnknownColumn { .. }));
        let unknown_table = plan(r#"SELECT "x"."a" FROM "x""#, &[]).unwrap_err();
        assert!(matches!(unknown_table.current_context(), MongoInterfaceError::UnknownTable { .. }));
        let missing_bind = plan(r#"SELECT "intent"."note" FROM "intent" WHERE ("intent"."note" = $1)"#, &[]).unwrap_err();
        assert!(matches!(missing_bind.current_context(), MongoInterfaceError::MissingBind { number: 1 }));
    }

    #[test]
    fn an_insert_is_fully_checked_and_defaults_are_chosen() {
        let Plan::Insert(insert) = plan(
            r#"INSERT INTO "intent" ("payment_id", "merchant_id", "status", "note") VALUES ($1, $2, DEFAULT, $3)"#,
            &[text("p"), text("m"), Datum::Null],
        )
        .unwrap() else {
            panic!("not an insert");
        };
        let NewRow(cells) = insert.rows.first();
        let cell = |name: &str| cells.iter().find(|(column, _)| column.as_str() == name).map(|(_, cell)| cell.clone());
        assert_eq!(cell("status"), Some(Cell::Value(Bson::String("pending".into()))));
        assert_eq!(cell("id"), Some(Cell::Sequence));
        assert_eq!(cell("note"), None, "NULL is an absent field");

        let not_null = plan(r#"INSERT INTO "intent" ("payment_id", "merchant_id") VALUES ($1, $2)"#, &[text("p"), Datum::Null]).unwrap_err();
        assert!(matches!(not_null.current_context(), MongoInterfaceError::NotNullViolation { .. }));
    }

    #[test]
    fn a_write_knows_whether_it_names_one_row() {
        let by_key = r#"UPDATE "intent" SET "note" = $1 WHERE (("intent"."payment_id" = $2) AND ("intent"."merchant_id" = $3))"#;
        let Plan::Update(update) = plan(by_key, &[text("n"), text("p"), text("m")]).unwrap() else {
            panic!("not an update");
        };
        assert!(matches!(update.target, Target::OneRow(_)));
        let by_merchant = r#"UPDATE "intent" SET "note" = $1 WHERE ("intent"."merchant_id" = $2)"#;
        let Plan::Update(update) = plan(by_merchant, &[Datum::Null, text("m")]).unwrap() else {
            panic!("not an update");
        };
        assert!(matches!(update.target, Target::ManyRows(Some(_))));
        assert_eq!(update.changes.unset.len(), 1, "setting NULL removes the field");
    }

    #[test]
    fn joins_resolve_columns_to_their_tables() {
        let Plan::Find(find) = plan(
            r#"SELECT "intent"."status", "attempt"."status" FROM ("intent" INNER JOIN "attempt" ON ("attempt"."payment_id" = "intent"."payment_id")) WHERE (("intent"."merchant_id" = $1) AND ("attempt"."status" = $2))"#,
            &[text("m"), text("failed")],
        )
        .unwrap() else {
            panic!("not a find");
        };
        assert_eq!(find.columns.iter().map(|output| output.path.field()).collect::<Vec<_>>(), vec!["status", "attempt.status"]);
        let (early, late) = find.filter.unwrap().split_for_join();
        assert!(early.is_some_and(|filter| !filter.uses_join()));
        assert!(late.is_some_and(|filter| filter.uses_join()));
    }

    #[test]
    fn like_patterns_become_anchored_expressions() {
        assert_eq!(like_to_regex("test_%"), "^test..*$");
        assert_eq!(like_to_regex("a.b%"), "^a\\.b.*$");
        assert_eq!(like_to_regex("100\\%"), "^100\\%$");
    }
}
