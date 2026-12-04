//! Apple Pay: a decrypted token goes out as a network token; otherwise ACI decrypts the
//! encrypted payload itself.

use cards::NetworkToken;
use common_types::payments::{ApplePayPaymentData, ApplePayPredecryptData};
use error_stack::report;
use hyperswitch_domain_models::{
    payment_method_data::ApplePayWalletData, router_data::PaymentMethodToken,
};
use hyperswitch_interfaces::errors;
use hyperswitch_masking::{PeekInterface, Secret};
use serde::Deserialize;

use super::{AciPayment, PaymentMethodAdapter};
use crate::{
    connectors::aci::transformers::{
        request::{
            AciApplePayEncryptedData, AciNetworkTokenData, AciTokenAccountType, PaymentBrand,
            PaymentDetails,
        },
        Error,
    },
    utils,
};

pub(in crate::connectors::aci::transformers::payment) struct ApplePay<'a>(
    pub(in crate::connectors::aci::transformers::payment) &'a ApplePayWalletData,
);

impl PaymentMethodAdapter for ApplePay<'_> {
    const CARD_ON_FILE: bool = true;

    fn instrument(self, payment: &AciPayment<'_>) -> Result<PaymentDetails, Error> {
        let wallet = self.0;
        match decrypted(
            wallet,
            payment.item().router_data.payment_method_token.as_ref(),
        ) {
            Some(decrypted) => {
                let payment_brand = PaymentBrand::for_wallet_network(
                    &wallet.payment_method.network,
                )
                .ok_or(errors::ConnectorError::MissingRequiredField {
                    field_name: "apple_pay.payment_method.network".into(),
                })?;
                Ok(PaymentDetails::AciNetworkToken(Box::new(
                    AciNetworkTokenData {
                        token_type: AciTokenAccountType::Network,
                        token_number: NetworkToken::from(
                            decrypted.application_primary_account_number.clone(),
                        ),
                        token_expiry_month: decrypted.application_expiration_month.clone(),
                        token_expiry_year: decrypted.get_four_digit_expiry_year(),
                        token_cryptogram: Some(
                            decrypted.payment_data.online_payment_cryptogram.clone(),
                        ),
                        eci: decrypted.payment_data.eci_indicator.clone(),
                        payment_brand,
                    },
                )))
            }
            None => {
                Ok(PaymentDetails::AciApplePayEncrypted(Box::new(
                    AciApplePayEncryptedData {
                        payment_token: web_token(wallet)?,
                        // Only web tokens are verified against ACI. A native in-app token
                        // reaches this branch too and is sent the same way; what ACI expects
                        // for `source=app` is not verified and is out of scope here.
                        source: "web".to_string(),
                        payment_brand: PaymentBrand::ApplePay,
                    },
                )))
            }
        }
    }
}

/// The encrypted Apple Pay payment token as Apple defines it. Used only to check that a token
/// has this shape before it is sent to ACI; the values are never read.
#[derive(Deserialize)]
struct ApplePayEncryptedToken {
    #[serde(rename = "version")]
    _version: String,
    #[serde(rename = "data")]
    _data: Secret<String>,
    #[serde(rename = "signature")]
    _signature: Secret<String>,
    #[serde(rename = "header")]
    _header: ApplePayEncryptedTokenHeader,
}

#[derive(Deserialize)]
struct ApplePayEncryptedTokenHeader {
    #[serde(rename = "publicKeyHash")]
    _public_key_hash: Secret<String>,
    #[serde(rename = "transactionId")]
    _transaction_id: String,
}

