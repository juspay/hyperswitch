use common_utils::{
    crypto::Encryptable,
    date_time, type_name,
    types::keymanager::{Identifier, KeyManagerState},
};
use error_stack::ResultExt;
use hyperswitch_domain_models::{
    type_encryption::{crypto_operation, CryptoOperation},
    versioning::{Guarded, RowSeal},
};
use hyperswitch_masking::{PeekInterface, Secret};
use time::PrimitiveDateTime;

use crate::errors::{CustomResult, ValidationError};

#[derive(Clone, Debug, serde::Serialize)]
pub struct UserKeyStore {
    pub user_id: String,
    pub key: Encryptable<Secret<Vec<u8>>>,
    pub created_at: PrimitiveDateTime,
}

#[async_trait::async_trait]
impl super::behaviour::Conversion for UserKeyStore {
    type DstType = diesel_models::user_key_store::UserKeyStore;
    type NewDstType = diesel_models::user_key_store::UserKeyStoreNew;

    async fn convert(self) -> CustomResult<Self::DstType, ValidationError> {
        Ok(diesel_models::user_key_store::UserKeyStore {
            key: self.key.into(),
            user_id: self.user_id,
            created_at: self.created_at,
        })
    }

    async fn convert_back(
        state: &KeyManagerState,
        item: Self::DstType,
        key: &Secret<Vec<u8>>,
        _key_manager_identifier: Identifier,
    ) -> CustomResult<Self, ValidationError>
    where
        Self: Sized,
    {
        let identifier = Identifier::User(item.user_id.clone());

        let decryption_operation = if state.use_legacy_key_store_decryption {
            CryptoOperation::Decrypt(item.key)
        } else {
            CryptoOperation::DecryptLocally(item.key)
        };

        Ok(Self {
            key: crypto_operation(
                state,
                type_name!(Self::DstType),
                decryption_operation,
                identifier,
                key.peek(),
            )
            .await
            .and_then(|val| val.try_into_operation())
            .change_context(ValidationError::InvalidValue {
                message: "Failed while decrypting user key store".to_string(),
            })?,
            user_id: item.user_id,
            created_at: item.created_at,
        })
    }

    async fn build_new(
        self,
        seal: RowSeal<'_>,
    ) -> CustomResult<Guarded<Self::NewDstType>, ValidationError> {
        seal.seal::<Self, _>(diesel_models::user_key_store::UserKeyStoreNew {
            user_id: self.user_id,
            key: self.key.into(),
            created_at: date_time::now(),
        })
    }
}
