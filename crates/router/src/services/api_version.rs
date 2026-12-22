use std::any::{Any, TypeId};

use actix_web::http::header::{HeaderMap, HeaderValue};
use error_stack::{report, Report};
use router_env::Flow;
use serde::{de, Deserialize, Deserializer};
use time::{macros::format_description, Date};

use crate::{
    core::errors::{self, RouterResult},
    headers,
    services::{authentication::AuthenticationType, ApplicationResponse},
};

pub mod changes;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct ApiVersion(Date);

impl ApiVersion {
    fn parse_date(raw: &str) -> Result<Date, time::error::Parse> {
        Date::parse(raw.trim(), format_description!("[year]-[month]-[day]"))
    }

    fn malformed_header_error() -> Report<errors::ApiErrorResponse> {
        report!(errors::ApiErrorResponse::InvalidRequestData {
            message: format!(
                "`{}` header must be a date in the YYYY-MM-DD format",
                headers::X_API_VERSION_DATE
            ),
        })
        .attach_printable("Failed to parse the api version header")
    }

    pub const fn new(date: Date) -> Self {
        Self(date)
    }

    pub fn is_on_or_after(self, cutoff: Self) -> bool {
        self >= cutoff
    }
}

impl<'de> Deserialize<'de> for ApiVersion {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        let raw = String::deserialize(deserializer)?;
        Self::parse_date(&raw).map(Self).map_err(de::Error::custom)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CallerKind {
    Client,
    Server,
}

impl CallerKind {
    pub fn from_auth(auth_type: &AuthenticationType) -> Self {
        match auth_type {
            AuthenticationType::OrganizationJwt { .. }
            | AuthenticationType::MerchantJwt { .. }
            | AuthenticationType::MerchantJwtWithProfileId { .. }
            | AuthenticationType::UserJwt { .. }
            | AuthenticationType::SinglePurposeJwt { .. }
            | AuthenticationType::SinglePurposeOrLoginJwt { .. }
            | AuthenticationType::EmbeddedJwt { .. } => Self::Client,
            AuthenticationType::ApiKey { .. }
            | AuthenticationType::AdminApiKey
            | AuthenticationType::AdminApiAuthWithMerchantId { .. }
            | AuthenticationType::BasicAuth { .. }
            | AuthenticationType::MerchantId { .. }
            | AuthenticationType::PublishableKey { .. }
            | AuthenticationType::SdkAuthorization { .. }
            | AuthenticationType::WebhookAuth { .. }
            | AuthenticationType::InternalMerchantIdProfileId { .. }
            | AuthenticationType::InternalApiKey
            | AuthenticationType::NoAuth => Self::Server,
        }
    }
}

#[derive(Clone, Copy, Debug)]
enum RequestedVersion {
    NotProvided,
    Valid(ApiVersion),
    Malformed,
}

impl RequestedVersion {
    fn from_header(header_value: Option<&HeaderValue>) -> Self {
        match header_value {
            None => Self::NotProvided,
            Some(value) => value
                .to_str()
                .ok()
                .and_then(|raw| ApiVersion::parse_date(raw).ok())
                .map_or(Self::Malformed, |date| Self::Valid(ApiVersion(date))),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Era {
    Legacy,
    Current,
}

#[derive(Clone, Debug)]
pub struct ApiVersionContext {
    requested_version: RequestedVersion,
    caller: CallerKind,
}

impl Default for ApiVersionContext {
    fn default() -> Self {
        Self {
            requested_version: RequestedVersion::NotProvided,
            caller: CallerKind::Server,
        }
    }
}

impl ApiVersionContext {
    pub fn new(request_headers: &HeaderMap, caller: CallerKind) -> Self {
        Self {
            requested_version: RequestedVersion::from_header(
                request_headers.get(headers::X_API_VERSION_DATE),
            ),
            caller,
        }
    }

    pub fn with_client_caller(mut self) -> Self {
        self.caller = CallerKind::Client;
        self
    }

    pub fn caller(&self) -> CallerKind {
        self.caller
    }

    fn era_since(&self, since: ApiVersion) -> RouterResult<Era> {
        match (self.caller, self.requested_version) {
            (CallerKind::Client, _) => Ok(Era::Current),
            (CallerKind::Server, RequestedVersion::Malformed) => {
                Err(ApiVersion::malformed_header_error())
            }
            (CallerKind::Server, RequestedVersion::Valid(version))
                if version.is_on_or_after(since) =>
            {
                Ok(Era::Current)
            }
            (CallerKind::Server, _) => Ok(Era::Legacy),
        }
    }
}

#[derive(Clone, Debug)]
pub struct ChangeContext {
    pub era: Era,
    pub caller: CallerKind,
    pub flow: Flow,
}

impl ChangeContext {
    pub fn is_active(&self) -> bool {
        self.era == Era::Current
    }
}

pub struct RequestEntry {
    pub flow: Flow,
    pub payload_type: fn() -> TypeId,
    pub run: fn(&dyn Any, &ChangeContext) -> RouterResult<()>,
}

pub struct ResponseEntry {
    pub flow: Flow,
    pub payload_type: fn() -> TypeId,
    pub run: fn(&mut dyn Any, &ChangeContext) -> RouterResult<()>,
}

pub trait ConditionFlow: Any {
    const FLOW: Flow;
    type Draft: Any;
    type Loaded: Any;
    type Built;

    fn build(draft: Self::Draft, loaded: Self::Loaded) -> Self::Built;
}

pub struct ConditionEntry {
    pub flow: Flow,
    pub condition_flow: fn() -> TypeId,
    pub run: fn(&mut dyn Any, &dyn Any, &ChangeContext) -> RouterResult<()>,
}

pub struct ChangeSpec {
    pub since: ApiVersion,
    pub requests: &'static [RequestEntry],
    pub responses: &'static [ResponseEntry],
    pub conditions: &'static [ConditionEntry],
}

pub struct Conditioned<F: ConditionFlow> {
    draft: F::Draft,
    loaded: F::Loaded,
}

impl<F: ConditionFlow> Conditioned<F> {
    pub fn build(self) -> F::Built {
        F::build(self.draft, self.loaded)
    }
}

pub fn run_conditions<F: ConditionFlow>(
    changes: &'static [ChangeSpec],
    context: &ApiVersionContext,
    mut draft: F::Draft,
    loaded: F::Loaded,
) -> RouterResult<Conditioned<F>> {
    let flow_type = TypeId::of::<F>();
    let mut ordered: Vec<&ChangeSpec> = changes.iter().collect();
    ordered.sort_by_key(|change| change.since);

    for change in ordered {
        let mut change_context = None;
        for entry in change
            .conditions
            .iter()
            .filter(|entry| entry.flow == F::FLOW && (entry.condition_flow)() == flow_type)
        {
            let resolved = match change_context.take() {
                Some(resolved) => resolved,
                None => ChangeContext {
                    era: context.era_since(change.since)?,
                    caller: context.caller(),
                    flow: F::FLOW,
                },
            };
            (entry.run)(&mut draft, &loaded, &resolved)?;
            change_context = Some(resolved);
        }
    }

    Ok(Conditioned { draft, loaded })
}

impl ChangeSpec {
    fn touches(&self, flow: &Flow) -> bool {
        self.requests.iter().any(|entry| &entry.flow == flow)
            || self.responses.iter().any(|entry| &entry.flow == flow)
    }
}

pub fn payload_type_mismatch() -> Report<errors::ApiErrorResponse> {
    report!(errors::ApiErrorResponse::InternalServerError)
        .attach_printable("Versioned function was invoked with an unexpected payload type")
}

pub struct VersionPlan {
    flow: Flow,
    changes: &'static [ChangeSpec],
    context: ApiVersionContext,
}

impl VersionPlan {
    pub fn new(changes: &'static [ChangeSpec], flow: Flow, context: ApiVersionContext) -> Self {
        Self {
            flow,
            changes,
            context,
        }
    }

    fn change_context(&self, change: &ChangeSpec) -> RouterResult<ChangeContext> {
        Ok(ChangeContext {
            era: self.context.era_since(change.since)?,
            caller: self.context.caller(),
            flow: self.flow.clone(),
        })
    }

    pub fn validate_request<T: Any>(&self, payload: &T) -> RouterResult<()> {
        let payload_type = TypeId::of::<T>();
        let mut registered = false;
        let mut matched = false;

        for change in self
            .changes
            .iter()
            .filter(|change| change.touches(&self.flow))
        {
            let context = self.change_context(change)?;
            for entry in change
                .requests
                .iter()
                .filter(|entry| entry.flow == self.flow)
            {
                registered = true;
                if (entry.payload_type)() != payload_type {
                    continue;
                }
                matched = true;
                if context.is_active() {
                    (entry.run)(payload, &context)?;
                }
            }
        }

        match (registered, matched) {
            (true, false) => Err(payload_type_mismatch().attach_printable(format!(
                "No request function accepts the payload of {}",
                self.flow
            ))),
            _ => Ok(()),
        }
    }

    pub fn present_response<Q: Any>(
        &self,
        response: &mut ApplicationResponse<Q>,
    ) -> RouterResult<()> {
        let body: &mut dyn Any = match response {
            ApplicationResponse::Json(body) => body,
            ApplicationResponse::JsonWithHeaders((body, _)) => body,
            _ => return Ok(()),
        };
        let body_type = Any::type_id(&*body);

        let mut ordered: Vec<(&ChangeSpec, &ResponseEntry)> = self
            .changes
            .iter()
            .flat_map(|change| {
                change
                    .responses
                    .iter()
                    .filter(|entry| entry.flow == self.flow)
                    .map(move |entry| (change, entry))
            })
            .collect();
        ordered.sort_by_key(|(change, _)| std::cmp::Reverse(change.since));

        let mut matched = false;
        for (change, entry) in &ordered {
            if (entry.payload_type)() != body_type {
                continue;
            }
            matched = true;
            let context = self.change_context(change)?;
            (entry.run)(body, &context)?;
        }

        match (ordered.is_empty(), matched) {
            (false, false) => Err(payload_type_mismatch().attach_printable(format!(
                "No response function accepts the response of {}",
                self.flow
            ))),
            _ => Ok(()),
        }
    }
}

#[macro_export]
macro_rules! time_machine {
    ($({
        since: [$($date:tt)+],
        request: [$($request_flow:path => $request_type:ty : $request_fn:path),* $(,)?],
        response: [$($response_flow:path => $response_type:ty : $response_fn:path),* $(,)?],
        conditions: [$($condition_flow:path => $condition_marker:ty : $condition_fn:path),* $(,)?] $(,)?
    })+) => {
        pub static CHANGES: &[$crate::services::api_version::ChangeSpec] = &[
            $(
                $crate::services::api_version::ChangeSpec {
                    since: $crate::services::api_version::ApiVersion::new(
                        time::macros::date!($($date)+),
                    ),
                    requests: &[
                        $(
                            $crate::services::api_version::RequestEntry {
                                flow: $request_flow,
                                payload_type: || std::any::TypeId::of::<$request_type>(),
                                run: |payload, context| match payload.downcast_ref::<$request_type>() {
                                    Some(payload) => $request_fn(payload, context),
                                    None => Err($crate::services::api_version::payload_type_mismatch()),
                                },
                            }
                        ),*
                    ],
                    conditions: &[
                        $(
                            $crate::services::api_version::ConditionEntry {
                                flow: $condition_flow,
                                condition_flow: || std::any::TypeId::of::<$condition_marker>(),
                                run: |draft, loaded, context| {
                                    match (
                                        draft.downcast_mut::<
                                            <$condition_marker as $crate::services::api_version::ConditionFlow>::Draft,
                                        >(),
                                        loaded.downcast_ref::<
                                            <$condition_marker as $crate::services::api_version::ConditionFlow>::Loaded,
                                        >(),
                                    ) {
                                        (Some(draft), Some(loaded)) => {
                                            $condition_fn(draft, loaded, context)
                                        }
                                        _ => Err($crate::services::api_version::payload_type_mismatch()),
                                    }
                                },
                            }
                        ),*
                    ],
                    responses: &[
                        $(
                            $crate::services::api_version::ResponseEntry {
                                flow: $response_flow,
                                payload_type: || std::any::TypeId::of::<$response_type>(),
                                run: |payload, context| match payload.downcast_mut::<$response_type>() {
                                    Some(payload) => $response_fn(payload, context),
                                    None => Err($crate::services::api_version::payload_type_mismatch()),
                                },
                            }
                        ),*
                    ],
                },
            )+
        ];
    };
}

#[macro_export]
macro_rules! reject_request_field {
    ($condition:expr, $field:literal) => {
        if $condition {
            return Err(error_stack::report!(
                $crate::core::errors::ApiErrorResponse::InvalidRequestData {
                    message: format!("{} cannot be set in this request", $field),
                }
            )
            .attach_printable(concat!("Restricted request field supplied: ", $field)));
        }
    };
}
