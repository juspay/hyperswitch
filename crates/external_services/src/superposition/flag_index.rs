//! Flag lookups whose cost does not grow with the size of the configuration.
//!
//! `LocalResolutionProvider` answers one flag by copying and scanning the whole configuration
//! (about 4,000 keys, most of them `dynamic_fields.*`), which was most of the router's CPU per
//! payment. Here the provider still fetches, polls and falls back to its file exactly as before,
//! but its data sources also hand every new configuration to a [`FlagIndex`]. The index keeps,
//! for each flag asked for, the slice of the configuration that can set it, cut once per
//! configuration; a lookup evaluates only that slice with Superposition's own `eval`, so
//! precedence, merging, cohorts and experiments stay the library's.

use std::{
    collections::HashMap,
    sync::{Arc, PoisonError, RwLock},
};

use open_feature::{
    provider::{FeatureProvider, ProviderMetadata, ProviderStatus, ResolutionDetails},
    EvaluationContext, EvaluationError, EvaluationErrorCode, EvaluationResult, HookWrapper,
    StructValue,
};
use serde_json::{Map, Value};
use superposition_core::{
    eval, experiment::ExperimentConfig, get_applicable_variants, MergeStrategy,
};
use superposition_provider::{
    conversions,
    data_source::{ConfigData, ExperimentData, FetchResponse, SuperpositionDataSource},
    local_provider::LocalResolutionProvider,
    types::{Result as SourceResult, WatchStream},
};
use superposition_types::{Config, ConfigFilter, PrefixList};

/// The configuration and experiments the provider holds, with each flag's slice cut on demand.
#[derive(Default)]
pub(super) struct FlagIndex {
    config: RwLock<Option<Arc<Snapshot>>>,
    experiments: RwLock<Option<Arc<ExperimentConfig>>>,
}

/// One configuration as fetched, and the slices cut from it. A new configuration replaces the
/// whole snapshot, so a slice can never outlive the data it was cut from.
struct Snapshot {
    config: Config,
    slices: RwLock<HashMap<String, Arc<Config>>>,
}

impl FlagIndex {
    /// Wrap a data source so that every configuration and experiment set it returns is indexed.
    pub(super) fn source(
        self: &Arc<Self>,
        inner: Box<dyn SuperpositionDataSource>,
    ) -> Box<dyn SuperpositionDataSource> {
        Box::new(IndexedSource {
            inner,
            index: Arc::clone(self),
        })
    }

    fn set_config(&self, config: Config) {
        *self.config.write().unwrap_or_else(PoisonError::into_inner) = Some(Arc::new(Snapshot {
            config,
            slices: RwLock::default(),
        }));
    }

    fn set_experiments(&self, experiments: ExperimentConfig) {
        *self
            .experiments
            .write()
            .unwrap_or_else(PoisonError::into_inner) = Some(Arc::new(experiments));
    }

    /// The defaults, contexts and overrides that can set `flag`: what the provider's own key
    /// filter keeps, cut the first time the flag is asked for in this configuration.
    fn slice(&self, flag: &str) -> Option<Arc<Config>> {
        let snapshot = self
            .config
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()?;
        if let Some(slice) = snapshot
            .slices
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .get(flag)
        {
            return Some(Arc::clone(slice));
        }
        let slice = Arc::new(snapshot.config.clone().filter_by_prefix(
            &PrefixList::from(Some([flag.to_owned()])),
            &PrefixList::new(),
        ));
        let mut slices = snapshot
            .slices
            .write()
            .unwrap_or_else(PoisonError::into_inner);
        Some(Arc::clone(slices.entry(flag.to_owned()).or_insert(slice)))
    }

    /// `flag` and any key it prefixes, resolved for `context` as the provider resolves them;
    /// `None` until a configuration has been fetched.
    fn evaluate(&self, flag: &str, context: &EvaluationContext) -> Option<Map<String, Value>> {
        let slice = self.slice(flag)?;
        // The provider also merges the context it was initialised with; ours is always empty.
        let (mut query_data, targeting_key) =
            conversions::evaluation_context_to_query(context.clone());
        let experiments = self
            .experiments
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .clone();
        if let Some(experiments) = experiments {
            // shortcut: copies every running experiment per lookup, as the provider does; cut
            // per flag too if the workspace ever runs many experiments.
            let variant_ids = get_applicable_variants(
                &slice.dimensions,
                experiments.experiments.clone(),
                &experiments.experiment_groups,
                query_data.clone(),
                &targeting_key.unwrap_or_default(),
                Some(vec![flag.to_owned()]),
                None,
            );
            query_data.insert(
                "variantIds".to_owned(),
                Value::Array(variant_ids.into_iter().map(Value::String).collect()),
            );
        }
        Some(eval(
            slice.default_configs.clone(),
            &slice.contexts,
            &slice.overrides,
            &slice.dimensions,
            query_data,
            MergeStrategy::MERGE,
            None,
            None,
        ))
    }
}

