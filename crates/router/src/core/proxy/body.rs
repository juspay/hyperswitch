//! Format-aware connector body interpolation for the vault proxy.

use common_utils::{
    errors::CustomResult,
    request::{ConnectorContentType, ContentType, Method, Request, RequestBuilder, RequestContent},
};
use error_stack::report;
use hyperswitch_masking::Maskable;
use serde_json::Value;

use super::transform::{TransformError, TransformOutput, ValidatedPlan};
use crate::consts::proxy::BODY_HEADERS;

mod form;
mod json;
mod placeholder;
mod xml;

/// The connector body of a proxy request.
#[derive(Debug)]
pub enum ProxyBody {
    /// A JSON body.
    Json(Value),
    /// A complete, UTF-8 XML/SOAP document.
    Xml(String),
    /// An `application/x-www-form-urlencoded` body, as its encoded string.
    FormUrlEncoded(String),
}

/// Errors omit template and resolved field contents.
#[derive(Debug, thiserror::Error)]
pub enum ProxyBodyError {
    /// A placeholder is syntactically invalid.
    #[error("Malformed vault placeholder")]
    InvalidPlaceholder,
    /// The referenced field does not exist or cannot be used as a scalar.
    #[error("Missing or non-scalar vault field: {0}")]
    InvalidField(String),
    /// The referenced field's value is not valid input for its placeholder modifier.
    #[error("Vault field is not valid input for its placeholder modifier: {0}")]
    InvalidModifierInput(String),
    /// The Content-Type is not JSON, XML or form-urlencoded.
    #[error(
        "Unsupported connector Content-Type; only JSON, XML and form-urlencoded are supported"
    )]
    UnsupportedContentType,
    /// An XML or form-urlencoded Content-Type with a non-UTF-8 charset, or with a body that is
    /// not a string.
    #[error("Connector body does not match its Content-Type")]
    InvalidContentType,
    /// An XML document or its template placement is invalid.
    #[error("Invalid XML template")]
    InvalidXml,
    /// A form-urlencoded template is not UTF-8, or has a placeholder in a field name.
    #[error("Invalid form template")]
    InvalidForm,
    /// Serialization failed.
    #[error("Failed to serialize connector body")]
    Serialization,
    /// The transformation instructions are invalid or could not be applied.
    #[error(transparent)]
    Transform(#[from] TransformError),
}

impl ProxyBody {
    /// The connector body for the declared Content-Type: JSON, also when none is declared,
    /// or a UTF-8 XML document or form-urlencoded body sent as a string. Any other Content-Type
    /// is rejected.
    pub fn new(
        request_body: Value,
        content_type: Option<&ConnectorContentType<'_>>,
    ) -> CustomResult<Self, ProxyBodyError> {
        let kind = content_type.map_or(Some(ContentType::Json), ConnectorContentType::kind);
        match (kind, request_body) {
            (Some(ContentType::Json), body) => Ok(Self::Json(body)),
            (Some(ContentType::Xml), Value::String(xml))
                if content_type.is_some_and(ConnectorContentType::is_utf8) =>
            {
                Ok(Self::Xml(xml))
            }
            (Some(ContentType::FormUrlEncoded), Value::String(form))
                if content_type.is_some_and(ConnectorContentType::is_utf8) =>
            {
                Ok(Self::FormUrlEncoded(form))
            }
            (Some(ContentType::Xml | ContentType::FormUrlEncoded), _) => {
                Err(report!(ProxyBodyError::InvalidContentType))
            }
            _ => Err(report!(ProxyBodyError::UnsupportedContentType)),
        }
    }

    /// Content-Type sent when the caller does not declare one.
    fn default_content_type(&self) -> &'static str {
        match self {
            Self::Json(_) => "application/json",
            Self::Xml(_) => "application/xml",
            Self::FormUrlEncoded(_) => "application/x-www-form-urlencoded",
        }
    }

    /// Check the body's structure and placeholder syntax, without vault data.
    fn validate(&self) -> CustomResult<(), ProxyBodyError> {
        match self {
            Self::Json(body) => json::validate(body),
            Self::Xml(template) => xml::validate(template),
            Self::FormUrlEncoded(template) => form::validate(template),
        }
    }

    /// Replace placeholders with vault values and produce the connector bytes.
    fn render(&self, vault: &Value) -> CustomResult<Vec<u8>, ProxyBodyError> {
        match self {
            Self::Json(body) => json::render(body, vault),
            Self::Xml(template) => xml::render(template, vault),
            Self::FormUrlEncoded(template) => form::render(template, vault),
        }
    }

    /// Start turning this body into a connector request. See [`ProxyBodyBuilder`].
    pub fn builder(&self) -> ProxyBodyBuilder<'_, Init> {
        ProxyBodyBuilder {
            body: self,
            state: Init,
        }
    }
}

