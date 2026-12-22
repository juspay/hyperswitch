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

    pub fn era_for<C: ApiChange>(&self) -> Era {
        self.era_since(C::SINCE).unwrap_or(Era::Current)
    }

    pub fn is_active<C: ApiChange>(&self) -> bool {
        self.era_for::<C>() == Era::Current
    }
}

pub trait ApiChange {
    const SINCE: ApiVersion;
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
    pub fn draft(&self) -> &F::Draft {
        &self.draft
    }

    pub fn loaded(&self) -> &F::Loaded {
        &self.loaded
    }

    pub fn into_draft(self) -> F::Draft {
        self.draft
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
    ($($name:ident {
        since: [$($date:tt)+],
        request: [$($request_flow:path => $request_type:ty : $request_fn:path),* $(,)?],
        response: [$($response_flow:path => $response_type:ty : $response_fn:path),* $(,)?],
        conditions: [$($condition_flow:path => $condition_marker:ty : $condition_fn:path),* $(,)?] $(,)?
    })+) => {
        $(
            pub struct $name;

            impl $crate::services::api_version::ApiChange for $name {
                const SINCE: $crate::services::api_version::ApiVersion =
                    $crate::services::api_version::ApiVersion::new(time::macros::date!($($date)+));
            }
        )+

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

#[cfg(test)]
mod tests {
    use actix_web::http::header::{HeaderName, HeaderValue};

    use super::*;

    #[derive(Debug, Default)]
    struct Page {
        marks: Vec<String>,
    }

    #[derive(Debug, Default)]
    struct Submission {
        restricted: Option<String>,
    }

    fn reject_restricted(submission: &Submission, _context: &ChangeContext) -> RouterResult<()> {
        reject_request_field!(submission.restricted.is_some(), "restricted");
        Ok(())
    }

    fn mark_first(page: &mut Page, context: &ChangeContext) -> RouterResult<()> {
        page.marks.push(format!("first:{:?}", context.era));
        Ok(())
    }

    fn mark_first_all(pages: &mut [Page], context: &ChangeContext) -> RouterResult<()> {
        pages
            .iter_mut()
            .try_for_each(|page| mark_first(page, context))
    }

    #[derive(Debug, Default, PartialEq)]
    struct Stamps {
        marks: Vec<String>,
    }

    struct PageConditions;

    impl ConditionFlow for PageConditions {
        const FLOW: Flow = Flow::ProfileCreate;
        type Draft = Stamps;
        type Loaded = String;
    }

    struct UnregisteredConditions;

    impl ConditionFlow for UnregisteredConditions {
        const FLOW: Flow = Flow::ProfileDelete;
        type Draft = Stamps;
        type Loaded = String;
    }

    fn stamp_origin(
        stamps: &mut Stamps,
        loaded: &String,
        _context: &ChangeContext,
    ) -> RouterResult<()> {
        stamps.marks.push(format!("loaded:{loaded}"));
        Ok(())
    }

    fn stamp_era(
        stamps: &mut Stamps,
        _loaded: &String,
        context: &ChangeContext,
    ) -> RouterResult<()> {
        stamps.marks.push(format!("era:{:?}", context.era));
        Ok(())
    }

    fn mark_second(page: &mut Page, context: &ChangeContext) -> RouterResult<()> {
        page.marks.push(format!("second:{:?}", context.era));
        Ok(())
    }

    time_machine! {
        First {
            since: [2027-01-01],
            request: [Flow::ProfileCreate => Submission: reject_restricted],
            response: [
                Flow::ProfileRetrieve => Page: mark_first,
                Flow::ProfileList => Vec<Page>: mark_first_all,
            ],
            conditions: [
                Flow::ProfileCreate => PageConditions: stamp_origin,
                Flow::ProfileCreate => PageConditions: stamp_era,
            ],
        }
        Second {
            since: [2028-01-01],
            request: [],
            response: [Flow::ProfileRetrieve => Page: mark_second],
            conditions: [],
        }
    }

    fn version_context(header_date: Option<&str>, caller: CallerKind) -> ApiVersionContext {
        let mut request_headers = HeaderMap::new();
        if let Some(date) = header_date {
            request_headers.insert(
                HeaderName::from_static("x-api-version-date"),
                HeaderValue::from_str(date).expect("valid header value"),
            );
        }
        ApiVersionContext::new(&request_headers, caller)
    }

    fn plan(flow: Flow, header_date: Option<&str>, caller: CallerKind) -> VersionPlan {
        VersionPlan::new(CHANGES, flow, version_context(header_date, caller))
    }

    fn conditioned_marks<F: ConditionFlow<Draft = Stamps, Loaded = String>>(
        header_date: Option<&str>,
        caller: CallerKind,
    ) -> RouterResult<Vec<String>> {
        run_conditions::<F>(
            CHANGES,
            &version_context(header_date, caller),
            Stamps::default(),
            "db".to_string(),
        )
        .map(|conditioned| conditioned.into_draft().marks)
    }

    fn presented(plan: &VersionPlan) -> RouterResult<Vec<String>> {
        let mut response = ApplicationResponse::Json(Page::default());
        plan.present_response(&mut response)?;
        match response {
            ApplicationResponse::Json(page) => Ok(page.marks),
            _ => Err(payload_type_mismatch()),
        }
    }

    fn is_invalid_request<T>(result: RouterResult<T>) -> bool {
        matches!(
            result.err().map(|error| error.current_context().clone()),
            Some(errors::ApiErrorResponse::InvalidRequestData { .. })
        )
    }

    fn is_internal_error<T>(result: RouterResult<T>) -> bool {
        matches!(
            result.err().map(|error| error.current_context().clone()),
            Some(errors::ApiErrorResponse::InternalServerError)
        )
    }

    #[test]
    fn older_date_keeps_legacy_behaviour() {
        let plan = plan(Flow::ProfileCreate, Some("2026-06-01"), CallerKind::Server);
        let submission = Submission {
            restricted: Some("value".to_string()),
        };
        assert!(plan.validate_request(&submission).is_ok());

        let plan = self::plan(
            Flow::ProfileRetrieve,
            Some("2026-06-01"),
            CallerKind::Server,
        );
        assert_eq!(
            presented(&plan).expect("presented"),
            vec!["second:Legacy", "first:Legacy"]
        );
    }

    #[test]
    fn newer_date_activates_only_the_changes_it_reaches() {
        let plan = plan(Flow::ProfileCreate, Some("2027-06-01"), CallerKind::Server);
        let submission = Submission {
            restricted: Some("value".to_string()),
        };
        assert!(is_invalid_request(plan.validate_request(&submission)));
        assert!(plan.validate_request(&Submission::default()).is_ok());

        let plan = self::plan(
            Flow::ProfileRetrieve,
            Some("2027-06-01"),
            CallerKind::Server,
        );
        assert_eq!(
            presented(&plan).expect("presented"),
            vec!["second:Legacy", "first:Current"]
        );
    }

    #[test]
    fn missing_header_is_legacy_for_server_callers() {
        let plan = plan(Flow::ProfileRetrieve, None, CallerKind::Server);
        assert_eq!(
            presented(&plan).expect("presented"),
            vec!["second:Legacy", "first:Legacy"]
        );
    }

    #[test]
    fn malformed_header_is_rejected_where_a_change_is_registered() {
        let request_plan = plan(Flow::ProfileCreate, Some("yesterday"), CallerKind::Server);
        assert!(is_invalid_request(
            request_plan.validate_request(&Submission::default())
        ));

        let response_plan = plan(Flow::ProfileRetrieve, Some("yesterday"), CallerKind::Server);
        assert!(is_invalid_request(presented(&response_plan)));

        let unlisted = plan(Flow::ProfileDelete, Some("yesterday"), CallerKind::Server);
        assert!(unlisted.validate_request(&Submission::default()).is_ok());
    }

    #[test]
    fn client_callers_always_get_the_new_behaviour() {
        let plan = plan(Flow::ProfileCreate, None, CallerKind::Client);
        let submission = Submission {
            restricted: Some("value".to_string()),
        };
        assert!(is_invalid_request(plan.validate_request(&submission)));

        let plan = self::plan(
            Flow::ProfileRetrieve,
            Some("2020-01-01"),
            CallerKind::Client,
        );
        assert_eq!(
            presented(&plan).expect("presented"),
            vec!["second:Current", "first:Current"]
        );
    }

    #[test]
    fn conditions_run_in_declaration_order_with_the_era() {
        assert_eq!(
            conditioned_marks::<PageConditions>(Some("2027-06-01"), CallerKind::Server)
                .expect("conditioned"),
            vec!["loaded:db", "era:Current"]
        );
        assert_eq!(
            conditioned_marks::<PageConditions>(Some("2026-06-01"), CallerKind::Server)
                .expect("conditioned"),
            vec!["loaded:db", "era:Legacy"]
        );
        assert_eq!(
            conditioned_marks::<PageConditions>(None, CallerKind::Client).expect("conditioned"),
            vec!["loaded:db", "era:Current"]
        );
    }

    #[test]
    fn malformed_header_rejects_registered_conditions() {
        assert!(is_invalid_request(conditioned_marks::<PageConditions>(
            Some("yesterday"),
            CallerKind::Server
        )));
    }

    #[test]
    fn flow_without_conditions_passes_through() {
        assert!(conditioned_marks::<UnregisteredConditions>(
            Some("2027-06-01"),
            CallerKind::Server
        )
        .expect("conditioned")
        .is_empty());
    }

    #[test]
    fn stacked_changes_run_newest_first() {
        let _ = (First, Second);
        assert!(<Second as ApiChange>::SINCE > <First as ApiChange>::SINCE);
        let plan = plan(
            Flow::ProfileRetrieve,
            Some("2028-06-01"),
            CallerKind::Server,
        );
        assert_eq!(
            presented(&plan).expect("presented"),
            vec!["second:Current", "first:Current"]
        );
    }

    #[test]
    fn list_responses_are_presented_item_by_item() {
        let plan = plan(Flow::ProfileList, Some("2027-06-01"), CallerKind::Server);
        let mut response = ApplicationResponse::Json(vec![Page::default(), Page::default()]);
        plan.present_response(&mut response).expect("presented");
        match response {
            ApplicationResponse::Json(pages) => assert!(pages
                .iter()
                .all(|page| page.marks == vec!["first:Current".to_string()])),
            _ => panic!("expected a json response"),
        }
    }

    #[test]
    fn unlisted_flows_are_left_untouched() {
        let plan = plan(Flow::ProfileDelete, Some("2027-06-01"), CallerKind::Server);
        let submission = Submission {
            restricted: Some("value".to_string()),
        };
        assert!(plan.validate_request(&submission).is_ok());
        assert!(presented(&plan).expect("presented").is_empty());
    }

    #[test]
    fn mismatched_payload_types_fail_closed() {
        let request_plan = plan(Flow::ProfileCreate, Some("2027-06-01"), CallerKind::Server);
        assert!(is_internal_error(
            request_plan.validate_request(&"not a submission".to_string())
        ));

        let response_plan = plan(
            Flow::ProfileRetrieve,
            Some("2027-06-01"),
            CallerKind::Server,
        );
        let mut response = ApplicationResponse::Json("not a page".to_string());
        assert!(is_internal_error(
            response_plan.present_response(&mut response)
        ));
    }
}