/// Shapes the encrypted Apple Pay token for ACI's `applePay.source=web`.
///
/// The Hyperswitch SDK sends `paymentData` as base64 of its JSON. ACI expects the JSON itself
/// (`{"version":..,"data":..,"signature":..,"header":..}`) and rejects the base64 form with
/// `200.100.603` (`PaymentToken tag (decryption error)`).
///
/// A token that already is Apple Pay token JSON is sent as is. Anything else is decoded with the
/// shared Apple Pay helper and must then be Apple Pay token JSON; otherwise the payment fails
/// here with `InvalidWalletToken` instead of being forwarded for ACI to reject.
fn web_token(wallet: &ApplePayWalletData) -> Result<Secret<String>, Error> {
    let is_apple_pay_token_json =
        |token: &str| serde_json::from_str::<ApplePayEncryptedToken>(token).is_ok();

    let encrypted_token = wallet
        .payment_data
        .get_encrypted_apple_pay_payment_data_optional()
        .ok_or(errors::ConnectorError::MissingRequiredField {
            field_name: "apple_pay.payment_data (encrypted)".into(),
        })?;

    if is_apple_pay_token_json(encrypted_token) {
        return Ok(Secret::new(encrypted_token.clone()));
    }

    let decoded_token = utils::ApplePay::get_applepay_decoded_payment_data(wallet)?;

    if is_apple_pay_token_json(decoded_token.peek()) {
        Ok(decoded_token)
    } else {
        Err(report!(errors::ConnectorError::InvalidWalletToken {
            wallet_name: "Apple Pay".to_string(),
        }))
    }
}

/// The decrypted payload: hyperswitch's own decryption first, then a payload the merchant
/// decrypted.
fn decrypted(
    wallet: &ApplePayWalletData,
    payment_method_token: Option<&PaymentMethodToken>,
) -> Option<ApplePayPredecryptData> {
    match (payment_method_token, &wallet.payment_data) {
        (Some(PaymentMethodToken::ApplePayDecrypt(decrypted)), _) => Some(*decrypted.clone()),
        (_, ApplePayPaymentData::Decrypted(decrypted)) => Some(decrypted.clone()),
        (_, ApplePayPaymentData::Encrypted(_)) => None,
    }
}

#[cfg(test)]
mod tests {
    use base64::Engine;
    use hyperswitch_masking::ExposeInterface;

    use super::*;

    const APPLE_PAY_TOKEN_JSON: &str = r#"{"version":"EC_v1","data":"ZGF0YQ==","signature":"c2ln","header":{"ephemeralPublicKey":"a2V5","publicKeyHash":"aGFzaA==","transactionId":"040faecf"}}"#;

    fn encrypted_wallet(token: String) -> ApplePayWalletData {
        ApplePayWalletData {
            payment_data: ApplePayPaymentData::Encrypted(token),
            payment_method: hyperswitch_domain_models::payment_method_data::ApplepayPaymentMethod {
                display_name: "Visa 1111".to_string(),
                network: "Visa".to_string(),
                pm_type: "credit".to_string(),
            },
            transaction_identifier: "transaction".to_string(),
        }
    }

    /// The SDK sends the Apple Pay token as base64 of its JSON; ACI needs the JSON itself for
    /// `applePay.source=web` and answers `200.100.603` to the base64 form.
    #[test]
    fn web_token_is_decoded_to_json_for_aci() {
        let token_for_aci =
            |token: String| web_token(&encrypted_wallet(token)).map(|token| token.expose());
        let is_invalid_wallet_token = |token: String| {
            token_for_aci(token).is_err_and(|error| {
                matches!(
                    error.current_context(),
                    errors::ConnectorError::InvalidWalletToken { .. }
                )
            })
        };

        // Base64 of the JSON (what the SDK sends): decoded.
        let encoded = common_utils::consts::BASE64_ENGINE.encode(APPLE_PAY_TOKEN_JSON);
        assert_eq!(
            token_for_aci(encoded).ok().as_deref(),
            Some(APPLE_PAY_TOKEN_JSON)
        );

        // Already JSON: unchanged.
        assert_eq!(
            token_for_aci(APPLE_PAY_TOKEN_JSON.to_string())
                .ok()
                .as_deref(),
            Some(APPLE_PAY_TOKEN_JSON)
        );

        // Not base64 at all: rejected here, not sent to ACI.
        assert!(is_invalid_wallet_token("not base64!".to_string()));

        // Valid base64 that is not JSON once decoded: rejected.
        assert!(is_invalid_wallet_token(
            common_utils::consts::BASE64_ENGINE.encode("plain text")
        ));

        // A JSON object that is not an Apple Pay token, plain or base64: rejected.
        assert!(is_invalid_wallet_token("{}".to_string()));
        assert!(is_invalid_wallet_token(
            common_utils::consts::BASE64_ENGINE.encode(r#"{"version":"EC_v1","data":"ZGF0YQ=="}"#)
        ));
    }
}