/// A data source that passes everything through and indexes each new configuration and
/// experiment set. The provider caches whatever its sources return as data, so the index holds
/// the same data the provider does. Should a refresh time out after the fetch, the index is a
/// poll ahead of the provider; the provider asks with its older timestamp, so the next poll
/// brings both to the same data.
struct IndexedSource {
    inner: Box<dyn SuperpositionDataSource>,
    index: Arc<FlagIndex>,
}

#[async_trait::async_trait]
impl SuperpositionDataSource for IndexedSource {
    async fn fetch_config(
        &self,
        if_modified_since: Option<chrono::DateTime<chrono::Utc>>,
    ) -> SourceResult<FetchResponse<ConfigData>> {
        let response = self.inner.fetch_config(if_modified_since).await?;
        if let FetchResponse::Data(data) = &response {
            self.index.set_config(data.data.clone());
        }
        Ok(response)
    }

    async fn fetch_filtered_config(
        &self,
        context: Option<Map<String, Value>>,
        prefix_filter: Option<Vec<String>>,
        exclude_prefix_filter: Option<Vec<String>>,
        if_modified_since: Option<chrono::DateTime<chrono::Utc>>,
    ) -> SourceResult<FetchResponse<ConfigData>> {
        self.inner
            .fetch_filtered_config(
                context,
                prefix_filter,
                exclude_prefix_filter,
                if_modified_since,
            )
            .await
    }

    async fn fetch_active_experiments(
        &self,
        if_modified_since: Option<chrono::DateTime<chrono::Utc>>,
    ) -> SourceResult<FetchResponse<ExperimentData>> {
        let response = self
            .inner
            .fetch_active_experiments(if_modified_since)
            .await?;
        if let FetchResponse::Data(data) = &response {
            self.index.set_experiments(data.data.clone());
        }
        Ok(response)
    }

    async fn fetch_candidate_active_experiments(
        &self,
        context: Option<Map<String, Value>>,
        prefix_filter: Option<Vec<String>>,
        exclude_prefix_filter: Option<Vec<String>>,
        if_modified_since: Option<chrono::DateTime<chrono::Utc>>,
    ) -> SourceResult<FetchResponse<ExperimentData>> {
        self.inner
            .fetch_candidate_active_experiments(
                context,
                prefix_filter,
                exclude_prefix_filter,
                if_modified_since,
            )
            .await
    }

    async fn fetch_matching_active_experiments(
        &self,
        context: Option<Map<String, Value>>,
        prefix_filter: Option<Vec<String>>,
        exclude_prefix_filter: Option<Vec<String>>,
        if_modified_since: Option<chrono::DateTime<chrono::Utc>>,
    ) -> SourceResult<FetchResponse<ExperimentData>> {
        self.inner
            .fetch_matching_active_experiments(
                context,
                prefix_filter,
                exclude_prefix_filter,
                if_modified_since,
            )
            .await
    }

    fn supports_experiments(&self) -> bool {
        self.inner.supports_experiments()
    }

    fn watch(&self) -> SourceResult<Option<WatchStream>> {
        self.inner.watch()
    }

    async fn close(&self) -> SourceResult<()> {
        self.inner.close().await
    }
}

/// The provider OpenFeature calls: flags come from the [`FlagIndex`], while initialisation,
/// status, metadata and hooks stay the Superposition provider's. Extraction and errors follow
/// the provider's own `resolve_typed`.
pub(super) struct KeyScopedProvider {
    provider: LocalResolutionProvider,
    index: Arc<FlagIndex>,
}

impl KeyScopedProvider {
    pub(super) fn new(provider: LocalResolutionProvider, index: Arc<FlagIndex>) -> Self {
        Self { provider, index }
    }

    fn resolve<T>(
        &self,
        flag_key: &str,
        evaluation_context: &EvaluationContext,
        type_name: &str,
        extract: impl FnOnce(Value) -> Option<T>,
    ) -> EvaluationResult<ResolutionDetails<T>> {
        let mut values = self
            .index
            .evaluate(flag_key, evaluation_context)
            .ok_or_else(|| {
                router_env::logger::error!(
                    "Error evaluating {type_name} flag {flag_key}: no configuration fetched yet"
                );
                let message =
                    format!("Error evaluating flag '{flag_key}': no configuration fetched yet");
                EvaluationError {
                    code: EvaluationErrorCode::General(message.clone()),
                    message: Some(message),
                }
            })?;
        let value = values.remove(flag_key).ok_or_else(|| EvaluationError {
            code: EvaluationErrorCode::FlagNotFound,
            message: Some(format!("Flag '{flag_key}' not found")),
        })?;
        extract(value)
            .map(ResolutionDetails::new)
            .ok_or_else(|| EvaluationError {
                code: EvaluationErrorCode::TypeMismatch,
                message: Some(format!("Flag '{flag_key}' is not a {type_name}")),
            })
    }
}

