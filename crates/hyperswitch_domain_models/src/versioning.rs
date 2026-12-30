use std::{
    any::{Any, TypeId},
    sync::Arc,
};

use common_utils::errors::{CustomResult, ValidationError};
use error_stack::report;

use crate::{business_profile::Profile, merchant_account::MerchantAccount};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum WriteKind {
    Create,
    Update,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Caller {
    Client,
    Server,
}

#[derive(Clone, Copy, Debug)]
pub struct ChangeContext {
    pub caller: Caller,
    pub kind: WriteKind,
}

#[derive(Clone, Copy, Default)]
pub struct Layers<'a> {
    pub merchant: Option<&'a MerchantAccount>,
    pub profile: Option<&'a Profile>,
}

impl<'a> Layers<'a> {
    pub fn none() -> Self {
        Self::default()
    }

    pub fn for_merchant(merchant: &'a MerchantAccount) -> Self {
        Self {
            merchant: Some(merchant),
            profile: None,
        }
    }

    pub fn for_profile(merchant: Option<&'a MerchantAccount>, profile: &'a Profile) -> Self {
        Self {
            merchant,
            profile: Some(profile),
        }
    }
}

pub struct HookEnv<'a> {
    pub change: &'a ChangeContext,
    pub layers: Layers<'a>,
}

#[derive(Clone, Debug)]
pub enum HookError {
    InvalidRequest { message: String },
    MissingLayer { layer: &'static str },
}

impl HookError {
    pub fn invalid_request(message: impl Into<String>) -> Self {
        Self::InvalidRequest {
            message: message.into(),
        }
    }

    pub fn missing_layer(layer: &'static str) -> Self {
        Self::MissingLayer { layer }
    }
}

impl From<HookError> for ValidationError {
    fn from(error: HookError) -> Self {
        match error {
            HookError::InvalidRequest { message } => Self::HookRejected { message },
            HookError::MissingLayer { layer } => Self::MissingWriteLayer {
                layer: layer.to_string(),
            },
        }
    }
}

pub struct StorageEntry {
    pub domain_type: fn() -> TypeId,
    pub payload_type: fn() -> TypeId,
    pub run: fn(&mut dyn Any, &HookEnv<'_>) -> Result<(), HookError>,
}

#[derive(Clone)]
pub struct ResolvedStoragePlan {
    entries: Vec<&'static StorageEntry>,
    caller: Caller,
}

impl ResolvedStoragePlan {
    pub fn new(entries: Vec<&'static StorageEntry>, caller: Caller) -> Self {
        Self { entries, caller }
    }

    fn apply<D: 'static, R: Any>(
        &self,
        kind: WriteKind,
        payload: &mut R,
        layers: Layers<'_>,
    ) -> Result<(), HookError> {
        let change = ChangeContext {
            caller: self.caller,
            kind,
        };
        let env = HookEnv {
            change: &change,
            layers,
        };
        self.entries_for(TypeId::of::<D>())
            .filter(|entry| (entry.payload_type)() == TypeId::of::<R>())
            .try_for_each(|entry| (entry.run)(payload, &env))
    }

    fn entries_for<'a>(
        &'a self,
        domain_type: TypeId,
    ) -> impl Iterator<Item = &'static StorageEntry> + 'a {
        self.entries
            .iter()
            .copied()
            .filter(move |entry| (entry.domain_type)() == domain_type)
    }
}

#[derive(Clone, Default)]
pub struct WriteContext {
    plan: Option<Arc<ResolvedStoragePlan>>,
}

impl std::fmt::Debug for WriteContext {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("WriteContext")
            .field("versioned", &self.plan.is_some())
            .finish()
    }
}

impl WriteContext {
    pub fn from_plan(plan: ResolvedStoragePlan) -> Self {
        Self {
            plan: Some(Arc::new(plan)),
        }
    }

    pub fn guard<D: 'static, R: Any>(
        &self,
        kind: WriteKind,
        payload: &mut R,
        layers: Layers<'_>,
    ) -> Result<(), HookError> {
        self.plan
            .as_ref()
            .map_or(Ok(()), |plan| plan.apply::<D, R>(kind, payload, layers))
    }
}

#[derive(Debug)]
pub struct Guarded<T>(T);

impl<T> Guarded<T> {
    pub fn into_inner(self) -> T {
        self.0
    }
}

pub struct RowSeal<'a> {
    context: &'a WriteContext,
    layers: Layers<'a>,
    kind: WriteKind,
}

impl RowSeal<'_> {
    pub fn seal<D: 'static, R: Any>(self, mut row: R) -> CustomResult<Guarded<R>, ValidationError> {
        self.context
            .guard::<D, R>(self.kind, &mut row, self.layers)
            .map_err(|error| report!(ValidationError::from(error)))?;
        Ok(Guarded(row))
    }
}

impl WriteContext {
    pub fn create_seal<'a>(&'a self, layers: Layers<'a>) -> RowSeal<'a> {
        RowSeal {
            context: self,
            layers,
            kind: WriteKind::Create,
        }
    }

    pub fn update_seal<'a>(&'a self, layers: Layers<'a>) -> RowSeal<'a> {
        RowSeal {
            context: self,
            layers,
            kind: WriteKind::Update,
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub enum VersionDimension {
    Request {
        date: Option<time::Date>,
        caller: Caller,
    },
}

pub trait HookResolver: Send + Sync {
    fn resolve(&self, dimension: VersionDimension) -> ResolvedStoragePlan;
}
