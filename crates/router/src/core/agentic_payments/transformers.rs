use api_models::{
    agentic_payments::{AgenticCredentialResponse, MerchantData},
    payments::OrderDetailsWithAmount,
};
use common_enums::enums;
use common_utils::types::{AmountConvertor, MinorUnit, StringMajorUnit, StringMajorUnitForCore};
use error_stack::ResultExt;
use time::{OffsetDateTime, PrimitiveDateTime};

use super::types::{CredentialResponse, Item, Merchant, PurchaseType};
use crate::core::errors::{self, CustomResult};

pub(super) fn major_amount(
    amount: MinorUnit,
    currency: enums::Currency,
) -> CustomResult<StringMajorUnit, errors::AgenticTokenizationError> {
    StringMajorUnitForCore
        .convert(amount, currency)
        .change_context(errors::AgenticTokenizationError::RequestEncodingFailed)
}

pub(super) fn order_items(
    order_details: Option<Vec<OrderDetailsWithAmount>>,
    currency: enums::Currency,
) -> CustomResult<Option<Vec<Item>>, errors::AgenticTokenizationError> {
    order_details
        .map(|order_details| {
            order_details
                .into_iter()
                .map(|order_detail| {
                    Ok(Item {
                        item_id: order_detail.product_id,
                        name: order_detail.product_name,
                        quantity: order_detail.quantity,
                        unit_price: major_amount(order_detail.amount, currency)?,
                    })
                })
                .collect::<CustomResult<Vec<_>, errors::AgenticTokenizationError>>()
        })
        .transpose()
}

impl From<MerchantData> for Merchant {
    fn from(merchant_data: MerchantData) -> Self {
        Self {
            name: merchant_data.name,
            url: merchant_data.url,
            country: merchant_data.country,
            category_code: merchant_data.category_code,
        }
    }
}

impl From<enums::AgenticPurchaseType> for PurchaseType {
    fn from(purchase_type: enums::AgenticPurchaseType) -> Self {
        match purchase_type {
            enums::AgenticPurchaseType::Hitl => Self::Hitl,
        }
    }
}

impl From<CredentialResponse> for AgenticCredentialResponse {
    fn from(response: CredentialResponse) -> Self {
        Self {
            token_number: response.token_number,
            token_exp_month: response.token_exp_month,
            token_exp_year: response.token_exp_year,
            cryptogram: response.cryptogram,
            cryptogram_type: response.cryptogram_type,
            cryptogram_expires_at: response
                .cryptogram_expires_at
                .and_then(|expires_at| OffsetDateTime::from_unix_timestamp(expires_at).ok())
                .map(|expires_at| PrimitiveDateTime::new(expires_at.date(), expires_at.time())),
            transaction_reference_id: response.transaction_reference_id,
        }
    }
}
