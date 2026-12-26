//! Reads the SQL text Diesel generates into a structured statement.
//!
//! This is the first of two parsing steps. It turns text into structure and decides nothing about
//! meaning: names are still plain text and bind parameters are still positions. The second step,
//! in [`crate::plan`], resolves the statement against the catalog and the bind values.
//!
//! Diesel's output is regular: quoted identifiers, numbered placeholders, parenthesised
//! conditions. Anything outside the shapes read here is refused with an error, so an unknown
//! shape fails loudly instead of being answered wrongly.
//!
//! The types keep illegal combinations out: `DEFAULT` exists only as an insert value, and
//! `excluded.column` only as an upsert assignment.

use error_stack::report;

use crate::errors::{CustomResult, MongoInterfaceError};

/// A value written in the statement.
#[derive(Debug, Clone, PartialEq)]
pub enum Operand {
    /// `$n`, zero based.
    Bind(usize),
    /// `NULL`
    Null,
    /// An integer literal.
    Integer(i64),
    /// A string literal.
    Text(String),
    /// `TRUE` or `FALSE`.
    Boolean(bool),
}

/// A value position in `INSERT ... VALUES`.
#[derive(Debug, Clone, PartialEq)]
pub enum InsertValue {
    /// The `DEFAULT` keyword.
    Default,
    /// A given value.
    Operand(Operand),
}

/// A column as written: `"table"."column"` or `"column"`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ColumnRef {
    /// The table qualifier, when written.
    pub table: Option<String>,
    /// The column name.
    pub column: String,
}

/// A comparison operator.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Comparison {
    /// `=`
    Eq,
    /// `!=` or `<>`
    Ne,
    /// `<`
    Lt,
    /// `<=`
    Lte,
    /// `>`
    Gt,
    /// `>=`
    Gte,
}

/// A `WHERE` condition.
#[derive(Debug, Clone, PartialEq)]
pub enum Predicate {
    /// All of these.
    And(Vec<Self>),
    /// Any of these.
    Or(Vec<Self>),
    /// `column <op> value`
    Compare {
        /// Left-hand column.
        column: ColumnRef,
        /// Operator.
        op: Comparison,
        /// Right-hand value.
        value: Operand,
    },
    /// `column <op> other_column`
    CompareColumns {
        /// Left-hand column.
        left: ColumnRef,
        /// Operator.
        op: Comparison,
        /// Right-hand column.
        right: ColumnRef,
    },
    /// `column IS [NOT] DISTINCT FROM value`: equality that treats NULL as a value.
    NullSafeEquals {
        /// The column.
        column: ColumnRef,
        /// The value, which may be NULL.
        value: Operand,
        /// True for `IS DISTINCT FROM`.
        negated: bool,
    },
    /// `column IS [NOT] NULL`
    IsNull {
        /// The column.
        column: ColumnRef,
        /// True for `IS NOT NULL`.
        negated: bool,
    },
    /// `column = ANY(array)`, `column != ALL(array)`, or `column [NOT] IN (...)`
    InList {
        /// The column.
        column: ColumnRef,
        /// One array bind, or the listed values.
        values: Vec<Operand>,
        /// True for the `NOT IN` / `!= ALL` forms.
        negated: bool,
    },
    /// `column [NOT] LIKE pattern`
    Like {
        /// The column.
        column: ColumnRef,
        /// The pattern, with `%` and `_` wildcards.
        pattern: Operand,
        /// True for `NOT LIKE`.
        negated: bool,
    },
}

/// One entry of a `SELECT` list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SelectItem {
    /// A column.
    Column(ColumnRef),
    /// `COUNT(*)`
    CountStar,
    /// `length(column)`
    Length(String),
}

/// One entry of a `GROUP BY` list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GroupKey {
    /// A column.
    Column(ColumnRef),
    /// `length(column)`
    Length(String),
}

/// The kind of a join.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum JoinKind {
    /// Rows without a match are dropped.
    Inner,
    /// Rows without a match are kept, with NULL for the joined columns.
    Left,
}

/// One `JOIN ... ON ...`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Join {
    /// Inner or left.
    pub kind: JoinKind,
    /// The table joined in.
    pub table: String,
    /// The column pairs compared for equality.
    pub on: Vec<(ColumnRef, ColumnRef)>,
}

/// The `FROM` clause.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct From {
    /// The first table.
    pub table: String,
    /// Joins, in the order they apply.
    pub joins: Vec<Join>,
}

