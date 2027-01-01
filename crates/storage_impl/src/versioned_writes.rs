use std::{future::Future, sync::Arc};

use common_utils::errors::ValidationError;
use error_stack::Report;
use hyperswitch_domain_models::merchant_account::MerchantAccount;

use crate::StorageError;

tokio::task_local! {
    static LOADED_MERCHANT: Arc<MerchantAccount>;
}

pub async fn with_loaded_merchant<F: Future>(
    merchant: Arc<MerchantAccount>,
    operation: F,
) -> F::Output {
    LOADED_MERCHANT.scope(merchant, operation).await
}

pub fn loaded_merchant(
    merchant_id: &common_utils::id_type::MerchantId,
) -> Option<Arc<MerchantAccount>> {
    LOADED_MERCHANT
        .try_with(|merchant| (merchant.get_id() == merchant_id).then(|| merchant.clone()))
        .ok()
        .flatten()
}

pub fn map_write_error(error: Report<ValidationError>) -> Report<StorageError> {
    match error.current_context() {
        ValidationError::HookRejected { message } => {
            let message = message.clone();
            error.change_context(StorageError::HookRejected(message))
        }
        ValidationError::MissingWriteLayer { layer } => {
            let layer = layer.clone();
            error.change_context(StorageError::MissingWriteLayer(layer))
        }
        _ => error.change_context(StorageError::EncryptionError),
    }
}
