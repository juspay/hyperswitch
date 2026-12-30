use std::any::{Any, TypeId};

use actix_web::http::header::{HeaderMap, HeaderValue};
use error_stack::{report, Report};
use hyperswitch_domain_models::versioning::{
    Caller, HookResolver, ResolvedStoragePlan, StorageEntry, VersionDimension, WriteContext,
};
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

    pub fn from_headers(request_headers: &HeaderMap) -> RouterResult<Option<Self>> {
        request_headers
            .get(headers::X_API_VERSION_DATE)
            .map(Self::from_header_value)
            .transpose()
    }

    fn from_header_value(header_value: &HeaderValue) -> RouterResult<Self> {
        header_value
            .to_str()
            .ok()
            .and_then(|raw| Self::parse_date(raw).ok())
            .map(Self)
            .ok_or_else(Self::malformed_header_error)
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

    pub fn date(self) -> Date {
        self.0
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

impl From<CallerKind> for Caller {
    fn from(caller: CallerKind) -> Self {
        match caller {
            CallerKind::Client => Self::Client,
            CallerKind::Server => Self::Server,
        }
    }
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
            | AuthenticationType::EmbeddedJwt { .. }
            | AuthenticationType::NoAuth => Self::Client,
            AuthenticationType::ApiKey { .. }
            | AuthenticationType::AdminApiKey
            | AuthenticationType::AdminApiAuthWithMerchantId { .. }
            | AuthenticationType::BasicAuth { .. }
            | AuthenticationType::MerchantId { .. }
            | AuthenticationType::PublishableKey { .. }
            | AuthenticationType::SdkAuthorization { .. }
            | AuthenticationType::WebhookAuth { .. }
            | AuthenticationType::InternalMerchantIdProfileId { .. }
            | AuthenticationType::InternalApiKey => Self::Server,
        }
    }
}

#[derive(Clone, Debug)]
pub struct ApiVersionContext {
    requested_version: Option<ApiVersion>,
    caller: CallerKind,
}

impl Default for ApiVersionContext {
    fn default() -> Self {
        Self {
            requested_version: None,
            caller: CallerKind::Server,
        }
    }
}

impl ApiVersionContext {
    pub fn new(requested_version: Option<ApiVersion>, caller: CallerKind) -> Self {
        Self {
            requested_version,
            caller,
        }
    }

    pub fn caller(&self) -> CallerKind {
        self.caller
    }

    pub fn requested_date(&self) -> Option<Date> {
        self.requested_version.map(ApiVersion::date)
    }

    fn effective_version(&self, registry: &Registry) -> ApiVersion {
        registry.clamp(self.requested_version.unwrap_or(registry.default))
    }
}

#[derive(Clone, Debug)]
pub struct ApiChangeContext {
    pub caller: CallerKind,
    pub flow: Flow,
}

pub struct RequestEntry {
    pub flow: Flow,
    pub payload_type: fn() -> TypeId,
    pub run: fn(&dyn Any, &ApiChangeContext) -> RouterResult<()>,
}

pub struct ResponseEntry {
    pub flow: Flow,
    pub payload_type: fn() -> TypeId,
    pub run: fn(&mut dyn Any, &ApiChangeContext) -> RouterResult<()>,
}

pub struct ChangeSpec {
    pub since: ApiVersion,
    pub requests: &'static [RequestEntry],
    pub responses: &'static [ResponseEntry],
    pub storage: &'static [StorageEntry],
}

#[derive(Clone, Copy)]
pub struct Registry {
    pub default: ApiVersion,
    pub changes: &'static [ChangeSpec],
}

impl Registry {
    pub const fn new(default: ApiVersion, changes: &'static [ChangeSpec]) -> Self {
        Self { default, changes }
    }

    fn first_since(&self) -> Option<ApiVersion> {
        self.changes.iter().map(|change| change.since).min()
    }

    fn clamp(&self, version: ApiVersion) -> ApiVersion {
        match self.first_since() {
            Some(first) if version < first => first,
            _ => version,
        }
    }

    fn newest_at_or_before<E>(
        candidates: impl Iterator<Item = (ApiVersion, E)>,
        version: ApiVersion,
    ) -> Option<E> {
        candidates
            .filter(|(since, _)| *since <= version)
            .max_by_key(|(since, _)| *since)
            .map(|(_, entry)| entry)
    }