/// Sort direction.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Direction {
    /// Smallest first.
    Ascending,
    /// Largest first.
    Descending,
}

/// A `SELECT` statement.
#[derive(Debug, Clone, PartialEq)]
pub struct Select {
    /// `DISTINCT`
    pub distinct: bool,
    /// The select list.
    pub items: Vec<SelectItem>,
    /// `FROM`
    pub from: From,
    /// `WHERE`
    pub filter: Option<Predicate>,
    /// `GROUP BY`
    pub group_by: Vec<GroupKey>,
    /// `ORDER BY`
    pub order: Vec<(ColumnRef, Direction)>,
    /// `LIMIT`
    pub limit: Option<Operand>,
    /// `OFFSET`
    pub offset: Option<Operand>,
}

/// The right-hand side of an `UPDATE ... SET` assignment.
#[derive(Debug, Clone, PartialEq)]
pub enum Assignment {
    /// `column = value`
    Set(Operand),
    /// `column = column + value`
    Increment(Operand),
}

/// The right-hand side of an assignment in `ON CONFLICT ... DO UPDATE SET`.
#[derive(Debug, Clone, PartialEq)]
pub enum UpsertAssignment {
    /// `column = value`
    Set(Operand),
    /// `column = column + value`
    Increment(Operand),
    /// `column = excluded.other`: the value the insert would have written.
    Excluded(String),
}

/// An `ON CONFLICT` clause.
#[derive(Debug, Clone, PartialEq)]
pub enum Conflict {
    /// `DO NOTHING`: skip rows that already exist.
    Nothing,
    /// `(target) DO UPDATE SET ...`
    Update {
        /// The columns of the unique key named as the conflict target.
        target: Vec<String>,
        /// What to change on the existing row.
        assignments: Vec<(String, UpsertAssignment)>,
    },
}

/// An `INSERT` statement.
#[derive(Debug, Clone, PartialEq)]
pub struct Insert {
    /// Target table.
    pub table: String,
    /// Target columns.
    pub columns: Vec<String>,
    /// One entry per row.
    pub rows: Vec<Vec<InsertValue>>,
    /// `ON CONFLICT`, when present.
    pub conflict: Option<Conflict>,
    /// `RETURNING` columns; empty when absent.
    pub returning: Vec<ColumnRef>,
}

/// An `UPDATE` statement.
#[derive(Debug, Clone, PartialEq)]
pub struct Update {
    /// Target table.
    pub table: String,
    /// `SET` assignments.
    pub assignments: Vec<(String, Assignment)>,
    /// `WHERE`
    pub filter: Option<Predicate>,
    /// `RETURNING` columns; empty when absent.
    pub returning: Vec<ColumnRef>,
}

/// A `DELETE` statement.
#[derive(Debug, Clone, PartialEq)]
pub struct Delete {
    /// Target table.
    pub table: String,
    /// `WHERE`
    pub filter: Option<Predicate>,
    /// `RETURNING` columns; empty when absent.
    pub returning: Vec<ColumnRef>,
}

/// A statement, read but not yet resolved.
#[derive(Debug, Clone, PartialEq)]
pub enum Statement {
    /// `SELECT` of an integer expression with no table, such as the health check's `SELECT 1 + 1`.
    Constant(i64),
    /// `SELECT`
    Select(Select),
    /// `INSERT`
    Insert(Insert),
    /// `UPDATE`
    Update(Update),
    /// `DELETE`
    Delete(Delete),
}

