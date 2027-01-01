//! Runs the Diesel queries Hyperswitch already has against MongoDB instead of PostgreSQL.
//!
//! The application keeps building queries with Diesel for the PostgreSQL backend. The only thing
//! that changes is the connection those queries run on: [`MongoConnection`] reads the SQL text and
//! bind parameters Diesel produced and runs the equivalent MongoDB command, in process.
//!
//! A statement passes through three stages, and each stage hands the next a type that already
//! carries what was checked:
//!
//! 1. [`sql`] reads Diesel's SQL text into a [`sql::Statement`]. This settles the statement's
//!    shape.
//! 2. [`plan`] resolves that statement against the [`catalog`] and the bind values into a
//!    [`plan::Plan`]. This settles every name, value, default and NOT NULL rule.
//! 3. [`executor`] runs the plan. From here on only MongoDB can fail.
//!
//! So a statement is fully understood before the first command is sent, and nothing is checked
//! twice. The supporting pieces:
//!
//! - [`types`] holds the small checked types the stages pass along.
//! - [`codec`] converts values between PostgreSQL's binary format and BSON.
//! - [`catalog`] holds column defaults, NOT NULL flags and unique keys, checked once at startup.
//! - [`connection`] is the Diesel connection that ties the stages together.
//! - [`prepare`] creates the unique indexes and fills new columns, as a migration would.

pub mod catalog;
pub mod codec;
pub mod connection;
pub mod errors;
pub mod executor;
pub mod plan;
pub mod prepare;
pub mod sql;
pub mod types;

pub use self::{
    catalog::Catalog,
    connection::{database_for, prepare_schema, set_catalog, set_url, MongoConnection},
    prepare::{prepare, seed_config, Prepared},
};