    pub fn resolve_storage_plan(&self, dimension: VersionDimension) -> ResolvedStoragePlan {
        let VersionDimension::Request { date, caller } = dimension;
        let version = self.clamp(date.map_or(self.default, ApiVersion::new));

        let mut domain_types: Vec<TypeId> = Vec::new();
        for entry in self.changes.iter().flat_map(|change| change.storage.iter()) {
            let domain_type = (entry.domain_type)();
            if !domain_types.contains(&domain_type) {
                domain_types.push(domain_type);
            }
        }

        let entries = domain_types
            .into_iter()
            .filter_map(|domain_type| {
                let owner = Self::newest_at_or_before(
                    self.changes
                        .iter()
                        .filter(|change| {
                            change
                                .storage
                                .iter()
                                .any(|entry| (entry.domain_type)() == domain_type)
                        })
                        .map(|change| (change.since, change)),
                    version,
                )?;
                Some(
                    owner
                        .storage
                        .iter()
                        .filter(move |entry| (entry.domain_type)() == domain_type),
                )
            })
            .flatten()
            .collect();

        ResolvedStoragePlan::new(entries, caller)
    }
}

pub fn write_context_for(context: &ApiVersionContext) -> WriteContext {
    WriteContext::from_plan(changes::TimeMachine.resolve(VersionDimension::Request {
        date: context.requested_date(),
        caller: context.caller().into(),
    }))
}

pub fn payload_type_mismatch() -> Report<errors::ApiErrorResponse> {
    report!(errors::ApiErrorResponse::InternalServerError)
        .attach_printable("Versioned function was invoked with an unexpected payload type")
}

#[derive(Clone, Copy)]
enum FlowRegistration {
    Registered,
    Unregistered,
}

impl FlowRegistration {
    fn of(registered: bool) -> Self {
        match registered {
            true => Self::Registered,
            false => Self::Unregistered,
        }
    }
}

pub struct VersionPlan {
    flow: Flow,
    registry: Registry,
    context: ApiVersionContext,
}

impl VersionPlan {
    pub fn new(registry: Registry, flow: Flow, context: ApiVersionContext) -> Self {
        Self {
            flow,
            registry,
            context,
        }
    }

    fn change_context(&self) -> ApiChangeContext {
        ApiChangeContext {
            caller: self.context.caller(),
            flow: self.flow.clone(),
        }
    }

    pub fn validate_request<T: Any>(&self, payload: &T) -> RouterResult<()> {
        let payload_type = TypeId::of::<T>();
        let registered = self
            .registry
            .changes
            .iter()
            .any(|change| change.requests.iter().any(|entry| entry.flow == self.flow));
        let candidates = self.registry.changes.iter().flat_map(|change| {
            change
                .requests
                .iter()
                .filter(|entry| entry.flow == self.flow && (entry.payload_type)() == payload_type)
                .map(move |entry| (change.since, entry))
        });
        let candidates: Vec<_> = candidates.collect();

        let selected = self.select_entry(
            candidates,
            FlowRegistration::of(registered),
            "No request function accepts the payload of",
        )?;
        selected.map_or(Ok(()), |entry| (entry.run)(payload, &self.change_context()))
    }

    fn select_entry<E>(
        &self,
        candidates: Vec<(ApiVersion, &'static E)>,
        registration: FlowRegistration,
        mismatch_description: &str,
    ) -> RouterResult<Option<&'static E>> {
        match candidates.is_empty() {
            false => Ok(Registry::newest_at_or_before(
                candidates.into_iter(),
                self.context.effective_version(&self.registry),
            )),
            true => match registration {
                FlowRegistration::Registered => Err(payload_type_mismatch()
                    .attach_printable(format!("{mismatch_description} {}", self.flow))),
                FlowRegistration::Unregistered => Ok(None),
            },
        }
    }

    pub fn present_response<Q: Any>(
        &self,
        response: &mut ApplicationResponse<Q>,
    ) -> RouterResult<()> {
        let body: Option<&mut dyn Any> = match response {
            ApplicationResponse::Json(body) => Some(body),
            ApplicationResponse::JsonWithHeaders((body, _)) => Some(body),
            _ => None,
        };
        body.map_or(Ok(()), |body| self.present_json_body(body))
    }

    fn present_json_body(&self, body: &mut dyn Any) -> RouterResult<()> {
        let body_type = Any::type_id(&*body);
        let registered = self
            .registry
            .changes
            .iter()
            .any(|change| change.responses.iter().any(|entry| entry.flow == self.flow));
        let candidates: Vec<_> = self
            .registry
            .changes
            .iter()
            .flat_map(|change| {
                change
                    .responses
                    .iter()
                    .filter(|entry| entry.flow == self.flow && (entry.payload_type)() == body_type)
                    .map(move |entry| (change.since, entry))
            })
            .collect();

        let selected = self.select_entry(
            candidates,
            FlowRegistration::of(registered),
            "No response function accepts the response of",
        )?;
        selected.map_or(Ok(()), |entry| (entry.run)(body, &self.change_context()))
    }
}