#[derive(Debug, Clone, PartialEq)]
enum Token {
    /// A double-quoted identifier.
    Quoted(String),
    /// A bare word, as written.
    Word(String),
    Placeholder(usize),
    Number(i64),
    Text(String),
    Symbol(&'static str),
}

fn tokenize(sql: &str) -> CustomResult<Vec<Token>, MongoInterfaceError> {
    let malformed = |what: &str, position: usize| {
        report!(MongoInterfaceError::SqlSyntax {
            expected: what.to_string(),
            position,
        })
    };
    let mut tokens = Vec::new();
    let mut chars = sql.chars().peekable();
    while let Some(&c) = chars.peek() {
        match c {
            c if c.is_whitespace() => {
                chars.next();
            }
            '"' => {
                chars.next();
                tokens.push(Token::Quoted(chars.by_ref().take_while(|ch| *ch != '"').collect()));
            }
            '\'' => {
                chars.next();
                let mut text = String::new();
                while let Some(ch) = chars.next() {
                    if ch != '\'' {
                        text.push(ch);
                    } else if chars.peek() == Some(&'\'') {
                        chars.next();
                        text.push('\'');
                    } else {
                        break;
                    }
                }
                tokens.push(Token::Text(text));
            }
            '$' => {
                chars.next();
                let mut digits = String::new();
                while let Some(&d) = chars.peek().filter(|d| d.is_ascii_digit()) {
                    digits.push(d);
                    chars.next();
                }
                let number: usize = digits.parse().map_err(|_| malformed("a placeholder number", tokens.len()))?;
                tokens.push(Token::Placeholder(
                    number.checked_sub(1).ok_or_else(|| malformed("a placeholder from $1", tokens.len()))?,
                ));
            }
            c if c.is_ascii_digit() => {
                let mut digits = String::new();
                while let Some(&d) = chars.peek().filter(|d| d.is_ascii_digit()) {
                    digits.push(d);
                    chars.next();
                }
                tokens.push(Token::Number(digits.parse().map_err(|_| malformed("an integer", tokens.len()))?));
            }
            c if c.is_ascii_alphabetic() || c == '_' => {
                let mut word = String::new();
                while let Some(&w) = chars.peek().filter(|w| w.is_ascii_alphanumeric() || **w == '_') {
                    word.push(w);
                    chars.next();
                }
                tokens.push(Token::Word(word));
            }
            _ => {
                chars.next();
                let two = match (c, chars.peek().copied()) {
                    ('!', Some('=')) => Some("!="),
                    ('<', Some('>')) => Some("<>"),
                    ('<', Some('=')) => Some("<="),
                    ('>', Some('=')) => Some(">="),
                    _ => None,
                };
                if let Some(symbol) = two {
                    chars.next();
                    tokens.push(Token::Symbol(symbol));
                    continue;
                }
                tokens.push(Token::Symbol(match c {
                    '(' => "(",
                    ')' => ")",
                    ',' => ",",
                    '.' => ".",
                    '=' => "=",
                    '<' => "<",
                    '>' => ">",
                    '*' => "*",
                    '+' => "+",
                    ';' => ";",
                    other => {
                        return Err(report!(MongoInterfaceError::unsupported(format!("character `{other}`"))))
                    }
                }));
            }
        }
    }
    Ok(tokens)
}

type Parsed<T> = CustomResult<T, MongoInterfaceError>;

struct Parser {
    tokens: Vec<Token>,
    position: usize,
}

impl Parser {
    fn peek(&self) -> Option<&Token> {
        self.tokens.get(self.position)
    }

    fn advance(&mut self) -> Option<Token> {
        let token = self.tokens.get(self.position).cloned();
        self.position += 1;
        token
    }

    fn expected<T>(&self, what: &str) -> Parsed<T> {
        Err(report!(MongoInterfaceError::SqlSyntax {
            expected: what.to_string(),
            position: self.position,
        }))
    }

    fn unsupported<T>(&self, construct: &str) -> Parsed<T> {
        Err(report!(MongoInterfaceError::unsupported(construct)))
    }

    fn at_word(&self, word: &str) -> bool {
        matches!(self.peek(), Some(Token::Word(found)) if found.eq_ignore_ascii_case(word))
    }

    fn eat_word(&mut self, word: &str) -> bool {
        let matched = self.at_word(word);
        if matched {
            self.position += 1;
        }
        matched
    }

    fn eat_symbol(&mut self, symbol: &str) -> bool {
        let matched = matches!(self.peek(), Some(Token::Symbol(found)) if *found == symbol);
        if matched {
            self.position += 1;
        }
        matched
    }

    fn expect_word(&mut self, word: &str) -> Parsed<()> {
        if self.eat_word(word) {
            Ok(())
        } else {
            self.expected(word)
        }
    }

    fn expect_symbol(&mut self, symbol: &str) -> Parsed<()> {
        if self.eat_symbol(symbol) {
            Ok(())
        } else {
            self.expected(&format!("`{symbol}`"))
        }
    }

    fn quoted(&mut self, what: &str) -> Parsed<String> {
        match self.peek() {
            Some(Token::Quoted(name)) => {
                let name = name.clone();
                self.position += 1;
                Ok(name)
            }
            _ => self.expected(what),
        }
    }

