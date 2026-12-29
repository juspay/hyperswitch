use std::collections::HashMap;

use common_utils::request::Method;
pub use common_utils::types::proxy::{
    ProxyEncoding, ProxyEncryptScheme, ProxyMessagePart, ProxySerializeFormat, ProxySignEncoding,
    ProxySignScheme, ProxyTransformInstruction, ProxyTransformation,
};
use reqwest::header::HeaderMap;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use utoipa::ToSchema;

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct Headers(pub HashMap<String, String>);

/// A header name set more than once, with different values.
#[derive(Debug)]
pub struct ConflictingHeaders;

impl Headers {
    pub fn as_map(&self) -> &HashMap<String, String> {
        &self.0
    }

    /// The value of a header. Names are case-insensitive, and duplicates with different values
    /// are rejected instead of picking one of them from the HashMap.
    pub fn get(&self, name: &str) -> Result<Option<&str>, ConflictingHeaders> {
        let mut values = self
            .0
            .iter()
            .filter(|(key, _)| key.eq_ignore_ascii_case(name))
            .map(|(_, value)| value.as_str());
        let first = values.next();
        match first {
            Some(first) if values.any(|value| value != first) => Err(ConflictingHeaders),
            _ => Ok(first),
        }
    }

    pub fn from_header_map(headers: Option<&HeaderMap>) -> Self {
        headers
            .map(|h| {
                let map = h
                    .iter()
                    .map(|(k, v)| (k.to_string(), v.to_str().unwrap_or("").to_string()))
                    .collect();
                Self(map)
            })
            .unwrap_or_else(|| Self(HashMap::new()))
    }
}

#[derive(Debug, ToSchema, Clone, Deserialize, Serialize)]
pub struct ProxyRequest {
    /// The request body that needs to be forwarded: JSON, or an XML document or
    /// form-urlencoded body as a string with its Content-Type. Other Content-Types are rejected.
    /// GET and DELETE send no body.
    /// `{{$field}}` placeholders are replaced with vault values. `{{$field | byte_length}}`
    /// writes the value's length in UTF-8 bytes, `{{$field | exp_year_4}}` writes a 2- or
    /// 4-digit year as 4 digits, and `{{$field | map(05:SECURE_ECOM,07:CHANNEL_ENCRYPTED)}}`
    /// writes the table entry for the value, or no value when the table does not have it.
    /// A field stored without a value is sent as `null` when its placeholder is the whole JSON
    /// value, and is left empty inside text.
    pub request_body: Value,
    /// The non-empty HTTP or HTTPS destination URL. Configured proxy bypass hosts are rejected.
    /// IP literals must be publicly routable.
    #[schema(value_type = String, min_length = 1, example = "https://api.example.com/endpoint")]
    pub destination_url: common_utils::outbound_url::SafeOutboundUrl,
    /// The headers that need to be forwarded
    #[schema(value_type = Object, example = r#"{ "key1": "value-1", "key2": "value-2" }"#)]
    pub headers: Headers,
    /// The method that needs to be used for the request
    #[schema(value_type = Method, example = "Post")]
    pub method: Method,
    /// The vault token that is used to fetch sensitive data from the vault
    pub token: String,
    /// The type of token that is used to fetch sensitive data from the vault
    #[schema(value_type = TokenType, example = "payment_method_id")]
    pub token_type: TokenType,
    /// Steps the vault proxy runs on the body after vault data is substituted and before it is
    /// sent, such as encrypting a field and signing the result. Only JSON bodies are supported.
    pub transformation: Option<ProxyTransformation>,
}

#[derive(Debug, ToSchema, Clone, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum TokenType {
    TokenizationId,
    PaymentMethodId,
    VolatilePaymentMethodId,
    PaymentMethodToken,
}

#[derive(Debug, ToSchema, Clone, Serialize)]
pub struct ProxyResponse {
    /// The response received from the destination
    pub response: ProxyResponseBody,
    /// The status code of the response
    pub status_code: u16,
    /// The headers of the response
    #[schema(value_type = Object, example = r#"{ "key1": "value-1", "key2": "value-2" }"#)]
    pub response_headers: Headers,
}

/// The destination's response body: JSON when it parses as JSON, otherwise its text, such
/// as an XML document. Only UTF-8 text is supported. Both variants serialize to the bare
/// value, so a JSON string and text look the same on the wire; this type is serialize-only.
#[derive(Debug, ToSchema, Clone, Serialize)]
#[serde(untagged)]
pub enum ProxyResponseBody {
    /// A JSON body
    Json(Value),
    /// Any other body, as UTF-8 text
    #[schema(title = "Text")]
    Text(String),
}

impl common_utils::events::ApiEventMetric for ProxyRequest {}
impl common_utils::events::ApiEventMetric for ProxyResponse {}

#[cfg(test)]
mod tests {
    use super::ProxyRequest;

    #[test]
    fn proxy_destination_cannot_be_empty() {
        let mut request = serde_json::json!({
            "request_body": {},
            "destination_url": "https://merchant.example.com/hook",
            "headers": {},
            "method": "GET",
            "token": "pm_example",
            "token_type": "payment_method_id"
        });
        assert!(serde_json::from_value::<ProxyRequest>(request.clone()).is_ok());
        request
            .as_object_mut()
            .expect("proxy request")
            .insert("destination_url".to_string(), serde_json::json!(""));
        assert!(serde_json::from_value::<ProxyRequest>(request).is_err());
    }
}