#[async_trait::async_trait]
impl FeatureProvider for KeyScopedProvider {
    async fn initialize(&mut self, context: &EvaluationContext) {
        self.provider.initialize(context).await
    }

    fn status(&self) -> ProviderStatus {
        self.provider.status()
    }

    fn metadata(&self) -> &ProviderMetadata {
        self.provider.metadata()
    }

    fn hooks(&self) -> &[HookWrapper] {
        self.provider.hooks()
    }

    async fn resolve_bool_value(
        &self,
        flag_key: &str,
        evaluation_context: &EvaluationContext,
    ) -> EvaluationResult<ResolutionDetails<bool>> {
        self.resolve(flag_key, evaluation_context, "boolean", |v| v.as_bool())
    }

    async fn resolve_int_value(
        &self,
        flag_key: &str,
        evaluation_context: &EvaluationContext,
    ) -> EvaluationResult<ResolutionDetails<i64>> {
        self.resolve(flag_key, evaluation_context, "integer", |v| v.as_i64())
    }

    async fn resolve_float_value(
        &self,
        flag_key: &str,
        evaluation_context: &EvaluationContext,
    ) -> EvaluationResult<ResolutionDetails<f64>> {
        self.resolve(flag_key, evaluation_context, "float", |v| v.as_f64())
    }

    async fn resolve_string_value(
        &self,
        flag_key: &str,
        evaluation_context: &EvaluationContext,
    ) -> EvaluationResult<ResolutionDetails<String>> {
        self.resolve(flag_key, evaluation_context, "string", |v| match v {
            Value::String(s) => Some(s),
            _ => None,
        })
    }

    async fn resolve_struct_value(
        &self,
        flag_key: &str,
        evaluation_context: &EvaluationContext,
    ) -> EvaluationResult<ResolutionDetails<StructValue>> {
        self.resolve(flag_key, evaluation_context, "struct", |v| {
            conversions::value_to_struct(v).ok()
        })
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use open_feature::{provider::FeatureProvider, EvaluationContext, EvaluationContextFieldValue};
    use superposition_provider::{
        data_source::{file::FileDataSource, SuperpositionDataSource},
        local_provider::LocalResolutionProvider,
        traits::AllFeatureProvider,
        types::RefreshStrategy,
    };
    use superposition_types::Config;

    use super::{FlagIndex, KeyScopedProvider};

    fn seed() -> Box<dyn SuperpositionDataSource> {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../config/superposition_seed.toml");
        Box::new(FileDataSource::new(path).expect("seed config"))
    }

    fn context(fields: &[(&str, &str)]) -> EvaluationContext {
        EvaluationContext {
            targeting_key: None,
            custom_fields: fields
                .iter()
                .map(|(k, v)| {
                    (
                        (*k).to_owned(),
                        EvaluationContextFieldValue::String((*v).to_owned()),
                    )
                })
                .collect(),
        }
    }

    /// Every key of the seed config, under contexts its overrides match, resolves through the
    /// index to what the provider's full evaluation gives; a new configuration replaces the old.
    #[tokio::test]
    async fn indexed_lookups_match_full_evaluation() {
        let index = Arc::new(FlagIndex::default());
        let provider =
            LocalResolutionProvider::new(index.source(seed()), None, RefreshStrategy::Manual);
        provider
            .init(EvaluationContext::default())
            .await
            .expect("provider init");
        let scoped = KeyScopedProvider::new(provider.clone(), Arc::clone(&index));

        for fields in [
            &[][..],
            &[("payment_method", "Card")],
            &[("connector", "novalnet"), ("payment_method", "Card")],
            &[
                ("connector", "adyen"),
                ("payment_method", "BankDebit"),
                ("payment_method_type", "Ach"),
            ],
        ] {
            let context = context(fields);
            let full = provider
                .resolve_all_features(context.clone())
                .await
                .expect("full evaluation");
            assert!(full.len() > 1000, "seed config has {} keys", full.len());
            for (key, value) in full {
                let indexed = scoped
                    .resolve(key.as_str(), &context, "value", Some)
                    .expect("indexed evaluation");
                assert_eq!(indexed.value, value, "{key}");
            }
        }

        let context = EvaluationContext::default();
        let flag = "client_session_validation_enabled";
        assert!(
            scoped
                .resolve_bool_value(flag, &context)
                .await
                .expect("bool flag")
                .value
        );
        assert!(scoped.resolve_string_value(flag, &context).await.is_err());
        assert!(scoped
            .resolve_bool_value("no.such.flag", &context)
            .await
            .is_err());

        // A configuration fetched later replaces the slices cut from the earlier one.
        let mut changed: Config = seed()
            .fetch_config(None)
            .await
            .expect("seed config")
            .into_data()
            .expect("config data")
            .data;
        changed
            .default_configs
            .insert(flag.to_owned(), serde_json::Value::Bool(false));
        index.set_config(changed);
        assert!(
            !scoped
                .resolve_bool_value(flag, &context)
                .await
                .expect("bool flag")
                .value
        );
    }
}