    fn column_ref(&mut self) -> Parsed<ColumnRef> {
        let first = self.quoted("a quoted column name")?;
        if self.eat_symbol(".") {
            Ok(ColumnRef {
                table: Some(first),
                column: self.quoted("a column name after `.`")?,
            })
        } else {
            Ok(ColumnRef {
                table: None,
                column: first,
            })
        }
    }

    fn column_refs(&mut self) -> Parsed<Vec<ColumnRef>> {
        let mut columns = vec![self.column_ref()?];
        while self.eat_symbol(",") {
            columns.push(self.column_ref()?);
        }
        Ok(columns)
    }

    fn names(&mut self) -> Parsed<Vec<String>> {
        let mut names = vec![self.quoted("a quoted name")?];
        while self.eat_symbol(",") {
            names.push(self.quoted("a quoted name")?);
        }
        Ok(names)
    }

    /// `length(column)`, where the column is written bare or quoted.
    fn length_of(&mut self) -> Parsed<Option<String>> {
        if !self.at_word("length") {
            return Ok(None);
        }
        self.position += 1;
        self.expect_symbol("(")?;
        let column = match self.advance() {
            Some(Token::Word(name) | Token::Quoted(name)) => name,
            _ => return self.expected("a column name inside length()"),
        };
        self.expect_symbol(")")?;
        Ok(Some(column))
    }

    fn operand(&mut self) -> Parsed<Operand> {
        let operand = match self.peek() {
            Some(Token::Placeholder(index)) => Operand::Bind(*index),
            Some(Token::Number(number)) => Operand::Integer(*number),
            Some(Token::Text(text)) => Operand::Text(text.clone()),
            Some(Token::Word(word)) if word.eq_ignore_ascii_case("NULL") => Operand::Null,
            Some(Token::Word(word)) if word.eq_ignore_ascii_case("TRUE") => Operand::Boolean(true),
            Some(Token::Word(word)) if word.eq_ignore_ascii_case("FALSE") => Operand::Boolean(false),
            _ => return self.expected("a value"),
        };
        self.position += 1;
        Ok(operand)
    }

    fn predicate(&mut self) -> Parsed<Predicate> {
        let mut any = vec![self.conjunction()?];
        while self.eat_word("OR") {
            any.push(self.conjunction()?);
        }
        Ok(match any.len() {
            1 => any.remove(0),
            _ => Predicate::Or(any),
        })
    }

    fn conjunction(&mut self) -> Parsed<Predicate> {
        let mut all = vec![self.condition()?];
        while self.eat_word("AND") {
            all.push(self.condition()?);
        }
        Ok(match all.len() {
            1 => all.remove(0),
            _ => Predicate::And(all),
        })
    }

    fn condition(&mut self) -> Parsed<Predicate> {
        if self.eat_symbol("(") {
            let inner = self.predicate()?;
            self.expect_symbol(")")?;
            return Ok(inner);
        }
        let column = self.column_ref()?;
        if self.eat_word("IS") {
            let negated = self.eat_word("NOT");
            if self.eat_word("DISTINCT") {
                self.expect_word("FROM")?;
                return Ok(Predicate::NullSafeEquals {
                    column,
                    value: self.operand()?,
                    // `IS NOT DISTINCT FROM` is the equality; `IS DISTINCT FROM` its negation.
                    negated: !negated,
                });
            }
            self.expect_word("NULL")?;
            return Ok(Predicate::IsNull { column, negated });
        }
        let negated = self.eat_word("NOT");
        if self.eat_word("BETWEEN") {
            // `BETWEEN low AND high` is `>= low AND <= high`; its negation is `< low OR > high`.
            let low = self.operand()?;
            self.expect_word("AND")?;
            let high = self.operand()?;
            let bound = |op, value| Predicate::Compare {
                column: column.clone(),
                op,
                value,
            };
            return Ok(if negated {
                Predicate::Or(vec![bound(Comparison::Lt, low), bound(Comparison::Gt, high)])
            } else {
                Predicate::And(vec![bound(Comparison::Gte, low), bound(Comparison::Lte, high)])
            });
        }
        if self.eat_word("LIKE") {
            let pattern = self.operand()?;
            return Ok(Predicate::Like { column, pattern, negated });
        }
        if self.eat_word("IN") {
            self.expect_symbol("(")?;
            let mut values = vec![self.operand()?];
            while self.eat_symbol(",") {
                values.push(self.operand()?);
            }
            self.expect_symbol(")")?;
            return Ok(Predicate::InList { column, values, negated });
        }
        if negated {
            return self.expected("LIKE, IN or BETWEEN after NOT");
        }
        let op = match self.advance() {
            Some(Token::Symbol("=")) => Comparison::Eq,
            Some(Token::Symbol("!=" | "<>")) => Comparison::Ne,
            Some(Token::Symbol("<")) => Comparison::Lt,
            Some(Token::Symbol("<=")) => Comparison::Lte,
            Some(Token::Symbol(">")) => Comparison::Gt,
            Some(Token::Symbol(">=")) => Comparison::Gte,
            Some(Token::Word(word)) if word.eq_ignore_ascii_case("ILIKE") => {
                return self.unsupported("ILIKE");
            }
            _ => {
                self.position = self.position.saturating_sub(1);
                return self.expected("a comparison operator");
            }
        };
        // `= ANY($n)` and `!= ALL($n)` are how Diesel writes "in this list" for PostgreSQL.
        let any = self.eat_word("ANY");
        if any || self.eat_word("ALL") {
            self.expect_symbol("(")?;
            let values = vec![self.operand()?];
            self.expect_symbol(")")?;
            return match (op, any) {
                (Comparison::Eq, true) => Ok(Predicate::InList { column, values, negated: false }),
                (Comparison::Ne, false) => Ok(Predicate::InList { column, values, negated: true }),
                _ => self.unsupported("this ANY/ALL comparison"),
            };
        }
        if matches!(self.peek(), Some(Token::Quoted(_))) {
            return Ok(Predicate::CompareColumns {
                left: column,
                op,
                right: self.column_ref()?,
            });
        }
        let value = self.operand()?;
        Ok(Predicate::Compare { column, op, value })
    }

