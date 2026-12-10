use std::collections::HashMap;

use common_utils::pii::SecretSerdeValue;
use error_stack::ResultExt;
use hyperswitch_domain_models::router_data::ConnectorAuthType;
use hyperswitch_interfaces::errors;
use hyperswitch_masking::Secret;
use serde::{Deserialize, Serialize};

use crate::utils;

/// Maximum length of the Fiserv Reference Number / Order Number (UMF 3.1.7)
pub const RAPIDCONNECT_REFERENCE_NUMBER_LENGTH: usize = 12;

/// Generates a Fiserv Reference Number (RefNum / OrderNum): numeric only, exactly
/// [`RAPIDCONNECT_REFERENCE_NUMBER_LENGTH`] digits, first digit non-zero.
///
/// Fiserv requires the value to be unique within a day per Merchant ID + Terminal ID. The value
/// is drawn uniformly from 9 * 10^11 values, so a collision needs two transactions of the same
/// MID + TID on the same day drawing the same number. The caller must not fail, so this never does.
pub fn generate_reference_number() -> String {
    const DIGITS: [char; 10] = ['0', '1', '2', '3', '4', '5', '6', '7', '8', '9'];
    const NON_ZERO_DIGITS: [char; 9] = ['1', '2', '3', '4', '5', '6', '7', '8', '9'];
    let first = nanoid::nanoid!(1, &NON_ZERO_DIGITS);
    let rest = nanoid::nanoid!(RAPIDCONNECT_REFERENCE_NUMBER_LENGTH - 1, &DIGITS);
    format!("{first}{rest}")
}

/// Rapid Connect credentials shared across all payment channels of a merchant connector account.
pub struct RapidconnectAuthType {
    pub group_id: Secret<String>,
    pub terminal_id: Secret<String>,
    pub tpp_id: Secret<String>,
}

impl TryFrom<&ConnectorAuthType> for RapidconnectAuthType {
    type Error = error_stack::Report<errors::ConnectorError>;
    fn try_from(auth_type: &ConnectorAuthType) -> Result<Self, Self::Error> {
        match auth_type {
            ConnectorAuthType::SignatureKey {
                api_key,
                key1,
                api_secret,
            } => Ok(Self {
                group_id: api_key.to_owned(),
                terminal_id: key1.to_owned(),
                tpp_id: api_secret.to_owned(),
            }),
            _ => Err(errors::ConnectorError::FailedToObtainAuthType.into()),
        }
    }
}

/// Merchant ID and Datawire ID registered for a payment channel. Fiserv issues a separate MID and DID per
/// channel, for example MOTO uses a different MID and DID than ecommerce.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RapidconnectChannelCredentials {
    pub merchant_id: Secret<String>,
    pub datawire_id: Secret<String>,
    /// Merchant website URL sent to Fiserv. Required for the ecommerce channel.
    pub merchant_website_url: Option<String>,
}

/// Rapid Connect merchant connector account metadata, holding the MID and DID keyed by payment channel
#[derive(Debug, Default, Serialize, Deserialize)]
pub struct RapidconnectConnectorMetadataObject {
    pub merchant_details: HashMap<common_enums::PaymentChannel, RapidconnectChannelCredentials>,
    /// Optional overrides of the merchant details Fiserv holds for the MID. Formats are not
    /// validated here: Prism rejects invalid values with a field-specific error.
    pub customer_service_phone_number: Option<Secret<String>>,
    pub merchant_category_code: Option<String>,
    pub merchant_name: Option<String>,
    pub merchant_street_address: Option<Secret<String>>,
    pub merchant_city: Option<String>,
    pub merchant_state: Option<String>,
    pub merchant_postal_code: Option<String>,
}

impl TryFrom<&Option<SecretSerdeValue>> for RapidconnectConnectorMetadataObject {
    type Error = error_stack::Report<errors::ConnectorError>;
    fn try_from(meta_data: &Option<SecretSerdeValue>) -> Result<Self, Self::Error> {
        let metadata: Self = utils::to_connector_meta_from_secret::<Self>(meta_data.clone())
            .change_context(errors::ConnectorError::InvalidConnectorConfig {
                config: "merchant_connector_account.metadata",
            })?;
        if metadata.merchant_details.is_empty() {
            return Err(errors::ConnectorError::InvalidConnectorConfig {
                config: "merchant_details",
            }
            .into());
        }
        Ok(metadata)
    }
}
