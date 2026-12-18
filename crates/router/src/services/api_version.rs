use actix_web::http::header::{HeaderMap, HeaderValue};
use error_stack::{report, Report};
use serde::{de, Deserialize, Deserializer};
use time::{macros::format_description, Date};

use crate::{
    configs::settings::ApiVersionCutoffs,
    core::errors::{self, RouterResult},
    headers,
    routes::SessionState,
    services::authentication::is_jwt_auth,
};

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
    pub fn from_headers(request_headers: &HeaderMap) -> Self {
        match is_jwt_auth(request_headers) {
            true => Self::Client,
            false => Self::Server,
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
    pub fn from_headers(request_headers: &HeaderMap) -> Self {
        Self {
            requested_version: RequestedVersion::from_header(
                request_headers.get(headers::X_API_VERSION_DATE),
            ),
            caller: CallerKind::from_headers(request_headers),
        }
    }

    pub fn as_client(self) -> Self {
        Self {
            caller: CallerKind::Client,
            ..self
        }
    }

    pub fn caller(&self) -> CallerKind {
        self.caller
    }

    pub fn requested_version(&self) -> RouterResult<Option<ApiVersion>> {
        match self.requested_version {
            RequestedVersion::NotProvided => Ok(None),
            RequestedVersion::Valid(version) => Ok(Some(version)),
            RequestedVersion::Malformed => Err(ApiVersion::malformed_header_error()),
        }
    }

    pub fn opts_into(&self, cutoff: Option<ApiVersion>) -> RouterResult<bool> {
        match cutoff {
            Some(cutoff) => Ok(self
                .requested_version()?
                .is_some_and(|requested| requested.is_on_or_after(cutoff))),
            None => Ok(false),
        }
    }
}

pub trait VersionGated: Sized {
    fn cutoff(cutoffs: &ApiVersionCutoffs) -> Option<ApiVersion>;

    fn forced_for(caller: CallerKind) -> bool;

    fn from_enforced(enforced: bool) -> Self;

    fn resolve(context: &ApiVersionContext, cutoffs: &ApiVersionCutoffs) -> RouterResult<Self> {
        let enforced = match Self::forced_for(context.caller()) {
            true => true,
            false => context.opts_into(Self::cutoff(cutoffs))?,
        };
        Ok(Self::from_enforced(enforced))
    }
}

pub trait ValidatedUnder<B> {
    fn validate_under(&self, behaviour: B) -> RouterResult<()>;
}

pub trait PresentedUnder<B> {
    fn present_under(self, behaviour: B) -> Self;
}

pub trait ValidatedForRequest {
    fn validate_for<B: VersionGated + Copy>(&self, state: &SessionState) -> RouterResult<B>
    where
        Self: ValidatedUnder<B>,
    {
        let behaviour = state.behaviour::<B>()?;
        self.validate_under(behaviour)?;
        Ok(behaviour)
    }
}

impl<T> ValidatedForRequest for T {}

pub trait PresentedForRequest: Sized {
    fn present_for<B: VersionGated + Copy>(self, state: &SessionState) -> RouterResult<Self>
    where
        Self: PresentedUnder<B>,
    {
        Ok(self.present_under(state.behaviour::<B>()?))
    }
}

impl<T> PresentedForRequest for T {}

impl<B: Copy, T: PresentedUnder<B>> PresentedUnder<B> for Vec<T> {
    fn present_under(self, behaviour: B) -> Self {
        self.into_iter()
            .map(|item| item.present_under(behaviour))
            .collect()
    }
}