/// Type-state builder that turns a [`ProxyBody`] into a connector request:
/// [`Init`] → [`Validated`] → [`Prepared`], or [`Init`] → [`Validated`] → [`Transformed`] →
/// [`Prepared`] for a request with transformation instructions. Validation checks the whole body
/// without vault data, so an invalid request never reaches the vault.
#[derive(Debug)]
pub struct ProxyBodyBuilder<'a, S> {
    body: &'a ProxyBody,
    state: S,
}

/// Builder state before validation.
#[derive(Debug)]
pub struct Init;

/// Builder state after the body passed validation.
#[derive(Debug)]
pub struct Validated<'a> {
    content_type: Option<&'a ConnectorContentType<'a>>,
}

/// Builder state after the substituted body was transformed.
#[derive(Debug)]
pub struct Transformed<'a> {
    content_type: &'a str,
    output: TransformOutput,
}

/// Builder state holding the prepared request, ready to be sent to the connector.
#[derive(Debug)]
pub struct Prepared(Request);

impl<'a> ProxyBodyBuilder<'a, Init> {
    /// Check the body without vault data: its structure and placeholder syntax.
    pub fn validate(
        self,
        content_type: Option<&'a ConnectorContentType<'a>>,
    ) -> CustomResult<ProxyBodyBuilder<'a, Validated<'a>>, ProxyBodyError> {
        self.body.validate()?;
        Ok(ProxyBodyBuilder {
            body: self.body,
            state: Validated { content_type },
        })
    }
}

impl<'a> ProxyBodyBuilder<'a, Validated<'a>> {
    /// The declared Content-Type, or the body's default.
    fn content_type(&self) -> &'a str {
        self.state.content_type.map_or(
            self.body.default_content_type(),
            ConnectorContentType::header,
        )
    }

    /// Resolve placeholders from vault data and build the connector request.
    pub fn build(
        self,
        vault: &Value,
        url: &str,
        method: Method,
        headers: Vec<(String, Maskable<String>)>,
    ) -> CustomResult<ProxyBodyBuilder<'a, Prepared>, ProxyBodyError> {
        let bytes = self.body.render(vault)?;
        Ok(ProxyBodyBuilder {
            body: self.body,
            state: Prepared::new(bytes, self.content_type(), url, method, headers, Vec::new()),
        })
    }

    /// Resolve placeholders from vault data, then run the plan on the resolved JSON body.
    pub fn transform(
        self,
        vault: &Value,
        plan: &ValidatedPlan,
    ) -> CustomResult<ProxyBodyBuilder<'a, Transformed<'a>>, ProxyBodyError> {
        let resolved = match self.body {
            ProxyBody::Json(body) => json::resolve(body, vault),
            ProxyBody::Xml(_) | ProxyBody::FormUrlEncoded(_) => Err(report!(ProxyBodyError::from(
                TransformError::UnsupportedBody
            ))),
        }?;
        let output = plan.execute(resolved).map_err(ProxyBodyError::from)?;
        Ok(ProxyBodyBuilder {
            body: self.body,
            state: Transformed {
                content_type: self.content_type(),
                output,
            },
        })
    }
}

impl<'a> ProxyBodyBuilder<'a, Transformed<'a>> {
    /// Build the connector request from the transformed body and the headers it added.
    pub fn build(
        self,
        url: &str,
        method: Method,
        headers: Vec<(String, Maskable<String>)>,
    ) -> ProxyBodyBuilder<'a, Prepared> {
        let Transformed {
            content_type,
            output,
        } = self.state;
        ProxyBodyBuilder {
            body: self.body,
            state: Prepared::new(
                output.body,
                content_type,
                url,
                method,
                headers,
                output.headers,
            ),
        }
    }
}

impl Prepared {
    /// The connector request for the final body. The caller's Content-Type, Content-Length and
    /// Transfer-Encoding headers are dropped, as the proxy changes the body; `content_type` is
    /// set again, followed by the headers a transformation added.
    fn new(
        body: Vec<u8>,
        content_type: &str,
        url: &str,
        method: Method,
        headers: Vec<(String, Maskable<String>)>,
        added: Vec<(String, Maskable<String>)>,
    ) -> Self {
        let headers = headers
            .into_iter()
            .filter(|(name, _)| {
                !BODY_HEADERS
                    .iter()
                    .any(|blocked| name.eq_ignore_ascii_case(blocked))
            })
            .chain([("Content-Type".to_owned(), content_type.to_owned().into())])
            .chain(added)
            .collect();
        Self(
            RequestBuilder::new()
                .method(method)
                .url(url)
                .attach_default_headers()
                .headers(headers)
                .set_body(RequestContent::RawBytes(body))
                .build(),
        )
    }
}

impl ProxyBodyBuilder<'_, Prepared> {
    /// The prepared request, to be sent to the connector.
    pub fn into_inner(self) -> Request {
        self.state.0
    }
}