    fn filter(&mut self) -> Parsed<Option<Predicate>> {
        if self.eat_word("WHERE") {
            Ok(Some(self.predicate()?))
        } else {
            Ok(None)
        }
    }

    fn returning(&mut self) -> Parsed<Vec<ColumnRef>> {
        if self.eat_word("RETURNING") {
            self.column_refs()
        } else {
            Ok(Vec::new())
        }
    }

    fn end(&mut self) -> Parsed<()> {
        self.eat_symbol(";");
        if self.peek().is_some() {
            return self.expected("the end of the statement");
        }
        Ok(())
    }

    /// `"a"` or `(<table expression> INNER|LEFT [OUTER] JOIN "b" ON (...))`, nested for each join.
    fn table_expression(&mut self) -> Parsed<From> {
        if !self.eat_symbol("(") {
            if self.at_word("SELECT") {
                return self.unsupported("a sub-select");
            }
            return Ok(From {
                table: self.quoted("a quoted table name")?,
                joins: Vec::new(),
            });
        }
        let mut from = self.table_expression()?;
        let kind = if self.eat_word("INNER") {
            JoinKind::Inner
        } else if self.eat_word("LEFT") {
            self.eat_word("OUTER");
            JoinKind::Left
        } else {
            return self.unsupported("a join other than INNER or LEFT");
        };
        self.expect_word("JOIN")?;
        let table = self.quoted("a quoted table name")?;
        self.expect_word("ON")?;
        let mut on = Vec::new();
        self.join_condition(&mut on)?;
        self.expect_symbol(")")?;
        from.joins.push(Join { kind, table, on });
        Ok(from)
    }

    /// Column equalities joined by `AND`, with any amount of parentheses.
    fn join_condition(&mut self, pairs: &mut Vec<(ColumnRef, ColumnRef)>) -> Parsed<()> {
        loop {
            if self.eat_symbol("(") {
                self.join_condition(pairs)?;
                self.expect_symbol(")")?;
            } else {
                let left = self.column_ref()?;
                if !self.eat_symbol("=") {
                    return self.unsupported("a join condition other than column equality");
                }
                pairs.push((left, self.column_ref()?));
            }
            if !self.eat_word("AND") {
                return Ok(());
            }
        }
    }

