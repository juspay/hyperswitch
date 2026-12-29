use std::any::Any;

use common_utils::{
    errors::{CustomResult, ValidationError},
    types::keymanager::{Identifier, KeyManagerState},
};
use error_stack::report;
use hyperswitch_masking::Secret;

use crate::versioning::{Layers, WriteContext, WriteKind};

/// Trait for converting domain types to storage models
#[async_trait::async_trait]
pub trait Conversion: Sized + 'static {
    type DstType;
    type NewDstType: Any;
    async fn convert(self) -> CustomResult<Self::DstType, ValidationError>;

    async fn convert_back(
        state: &KeyManagerState,
        item: Self::DstType,
        key: &Secret<Vec<u8>>,
        key_manager_identifier: Identifier,
    ) -> CustomResult<Self, ValidationError>
    where
        Self: Sized;

    async fn build_new(self) -> CustomResult<Self::NewDstType, ValidationError>;

    async fn construct_new(
        self,
        ctx: &WriteContext,
        layers: Layers<'_>,
    ) -> CustomResult<Self::NewDstType, ValidationError>
    where
        Self: Send,
    {
        let mut new = self.build_new().await?;
        ctx.guard::<Self, _>(WriteKind::Create, &mut new, layers)
            .map_err(|error| report!(ValidationError::from(error)))?;
        Ok(new)
    }
}

pub trait UpdateConversion: Conversion {
    type Update;
    type UpdateDstType: Any;

    fn build_update(update: Self::Update) -> Self::UpdateDstType;

    fn convert_update(
        update: Self::Update,
        ctx: &WriteContext,
        layers: Layers<'_>,
    ) -> CustomResult<Self::UpdateDstType, ValidationError> {
        let mut internal = Self::build_update(update);
        ctx.guard::<Self, _>(WriteKind::Update, &mut internal, layers)
            .map_err(|error| report!(ValidationError::from(error)))?;
        Ok(internal)
    }
}

#[async_trait::async_trait]
pub trait ReverseConversion<SrcType: Conversion> {
    async fn convert(
        self,
        state: &KeyManagerState,
        key: &Secret<Vec<u8>>,
        key_manager_identifier: Identifier,
    ) -> CustomResult<SrcType, ValidationError>;
}

#[async_trait::async_trait]
impl<T: Send, U: Conversion<DstType = T>> ReverseConversion<U> for T {
    async fn convert(
        self,
        state: &KeyManagerState,
        key: &Secret<Vec<u8>>,
        key_manager_identifier: Identifier,
    ) -> CustomResult<U, ValidationError> {
        U::convert_back(state, self, key, key_manager_identifier).await
    }
}
