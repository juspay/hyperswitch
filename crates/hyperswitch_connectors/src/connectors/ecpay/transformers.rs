use hyperswitch_domain_models::router_data::ConnectorAuthType;
use hyperswitch_interfaces::errors;
use hyperswitch_masking::Secret;

/// ECPay credentials, stored in the `MultiAuthKey` slots of the merchant connector
/// account. The slot order matches the connector-service repo's legacy mapping for
/// `ConnectorSpecificConfig::Ecpay`.
pub struct EcpayAuthType {
    /// `MerchantID`, from `api_key`.
    pub merchant_id: Secret<String>,
    /// `HashKey`, from `key1`. Signs requests and verifies notifications; never sent.
    pub hash_key: Secret<String>,
    /// `HashIV`, from `api_secret`. Signs requests and verifies notifications; never sent.
    pub hash_iv: Secret<String>,
    /// `CreditCheckCode`, from `key2`. Used by the card transaction detail query.
    pub credit_check_code: Secret<String>,
}

impl TryFrom<&ConnectorAuthType> for EcpayAuthType {
    type Error = error_stack::Report<errors::ConnectorError>;
    fn try_from(auth_type: &ConnectorAuthType) -> Result<Self, Self::Error> {
        match auth_type {
            ConnectorAuthType::MultiAuthKey {
                api_key,
                key1,
                api_secret,
                key2,
            } => Ok(Self {
                merchant_id: api_key.to_owned(),
                hash_key: key1.to_owned(),
                hash_iv: api_secret.to_owned(),
                credit_check_code: key2.to_owned(),
            }),
            _ => Err(errors::ConnectorError::FailedToObtainAuthType.into()),
        }
    }
}