    fn select(&mut self) -> Parsed<Statement> {
        if let Some(Token::Number(first)) = self.peek() {
            let mut total = *first;
            self.position += 1;
            while self.eat_symbol("+") {
                match self.advance() {
                    Some(Token::Number(next)) => total = total.saturating_add(next),
                    _ => return self.expected("an integer"),
                }
            }
            self.end()?;
            return Ok(Statement::Constant(total));
        }
        let distinct = self.eat_word("DISTINCT");
        let mut items = Vec::new();
        loop {
            items.push(if self.eat_word("COUNT") {
                self.expect_symbol("(")?;
                if !self.eat_symbol("*") {
                    return self.unsupported("COUNT of anything but *");
                }
                self.expect_symbol(")")?;
                SelectItem::CountStar
            } else if let Some(column) = self.length_of()? {
                SelectItem::Length(column)
            } else if matches!(self.peek(), Some(Token::Word(_))) {
                return self.unsupported("a function or expression in the select list");
            } else {
                SelectItem::Column(self.column_ref()?)
            });
            if !self.eat_symbol(",") {
                break;
            }
        }
        self.expect_word("FROM")?;
        let from = self.table_expression()?;
        let filter = self.filter()?;
        let mut group_by = Vec::new();
        if self.eat_word("GROUP") {
            self.expect_word("BY")?;
            loop {
                group_by.push(match self.length_of()? {
                    Some(column) => GroupKey::Length(column),
                    None => GroupKey::Column(self.column_ref()?),
                });
                if !self.eat_symbol(",") {
                    break;
                }
            }
        }
        if self.at_word("HAVING") || self.at_word("FOR") || self.at_word("UNION") {
            return self.unsupported("HAVING, FOR UPDATE and UNION");
        }
        let mut order = Vec::new();
        if self.eat_word("ORDER") {
            self.expect_word("BY")?;
            loop {
                let column = self.column_ref()?;
                let direction = if self.eat_word("DESC") {
                    Direction::Descending
                } else {
                    self.eat_word("ASC");
                    Direction::Ascending
                };
                if self.at_word("NULLS") {
                    return self.unsupported("NULLS FIRST / NULLS LAST");
                }
                order.push((column, direction));
                if !self.eat_symbol(",") {
                    break;
                }
            }
        }
        let limit = if self.eat_word("LIMIT") { Some(self.operand()?) } else { None };
        let offset = if self.eat_word("OFFSET") { Some(self.operand()?) } else { None };
        if self.at_word("FOR") {
            return self.unsupported("FOR UPDATE and other row locks");
        }
        self.end()?;
        Ok(Statement::Select(Select {
            distinct,
            items,
            from,
            filter,
            group_by,
            order,
            limit,
            offset,
        }))
    }

    fn upsert_assignments(&mut self) -> Parsed<Vec<(String, UpsertAssignment)>> {
        let mut assignments = Vec::new();
        loop {
            let column = self.column_ref()?.column;
            self.expect_symbol("=")?;
            let wrapped = self.eat_symbol("(");
            let assignment = if self.eat_word("EXCLUDED") {
                self.expect_symbol(".")?;
                UpsertAssignment::Excluded(self.quoted("a column name after `excluded.`")?)
            } else if matches!(self.peek(), Some(Token::Quoted(_))) {
                // `"t"."n" = ("t"."n" + $1)`: only adding to the same column is translated.
                if self.column_ref()?.column != column {
                    return self.unsupported("assigning one column from another");
                }
                self.expect_symbol("+")?;
                UpsertAssignment::Increment(self.operand()?)
            } else {
                UpsertAssignment::Set(self.operand()?)
            };
            if wrapped {
                self.expect_symbol(")")?;
            }
            assignments.push((column, assignment));
            if !self.eat_symbol(",") {
                return Ok(assignments);
            }
        }
    }

    fn insert(&mut self) -> Parsed<Statement> {
        self.expect_word("INTO")?;
        let table = self.quoted("a quoted table name")?;
        if self.at_word("DEFAULT") {
            return self.unsupported("INSERT ... DEFAULT VALUES");
        }
        self.expect_symbol("(")?;
        let columns = self.names()?;
        self.expect_symbol(")")?;
        self.expect_word("VALUES")?;
        let mut rows = Vec::new();
        loop {
            self.expect_symbol("(")?;
            let mut row = Vec::new();
            loop {
                row.push(if self.eat_word("DEFAULT") {
                    InsertValue::Default
                } else {
                    InsertValue::Operand(self.operand()?)
                });
                if !self.eat_symbol(",") {
                    break;
                }
            }
            self.expect_symbol(")")?;
            if row.len() != columns.len() {
                return self.expected("one value per column");
            }
            rows.push(row);
            if !self.eat_symbol(",") {
                break;
            }
        }
        let conflict = if self.eat_word("ON") {
            self.expect_word("CONFLICT")?;
            let target = if self.eat_symbol("(") {
                let target = self.names()?;
                self.expect_symbol(")")?;
                target
            } else {
                Vec::new()
            };
            self.expect_word("DO")?;
            if self.eat_word("NOTHING") {
                Some(Conflict::Nothing)
            } else {
                self.expect_word("UPDATE")?;
                self.expect_word("SET")?;
                let assignments = self.upsert_assignments()?;
                if target.is_empty() {
                    return self.expected("a conflict target before DO UPDATE");
                }
                Some(Conflict::Update { target, assignments })
            }
        } else {
            None
        };
        let returning = self.returning()?;
        self.end()?;
        Ok(Statement::Insert(Insert {
            table,
            columns,
            rows,
            conflict,
            returning,
        }))
    }

