//! Validates the Superposition seed file against both of its consumers: the router's file
//! fallback, and the Superposition API which `scripts/seed_superposition.sh` seeds.

use std::collections::{BTreeMap, BTreeSet};

use serde_json::{json, Value};
use superposition_core::{ConfigFormat, FormatError, TomlFormat};
use superposition_types::api::{
    default_config::DefaultConfigCreateRequest, dimension::CreateRequest as DimensionCreateRequest,
};

const SEED_FILE: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../config/superposition_seed.toml"
);

/// Change reason used by the seeding script for entries that do not specify one.
const DEFAULT_CHANGE_REASON: &str = "Seeded from file";

/// Seed file structure. Unlike the runtime parser, this rejects unknown fields.
#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct SeedFile {
    #[serde(rename = "default-configs")]
    default_configs: BTreeMap<String, DefaultConfig>,
    dimensions: BTreeMap<String, Dimension>,
    /// Override contents are validated by the runtime parser.
    #[serde(default, rename = "overrides")]
    _overrides: Vec<toml::Table>,
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct DefaultConfig {
    value: Value,
    schema: Value,
    description: Option<String>,
    change_reason: Option<String>,
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct Dimension {
    position: i32,
    schema: Value,
    #[serde(rename = "type")]
    _dimension_type: Option<String>,
    description: Option<String>,
    change_reason: Option<String>,
}

#[test]
fn superposition_seed_file_is_valid() {
    let errors = match std::fs::read_to_string(SEED_FILE) {
        Ok(contents) => validate(&contents),
        Err(error) => vec![format!("Failed to read file: {error}")],
    };

    assert!(
        errors.is_empty(),
        "config/superposition_seed.toml is invalid:\n{}",
        errors.join("\n")
    );
}

/// Returns all the errors found in the seed file, which is empty for a valid file.
fn validate(contents: &str) -> Vec<String> {
    match TomlFormat::parse_config(contents) {
        // The structure cannot be inspected any further if the file could not be deserialized
        Err(error @ FormatError::SyntaxError { .. }) => vec![error.to_string()],
        result => {
            let seed_errors = match toml::from_str::<SeedFile>(contents) {
                Ok(seed) => validate_api_rules(seed),
                Err(error) => vec![error.to_string()],
            };

            result
                .err()
                .map(|error| error.to_string())
                .into_iter()
                .chain(seed_errors)
                .collect()
        }
    }
}

/// Applies the Superposition API's rules which the runtime parser does not enforce.
fn validate_api_rules(seed: SeedFile) -> Vec<String> {
    let mut errors = validate_positions(&seed.dimensions);

    for (name, dimension) in seed.dimensions {
        let request = json!({
            "dimension": name,
            "position": dimension.position,
            "schema": dimension.schema,
            "description": dimension.description.unwrap_or_else(|| format!("Dimension: {name}")),
            "change_reason": dimension.change_reason.as_deref().unwrap_or(DEFAULT_CHANGE_REASON),
        });
        if let Err(error) = serde_json::from_value::<DimensionCreateRequest>(request) {
            errors.push(format!("dimensions.{name}: {error}"));
        }
    }

    for (key, config) in seed.default_configs {
        if config.schema.as_object().is_some_and(|map| map.is_empty()) {
            errors.push(format!("default-configs.{key}: Schema cannot be empty"));
        }

        let request = json!({
            "key": key,
            "value": config.value,
            "schema": config.schema,
            "description": config.description.unwrap_or_else(|| format!("Config: {key}")),
            "change_reason": config.change_reason.as_deref().unwrap_or(DEFAULT_CHANGE_REASON),
        });
        if let Err(error) = serde_json::from_value::<DefaultConfigCreateRequest>(request) {
            errors.push(format!("default-configs.{key}: {error}"));
        }
    }

    errors
}

/// The API rejects a dimension whose position exceeds the number of dimensions before it.
fn validate_positions(dimensions: &BTreeMap<String, Dimension>) -> Vec<String> {
    // Position 0 always exists, as `variantIds` is created along with the workspace.
    // Duplicate positions are reported by the runtime parser.
    let positions = dimensions
        .values()
        .map(|dimension| dimension.position)
        .chain(std::iter::once(0))
        .collect::<BTreeSet<_>>();

    (0..)
        .zip(positions)
        .find(|(expected, position)| position > expected)
        .map(|(expected, _)| {
            format!(
                "dimensions: Positions must be contiguous from 0, but position {expected} is missing"
            )
        })
        .into_iter()
        .collect()
}
