//! Prepares a MongoDB database for a catalog: creates the unique indexes, fills columns that
//! existing rows lack, and records that the database is ready. Run it before the router starts
//! and after every schema change, the way a migration job would.
//!
//! Usage: cargo run -p mongo_interface --bin prepare_database -- <mongodb url> <catalog file> [options]
//!   --schema <name>           prepare the database of this schema; repeat for several tenants.
//!                             Without it the schemas listed in MONGO_INTERFACE_SCHEMAS are
//!                             prepared (comma-separated, for example `public,test,global`),
//!                             and without that the database named in the URL.
//!   --fill <table>.<column>   also give rows that hold no value in this nullable column its
//!                             default. Use once, when the column is added.
//!   --seed-config <key>=<value>  store this row in `configs` unless the key is already there.
//!                             For rows the application needs before it first starts.
//!
//! The database is the one the URL names; MONGO_INTERFACE_DATABASE names it when the URL does not.
#![allow(clippy::print_stdout, clippy::expect_used, clippy::panic, missing_docs)]

use mongo_interface::{
    types::{ColumnName, SchemaName, TableName},
    Catalog,
};

fn main() {
    let mut arguments = std::env::args().skip(1);
    let url = arguments.next().expect("a MongoDB URL that names a database");
    let catalog = Catalog::from_file(&arguments.next().expect("a catalog file")).expect("a valid catalog");
    let mut schemas = Vec::new();
    let mut fill = Vec::new();
    let mut seeds = Vec::new();
    while let Some(option) = arguments.next() {
        let value = arguments.next().expect("a value after the option");
        match option.as_str() {
            "--schema" => schemas.push(Some(SchemaName::new(value).expect("a schema name"))),
            "--fill" => {
                let (table, column) = value.split_once('.').expect("--fill <table>.<column>");
                fill.push((TableName::new(table).expect("a table name"), ColumnName::new(column).expect("a column name")));
            }
            "--seed-config" => {
                let (key, config) = value.split_once('=').expect("--seed-config <key>=<value>");
                seeds.push((key.to_string(), config.to_string()));
            }
            other => panic!("unknown option {other}"),
        }
    }
    if schemas.is_empty() {
        // One database per schema the application is configured with: its tenants and its global one.
        let listed = std::env::var("MONGO_INTERFACE_SCHEMAS").unwrap_or_default();
        schemas.extend(
            listed
                .split(',')
                .map(str::trim)
                .filter(|name| !name.is_empty())
                .map(|name| Some(SchemaName::new(name).expect("a schema name in MONGO_INTERFACE_SCHEMAS"))),
        );
    }
    if schemas.is_empty() {
        schemas.push(None);
    }
    for schema in schemas {
        let database = mongo_interface::database_for(&url, schema.as_ref()).expect("a reachable MongoDB");
        let prepared = mongo_interface::prepare(&database, &catalog, &fill).expect("the database to be prepared");
        println!("`{}`: {} unique indexes for catalog {}", prepared.database, prepared.unique_indexes, catalog.fingerprint());
        println!("  {} other indexes", prepared.other_indexes);
        for skipped in &prepared.skipped_indexes {
            println!("  not built: {skipped}");
        }
        if !prepared.replaced_indexes.is_empty() {
            println!("  rebuilt with a changed rule: {:?}", prepared.replaced_indexes);
        }
        for (table, rows) in &prepared.filled {
            println!("  filled missing columns in {rows} rows of `{table}`");
        }
        for (key, config) in &seeds {
            let written = mongo_interface::seed_config(&database, key, config).expect("the config row to be stored");
            println!("  config `{key}`: {}", if written { "stored" } else { "already there, left as it is" });
        }
    }
}