    fn update(&mut self) -> Parsed<Statement> {
        let table = self.quoted("a quoted table name")?;
        self.expect_word("SET")?;
        let assignments = self
            .upsert_assignments()?
            .into_iter()
            .map(|(column, assignment)| match assignment {
                UpsertAssignment::Set(value) => Ok((column, Assignment::Set(value))),
                UpsertAssignment::Increment(value) => Ok((column, Assignment::Increment(value))),
                UpsertAssignment::Excluded(_) => self.unsupported("excluded outside ON CONFLICT"),
            })
            .collect::<Parsed<Vec<_>>>()?;
        if self.at_word("FROM") {
            return self.unsupported("UPDATE ... FROM");
        }
        let filter = self.filter()?;
        let returning = self.returning()?;
        self.end()?;
        Ok(Statement::Update(Update {
            table,
            assignments,
            filter,
            returning,
        }))
    }

    fn delete(&mut self) -> Parsed<Statement> {
        self.expect_word("FROM")?;
        let table = self.quoted("a quoted table name")?;
        let filter = self.filter()?;
        let returning = self.returning()?;
        self.end()?;
        Ok(Statement::Delete(Delete {
            table,
            filter,
            returning,
        }))
    }
}

/// Read one statement generated by Diesel.
pub fn parse(sql: &str) -> CustomResult<Statement, MongoInterfaceError> {
    let mut parser = Parser {
        tokens: tokenize(sql)?,
        position: 0,
    };
    match parser.advance() {
        Some(Token::Word(word)) => match word.to_ascii_uppercase().as_str() {
            "SELECT" => parser.select(),
            "INSERT" => parser.insert(),
            "UPDATE" => parser.update(),
            "DELETE" => parser.delete(),
            other => Err(report!(MongoInterfaceError::unsupported(format!("a {other} statement")))),
        },
        _ => parser.expected("a statement"),
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::panic)]
    use super::*;

    fn column(table: &str, column: &str) -> ColumnRef {
        ColumnRef {
            table: Some(table.to_string()),
            column: column.to_string(),
        }
    }

    #[test]
    fn select_with_filters_order_and_page() {
        let Statement::Select(select) = parse(
            r#"SELECT "p"."payment_id", "p"."status" FROM "p" WHERE (("p"."merchant_id" = $1) AND ("p"."status" = ANY($2))) ORDER BY "p"."created_at" DESC LIMIT $3 OFFSET $4"#,
        )
        .unwrap() else {
            panic!("not a select");
        };
        assert_eq!(select.from.table, "p");
        assert_eq!(select.items, vec![SelectItem::Column(column("p", "payment_id")), SelectItem::Column(column("p", "status"))]);
        assert_eq!(select.order, vec![(column("p", "created_at"), Direction::Descending)]);
        assert_eq!((select.limit, select.offset), (Some(Operand::Bind(2)), Some(Operand::Bind(3))));
        assert!(matches!(select.filter, Some(Predicate::And(parts)) if parts.len() == 2));
    }

    #[test]
    fn joins_keep_their_tables_and_keys() {
        let Statement::Select(select) = parse(
            r#"SELECT "i"."id", "a"."id", "c"."name" FROM (("i" INNER JOIN "a" ON ("a"."payment_id" = "i"."payment_id")) LEFT OUTER JOIN "c" ON ("c"."customer_id" = "i"."customer_id")) WHERE ("c"."merchant_id" = $1)"#,
        )
        .unwrap() else {
            panic!("not a select");
        };
        assert_eq!(select.from.table, "i");
        assert_eq!(
            select.from.joins,
            vec![
                Join { kind: JoinKind::Inner, table: "a".into(), on: vec![(column("a", "payment_id"), column("i", "payment_id"))] },
                Join { kind: JoinKind::Left, table: "c".into(), on: vec![(column("c", "customer_id"), column("i", "customer_id"))] },
            ]
        );
    }

