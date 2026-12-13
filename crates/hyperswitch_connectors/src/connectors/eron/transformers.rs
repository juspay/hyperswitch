use hyperswitch_domain_models::router_data::ConnectorAuthType;
use hyperswitch_interfaces::errors::ConnectorError;
use hyperswitch_masking::Secret;

pub struct EronAuthType {
    pub login: Secret<String>,
    pub pass: Secret<String>,
    pub secret: Secret<String>,
}

impl TryFrom<&ConnectorAuthType> for EronAuthType {
    type Error = error_stack::Report<ConnectorError>;

    fn try_from(auth: &ConnectorAuthType) -> Result<Self, Self::Error> {
        match auth {
            ConnectorAuthType::SignatureKey {
                api_key,
                key1,
                api_secret,
            } => Ok(Self {
                login: api_key.clone(),
                pass: key1.clone(),
                secret: api_secret.clone(),
            }),
            _ => Err(ConnectorError::FailedToObtainAuthType.into()),
        }
    }
}