#[macro_export]
macro_rules! time_machine {
    (
        default: $default_year:tt - $default_month:tt - $default_day:tt,
        $({
            since: [$($date:tt)+],
            api: [$($flow:path => {
                $(request: $request_type:ty => $request_fn:path,)?
                $(response: $response_type:ty => $response_fn:path,)?
            }),* $(,)?],
            storage: [$($domain:ty: { write: [$($write_fn:path),+ $(,)?] $(,)? }),* $(,)?] $(,)?
        })+
    ) => {
        pub static CHANGES: &[$crate::services::api_version::ChangeSpec] = &[
            $(
                $crate::services::api_version::ChangeSpec {
                    since: $crate::services::api_version::ApiVersion::new(
                        time::macros::date!($($date)+),
                    ),
                    requests: &[
                        $($(
                            $crate::services::api_version::RequestEntry {
                                flow: $flow,
                                payload_type: || std::any::TypeId::of::<$request_type>(),
                                run: |payload, context| match payload.downcast_ref::<$request_type>() {
                                    Some(payload) => $request_fn(payload, context),
                                    None => Err($crate::services::api_version::payload_type_mismatch()),
                                },
                            },
                        )?)*
                    ],
                    responses: &[
                        $($(
                            $crate::services::api_version::ResponseEntry {
                                flow: $flow,
                                payload_type: || std::any::TypeId::of::<$response_type>(),
                                run: |payload, context| match payload.downcast_mut::<$response_type>() {
                                    Some(payload) => $response_fn(payload, context),
                                    None => Err($crate::services::api_version::payload_type_mismatch()),
                                },
                            },
                        )?)*
                    ],
                    storage: &[
                        $($(
                            hyperswitch_domain_models::versioning::StorageEntry {
                                domain_type: || std::any::TypeId::of::<$domain>(),
                                payload_type: || std::any::TypeId::of::<<$domain as storage_impl::behaviour::Conversion>::NewDstType>(),
                                run: |payload, env| match payload.downcast_mut::<<$domain as storage_impl::behaviour::Conversion>::NewDstType>() {
                                    Some(payload) => $write_fn(payload, env),
                                    None => Err(hyperswitch_domain_models::versioning::HookError::invalid_request(
                                        "Storage hook was invoked with an unexpected payload type",
                                    )),
                                },
                            },
                            hyperswitch_domain_models::versioning::StorageEntry {
                                domain_type: || std::any::TypeId::of::<$domain>(),
                                payload_type: || std::any::TypeId::of::<<$domain as storage_impl::behaviour::UpdateConversion>::UpdateDstType>(),
                                run: |payload, env| match payload.downcast_mut::<<$domain as storage_impl::behaviour::UpdateConversion>::UpdateDstType>() {
                                    Some(payload) => $write_fn(payload, env),
                                    None => Err(hyperswitch_domain_models::versioning::HookError::invalid_request(
                                        "Storage hook was invoked with an unexpected payload type",
                                    )),
                                },
                            },
                        )+)*
                    ],
                },
            )+
        ];

        pub const REGISTRY: $crate::services::api_version::Registry =
            $crate::services::api_version::Registry::new(
                $crate::services::api_version::ApiVersion::new(
                    time::macros::date!($default_year-$default_month-$default_day),
                ),
                CHANGES,
            );

        pub struct TimeMachine;

        impl hyperswitch_domain_models::versioning::HookResolver for TimeMachine {
            fn resolve(
                &self,
                dimension: hyperswitch_domain_models::versioning::VersionDimension,
            ) -> hyperswitch_domain_models::versioning::ResolvedStoragePlan {
                REGISTRY.resolve_storage_plan(dimension)
            }
        }
    };
}

#[macro_export]
macro_rules! reject_request_field {
    ($condition:expr, $field:literal) => {
        match $condition {
            true => Err(error_stack::report!(
                $crate::core::errors::ApiErrorResponse::InvalidRequestData {
                    message: format!("{} cannot be set in this request", $field),
                }
            )
            .attach_printable(concat!("Restricted request field supplied: ", $field))),
            false => Ok(()),
        }
    };
}