    #[test]
    fn grouping_distinct_and_length() {
        let Statement::Select(select) =
            parse(r#"SELECT length(attempt_id), COUNT(*) FROM "a" WHERE ("a"."m" = $1) GROUP BY length(attempt_id)"#).unwrap()
        else {
            panic!("not a select");
        };
        assert_eq!(select.items, vec![SelectItem::Length("attempt_id".into()), SelectItem::CountStar]);
        assert_eq!(select.group_by, vec![GroupKey::Length("attempt_id".into())]);
        let Statement::Select(select) = parse(r#"SELECT DISTINCT "a"."connector" FROM "a""#).unwrap() else {
            panic!("not a select");
        };
        assert!(select.distinct);
    }

    #[test]
    fn inserts_and_upserts() {
        let Statement::Insert(insert) =
            parse(r#"INSERT INTO "c" ("a", "b") VALUES ($1, DEFAULT), ($2, $3) ON CONFLICT DO NOTHING"#).unwrap()
        else {
            panic!("not an insert");
        };
        assert_eq!(insert.rows.len(), 2);
        assert_eq!(insert.rows[0][1], InsertValue::Default);
        assert_eq!(insert.conflict, Some(Conflict::Nothing));
        let Statement::Insert(insert) =
            parse(r#"INSERT INTO "c" ("a", "b") VALUES ($1, $2) ON CONFLICT ("a") DO UPDATE SET "b" = excluded."b" RETURNING "c"."a""#).unwrap()
        else {
            panic!("not an insert");
        };
        assert_eq!(
            insert.conflict,
            Some(Conflict::Update { target: vec!["a".into()], assignments: vec![("b".into(), UpsertAssignment::Excluded("b".into()))] })
        );
    }

    #[test]
    fn update_increment_and_like() {
        let Statement::Update(update) = parse(r#"UPDATE "p" SET "n" = ("p"."n" + $1) WHERE ("p"."a" = $2)"#).unwrap() else {
            panic!("not an update");
        };
        assert_eq!(update.assignments, vec![("n".to_string(), Assignment::Increment(Operand::Bind(0)))]);
        let Statement::Delete(delete) = parse(r#"DELETE  FROM "p" WHERE ("p"."id" LIKE $1) RETURNING "p"."id""#).unwrap() else {
            panic!("not a delete");
        };
        assert!(matches!(delete.filter, Some(Predicate::Like { negated: false, .. })));
    }

    #[test]
    fn between_null_safe_equality_and_column_comparison() {
        let filter = |condition: &str| {
            let Statement::Select(select) = parse(&format!(r#"SELECT "e"."id" FROM "e" WHERE ({condition})"#)).unwrap() else {
                panic!("not a select");
            };
            select.filter.unwrap()
        };
        let Predicate::And(bounds) = filter(r#""e"."amount" BETWEEN $1 AND $2"#) else {
            panic!("BETWEEN is not a pair of bounds");
        };
        assert!(matches!(bounds.as_slice(), [Predicate::Compare { op: Comparison::Gte, .. }, Predicate::Compare { op: Comparison::Lte, .. }]));
        assert!(matches!(filter(r#""e"."note" IS NOT DISTINCT FROM $1"#), Predicate::NullSafeEquals { negated: false, .. }));
        assert!(matches!(filter(r#""e"."note" IS DISTINCT FROM $1"#), Predicate::NullSafeEquals { negated: true, .. }));
        assert!(matches!(filter(r#""e"."id" = "e"."first_id""#), Predicate::CompareColumns { op: Comparison::Eq, .. }));
    }

    #[test]
    fn constant_select_and_refusals() {
        assert_eq!(parse("SELECT 1 + 1").unwrap(), Statement::Constant(2));
        for refused in [
            r#"SELECT "a"."x" FROM "a" FOR UPDATE"#,
            r#"SELECT SUM("a"."x") FROM "a""#,
            r#"UPDATE "a" SET "x" = excluded."x""#,
            "SET TIME ZONE 'UTC'",
        ] {
            let error = parse(refused).unwrap_err();
            assert!(matches!(error.current_context(), MongoInterfaceError::UnsupportedSql { .. }), "{refused}");
        }
    }
}
