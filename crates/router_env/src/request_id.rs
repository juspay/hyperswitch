#![warn(unused, missing_docs)]
//! Request ID middleware for Actix Web applications.
//!
//! This module provides middleware to associate every HTTP request with a unique identifier.
//! The request ID can be used for distributed tracing, error tracking, and request correlation
//! across microservices.
//!
//! # Features
//!
//! - **Automatic UUID v7 generation**: Uses time-ordered UUIDs for better performance
//! - **Header reuse**: Respects incoming request ID headers for request correlation
//! - **Configurable headers**: Custom header names supported for any request ID header
//! - **Request extraction**: RequestId can be extracted in route handlers
//! - **Response headers**: Automatically adds request ID to response headers
//! - **Upstream logging**: Logs incoming request IDs for debugging
//!
//! # Examples
//!
//! ```rust
//! use router_env::{RequestIdentifier, IdReuse};
//! use actix_web::{web, App, HttpServer};
//!
//! let app = App::new()
//!     .wrap(
//!         RequestIdentifier::new("x-request-id")
//!             .use_incoming_id(IdReuse::UseIncoming)
//!     );
//! ```

use std::{
    fmt::{self, Display, Formatter},
    future::{ready, Future, Ready},
    pin::Pin,
    str::FromStr,
    sync::Arc,
    task::{Context, Poll},
};

#[cfg(feature = "deja")]
use actix_web::body::EitherBody;
use actix_web::{
    dev::{Payload, Service, ServiceRequest, ServiceResponse, Transform},
    error::ResponseError,
    http::header::{HeaderName, HeaderValue},
    Error as ActixError, FromRequest, HttpMessage, HttpRequest,
};
use error_stack::{report, ResultExt};
#[cfg(feature = "deja")]
use tracing::Instrument;
use uuid::Uuid;

#[cfg(feature = "deja")]
pub use self::boundary::RecordedRequestStandIn;

#[cfg(feature = "deja")]
pub mod db_binds;
#[cfg(feature = "deja")]
pub mod stand_in;

#[cfg(feature = "deja")]
pub(crate) mod boundary {
    use std::{
        fmt,
        future::Future,
        panic::Location,
        pin::Pin,
        sync::{Arc, OnceLock},
        task::{Context, Poll},
    };

    use actix_web::{
        body::{BodySize, MessageBody},
        dev::{Payload, ServiceRequest, ServiceResponse},
        http::header::{HeaderMap, CONTENT_LENGTH, CONTENT_TYPE},
        Error as ActixError, HttpMessage,
    };
    use bytes::Bytes;
    use deja::DejaHook;
    use hyperswitch_masking::{ExposeInterface, PeekInterface, Secret};
    use serde_json::json;

    /// What the recording holds in place of the incoming request body, set by the handler that
    /// parsed the body into its type, and so knows which of its values are secrets.
    #[derive(Clone, Debug)]
    pub enum RecordedRequestStandIn {
        /// Write each value over the captured body, at its JSON pointer.
        Replace(Vec<(String, serde_json::Value)>),
        /// Record no body: no stand-in could be made for it.
        Withhold,
    }

    impl RecordedRequestStandIn {
        /// The stand-in for a request body, from the body as it is (`real`) and as the masking
        /// crate masks it (`masked`). The crate says which leaves are secret: the ones whose mask
        /// differs. What replaces each is decided here. Keys `keep` accepts stay real. Also
        /// returns the real-to-stand-in text pairs, for the request's other events, and the text
        /// values the request carries in fields that are not secret.
        pub fn from_diff(
            real: &serde_json::Value,
            masked: &serde_json::Value,
            keep: fn(&str) -> bool,
        ) -> (
            Self,
            Vec<super::stand_in::StandInPair>,
            std::collections::HashSet<String>,
        ) {
            let mut diff = Diff::default();
            diff.collect(real, masked, String::new(), keep);
            let Diff {
                replacements,
                mut pairs,
                unchanged,
            } = diff;
            // A secret is replaced in this body because its field's type says so, whatever else
            // carries the same value. A value the request also carries in a field that is not
            // secret is only kept out of the pairs: the rewrite of the request's events that are
            // not yet captured by type replaces by value, and would replace that field too.
            pairs.retain(|(real, _)| !unchanged.contains(real.peek()));
            // An email's halves are pairs only because hyperswitch derives them; one that the
            // request also carries inside a field that is not secret (a domain in a URL) is not.
            let emails: Vec<String> = pairs
                .iter()
                .map(|(real, _)| real.peek().clone())
                .filter(|real| real.contains('@'))
                .collect();
            pairs.retain(|(real, _)| {
                let real = real.peek();
                let is_half = emails.iter().any(|email| {
                    email
                        .strip_suffix(real.as_str())
                        .is_some_and(|rest| rest.ends_with('@'))
                        || email
                            .strip_prefix(real.as_str())
                            .is_some_and(|rest| rest.starts_with('@'))
                });
                !(is_half && unchanged.iter().any(|plain| plain.contains(real.as_str())))
            });
            let replacements = replacements
                .into_iter()
                .map(|(pointer, _, stand_in)| (pointer, stand_in))
                .collect();
            (Self::Replace(replacements), pairs, unchanged)
        }

        /// Writes the stand-ins into `value`, the JSON they were made from. `false` when one has
        /// no place in it, or there is no stand-in.
        pub fn write_into(&self, value: &mut serde_json::Value) -> bool {
            match self {
                Self::Replace(replacements) => replacements.iter().all(|(pointer, stand_in)| {
                    value
                        .pointer_mut(pointer)
                        .map(|slot| *slot = stand_in.clone())
                        .is_some()
                }),
                Self::Withhold => false,
            }
        }

        /// The captured body with every stand-in written in, or `None` when one has no place
        /// in it, so the caller records no body rather than a real value.
        fn apply(&self, captured: &serde_json::Value) -> Option<serde_json::Value> {
            match self {
                Self::Replace(replacements) if replacements.is_empty() => Some(captured.clone()),
                Self::Replace(replacements) => {
                    let mut body = captured.get("json")?.clone();
                    for (pointer, value) in replacements {
                        *body.pointer_mut(pointer)? = value.clone();
                    }
                    let text = serde_json::to_string(&body).ok()?;
                    Some(deja::http::body(text.as_bytes()))
                }
                Self::Withhold => None,
            }
        }
    }

    #[derive(Default)]
    struct Diff {
        /// Pointer, the real text when the leaf is text, and the stand-in.
        replacements: Vec<(String, Option<String>, serde_json::Value)>,
        pairs: Vec<super::stand_in::StandInPair>,
        /// Text values the stand-in left as they are: the request's fields that are not secret.
        unchanged: std::collections::HashSet<String>,
    }

    impl Diff {
        fn collect(
            &mut self,
            real: &serde_json::Value,
            masked: &serde_json::Value,
            pointer: String,
            keep: fn(&str) -> bool,
        ) {
            match (real, masked) {
                (serde_json::Value::Object(real), serde_json::Value::Object(masked)) => {
                    for (key, real) in real.iter().filter(|(key, _)| !keep(key)) {
                        if let Some(masked) = masked.get(key) {
                            self.collect(real, masked, child(&pointer, key), keep);
                        }
                    }
                }
                (serde_json::Value::Array(real), serde_json::Value::Array(masked))
                    if real.len() == masked.len() =>
                {
                    for (index, (real, masked)) in real.iter().zip(masked).enumerate() {
                        self.collect(real, masked, format!("{pointer}/{index}"), keep);
                    }
                }
                // A secret is masked as text, whatever it holds.
                (real, serde_json::Value::String(mask)) if real.as_str() != Some(mask) => {
                    self.secret(real, Some(mask), pointer, keep);
                }
                (serde_json::Value::String(real), _) => {
                    self.unchanged.insert(real.clone());
                }
                _ => {}
            }
        }

        /// Stands in for a secret: its text, its number or, for a secret holding JSON, every
        /// text and number in it. `mask` is the secret's mask when it is one text value.
        fn secret(
            &mut self,
            real: &serde_json::Value,
            mask: Option<&str>,
            pointer: String,
            keep: fn(&str) -> bool,
        ) {
            // Bytes are serialized as an array of numbers: one secret, not a list of them.
            if let Some(bytes) = byte_array(real) {
                let stand_in = crate::stand_in_values::secret_bytes(&bytes, mask);
                self.replacements
                    .push((pointer, None, serde_json::Value::from(stand_in)));
                return;
            }
            // JSON with no type for its fields: by the type it is, when that is known. Otherwise
            // every text and number in it is replaced, which is safe and breaks replay only
            // where hyperswitch reads the JSON, and its type is then to be registered.
            if real.is_object() || real.is_array() {
                if let Some(stand_in) = super::stand_in::typed_secret_json(real) {
                    self.replacements.push((pointer, None, stand_in));
                    return;
                }
            }
            match real {
                serde_json::Value::String(real) => {
                    let stand_in = super::stand_in::stand_in_for(real, mask);
                    self.pairs
                        .extend(super::stand_in::pairs_for(real, &stand_in));
                    self.replacements.push((
                        pointer,
                        Some(real.clone()),
                        serde_json::Value::String(stand_in),
                    ));
                }
                serde_json::Value::Number(real) => {
                    if let Some(stand_in) = crate::stand_in_values::json_number(real) {
                        self.replacements.push((
                            pointer,
                            None,
                            serde_json::Value::Number(stand_in),
                        ));
                    }
                }
                serde_json::Value::Object(fields) => {
                    for (key, field) in fields.iter().filter(|(key, _)| !keep(key)) {
                        self.secret(field, None, child(&pointer, key), keep);
                    }
                }
                serde_json::Value::Array(items) => {
                    for (index, item) in items.iter().enumerate() {
                        self.secret(item, None, format!("{pointer}/{index}"), keep);
                    }
                }
                serde_json::Value::Null | serde_json::Value::Bool(_) => {}
            }
        }
    }

    /// `value` as bytes, when it is a non-empty array of byte values.
    fn byte_array(value: &serde_json::Value) -> Option<Vec<u8>> {
        let items = value.as_array().filter(|items| !items.is_empty())?;
        items
            .iter()
            .map(|item| item.as_u64().and_then(|byte| u8::try_from(byte).ok()))
            .collect()
    }

    /// The JSON pointer of `key` under `pointer`.
    fn child(pointer: &str, key: &str) -> String {
        format!("{pointer}/{}", key.replace('~', "~0").replace('/', "~1"))
    }

    /// Writes the handler's stand-in over the captured request body. A body with content that
    /// no handler left a stand-in for is withheld, so a real value never reaches the recording.
    fn with_stand_in_body(
        event: deja::EventBuilder,
        stand_in: Option<&RecordedRequestStandIn>,
    ) -> deja::EventBuilder {
        let mut args = event.args.clone();
        let Some(captured) = args.get_mut("request_body") else {
            return event;
        };
        let is_empty = captured
            .get("bytes_len")
            .and_then(serde_json::Value::as_u64)
            == Some(0);
        let recorded = match stand_in {
            Some(stand_in) => stand_in.apply(captured),
            None if is_empty => Some(captured.clone()),
            None => None,
        };
        *captured =
            recorded.unwrap_or_else(|| deja::http::missing_body("no stand-in for this body"));
        event.record_call_to(args)
    }

    static HOOK: OnceLock<Option<Arc<deja::RuntimeHook>>> = OnceLock::new();

    fn hook() -> Option<&'static Arc<deja::RuntimeHook>> {
        HOOK.get_or_init(deja::global_runtime_hook_from_env)
            .as_ref()
    }

    /// PROCESS-level "is deja on?" for the ingress middleware.
    ///
    /// This MUST read `process_mode`, not `mode`. `mode` on a recorder ANDs in
    /// the per-correlation sampling decision, and the ingress middleware is the
    /// thing that PUSHES that decision — gating ingress on `mode` is circular
    /// (no request is ever recorded because the decision is never set because
    /// the block that sets it is gated on the decision). `process_mode` reflects
    /// only the boot-time configuration, so it is stable before any decision
    /// exists.
    pub(super) fn process_is_active() -> bool {
        hook()
            .map(Arc::as_ref)
            .is_some_and(|hook| !hook.process_mode().is_disabled())
    }

    /// PROCESS-level "is this a record candidate?" for the ingress middleware.
    /// Reads `process_mode` for the same reason as [`process_is_active`].
    pub(super) fn process_is_record_mode() -> bool {
        hook()
            .map(Arc::as_ref)
            .is_some_and(|hook| hook.process_mode().is_record())
    }

    pub(super) fn record_id_generation(
        method_name: &'static str,
        caller: &'static Location<'static>,
        request: Secret<serde_json::Value>,
        response: Secret<serde_json::Value>,
    ) {
        let Some(hook) = hook() else {
            return;
        };
        if !hook.capture_verdict().should_capture() {
            return;
        }
        // Expose only at the deja recording boundary — `EventBuilder` takes a raw
        // `serde_json::Value`. The payloads stay `Secret` everywhere else so they
        // are redacted in Debug/logs.
        let event = deja::EventBuilder::start(
            hook.as_ref(),
            "id_generation",
            "router_env::request_id",
            method_name,
            caller,
            request.expose(),
        );
        event.finish(hook.as_ref(), response.expose(), false);
    }

    /// Replay substitution for id generation.
    ///
    /// In replay mode the active hook is a lookup-table hook; this returns the
    /// recorded id for this call site so the candidate reproduces the recorded
    /// run byte-for-byte instead of minting a fresh uuid. The hook emits an
    /// `ObservedCall` either way (hit or miss) for the divergence scorer.
    ///
    /// Returns `None` when recording (so the caller generates live) or on a
    /// replay miss (the scored divergence; the caller then generates live too).
    /// The recorded result shape mirrors `record_id_generation`'s `response`:
    /// `{"generated_value": "<id>"}`.
    pub(super) fn replay_id_generation(
        method_name: &'static str,
        caller: &'static Location<'static>,
        request: &Secret<serde_json::Value>,
    ) -> Option<String> {
        let hook = hook()?;
        if !hook.is_active() {
            return None;
        }
        let recorded = hook.try_replay_with_context(deja::ReplayLookup {
            // No miss value: on a miss the caller mints a fresh, unrecorded uuid.
            boundary: "id_generation",
            trait_name: "router_env::request_id",
            method_name,
            args: request.peek(),
            callsite_identity: None,
            caller_location: Some(caller),
        })?;
        recorded
            .get("generated_value")
            .and_then(serde_json::Value::as_str)
            .map(ToOwned::to_owned)
    }

    // Paths, queries, headers, and bodies can carry auth tokens / cardholder data / PII,
    // so they are `Secret`: the derived `Debug` redacts them, and the raw value is
    // exposed only at the deja recording boundary (`args`).
    #[derive(Debug)]
    pub(super) struct IncomingHttpRecord {
        method: String,
        path: Secret<String>,
        logged_path: String,
        query: Secret<String>,
        request_id: String,
        headers: Secret<serde_json::Value>,
        content_type: Option<String>,
        content_length: Option<u64>,
        request_body: Secret<serde_json::Value>,
    }

    impl IncomingHttpRecord {
        fn args(&self) -> serde_json::Value {
            json!({
                "method": self.method.as_str(),
                "path": self.path.peek().as_str(),
                "query": self.query.peek().as_str(),
                "request_id": self.request_id.as_str(),
                "headers": self.headers.peek().clone(),
                "content_type": self.content_type.as_deref(),
                "content_length": self.content_length,
                "request_body": self.request_body.peek().clone(),
            })
        }
    }

    pub(super) async fn capture_incoming_request(
        mut request: ServiceRequest,
        request_id: &str,
    ) -> (ServiceRequest, IncomingHttpRecord) {
        let method = request.method().as_str().to_string();
        let path = Secret::new(request.path().to_owned());
        let logged_path = crate::request_path::path_for_telemetry(request.request()).into_owned();
        let query = request.query_string().to_string();
        let headers = headers_json(request.headers());
        let content_type = request
            .headers()
            .get(CONTENT_TYPE)
            .and_then(|value| value.to_str().ok())
            .map(str::to_string);
        let content_length = request
            .headers()
            .get(CONTENT_LENGTH)
            .and_then(|value| value.to_str().ok())
            .and_then(|value| value.parse::<u64>().ok());

        let request_body = match request.extract::<Bytes>().await {
            Ok(bytes) => {
                let body = body_json(&bytes);
                request.set_payload(Payload::from(bytes));
                body
            }
            Err(error) => json!({
                "captured": false,
                "error": error.to_string(),
            }),
        };

        let record = IncomingHttpRecord {
            method,
            path,
            logged_path,
            query: Secret::new(query),
            request_id: request_id.to_string(),
            headers: Secret::new(headers),
            content_type,
            content_length,
            request_body: Secret::new(request_body),
        };
        (request, record)
    }

    fn headers_json(headers: &HeaderMap) -> serde_json::Value {
        deja::http::headers(headers.iter().map(|(name, value)| {
            let value = value
                .to_str()
                .map(str::to_string)
                .unwrap_or_else(|_| format!("{value:?}"));
            (name.as_str().to_string(), value)
        }))
    }

    fn body_json(bytes: &Bytes) -> serde_json::Value {
        deja::http::body(bytes)
    }

    // -----------------------------------------------------------------------
    // RecordingBody — wraps an Actix body to buffer chunks and finalize the
    // boundary event only after the full body has been streamed.
    // -----------------------------------------------------------------------
    pub struct RecordingBody<B> {
        inner: Pin<Box<B>>,
        finalizer: Option<deja::LazyEventFinalizer>,
        expected_body_bytes: Option<u64>,
        captured_body_bytes: u64,
    }

    impl<B> fmt::Debug for RecordingBody<B> {
        fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
            formatter
                .debug_struct("RecordingBody")
                .field("has_finalizer", &self.finalizer.is_some())
                .finish_non_exhaustive()
        }
    }

    impl<B> RecordingBody<B> {
        fn new(body: B, finalizer: deja::LazyEventFinalizer) -> Self
        where
            B: MessageBody,
        {
            let expected_body_bytes = match body.size() {
                BodySize::Sized(0) => {
                    let _ = finalizer.finalize();
                    return Self {
                        inner: Box::pin(body),
                        finalizer: None,
                        expected_body_bytes: Some(0),
                        captured_body_bytes: 0,
                    };
                }
                BodySize::Sized(bytes) => Some(bytes),
                BodySize::None | BodySize::Stream => None,
            };

            Self {
                inner: Box::pin(body),
                finalizer: Some(finalizer),
                expected_body_bytes,
                captured_body_bytes: 0,
            }
        }

        pub(super) fn passthrough(body: B) -> Self {
            Self {
                inner: Box::pin(body),
                finalizer: None,
                expected_body_bytes: None,
                captured_body_bytes: 0,
            }
        }

        #[cfg(test)]
        pub(super) fn for_test_with_finalizer(body: B, finalizer: deja::LazyEventFinalizer) -> Self
        where
            B: MessageBody,
        {
            Self::new(body, finalizer)
        }
    }

    // Pin<Box<B>> is always Unpin, so RecordingBody is always Unpin regardless of B.
    impl<B> Unpin for RecordingBody<B> {}

    impl<B: MessageBody> MessageBody for RecordingBody<B> {
        type Error = B::Error;

        fn size(&self) -> BodySize {
            self.inner.size()
        }

        fn poll_next(
            self: Pin<&mut Self>,
            cx: &mut Context<'_>,
        ) -> Poll<Option<Result<Bytes, Self::Error>>> {
            // Safe because RecordingBody<B> is Unpin.
            let this = Pin::get_mut(self);

            match this.inner.as_mut().poll_next(cx) {
                Poll::Ready(None) => {
                    // Emit the finalizer sentinel (a timing marker for the
                    // divergence scorer). No joining: detached work runs freely
                    // and is judged via lineage + canonicalization.
                    if let Some(finalizer) = this.finalizer.take() {
                        let _ = finalizer.finalize();
                    }
                    Poll::Ready(None)
                }
                Poll::Ready(Some(Ok(chunk))) => {
                    if let Some(finalizer) = this.finalizer.as_mut() {
                        finalizer.capture_chunk(&chunk);
                    }
                    this.captured_body_bytes = this
                        .captured_body_bytes
                        .saturating_add(u64::try_from(chunk.len()).unwrap_or(u64::MAX));
                    if this
                        .expected_body_bytes
                        .is_some_and(|expected| this.captured_body_bytes >= expected)
                    {
                        if let Some(finalizer) = this.finalizer.take() {
                            let _ = finalizer.finalize();
                        }
                    }
                    Poll::Ready(Some(Ok(chunk)))
                }
                other => other,
            }
        }
    }

    // -----------------------------------------------------------------------
    // RecordedIncomingFuture — polls the inner service, then swaps the
    // response body for a RecordingBody so the event finalizes lazily.
    // -----------------------------------------------------------------------
    pub(super) fn recorded_incoming<F, B>(
        future: F,
        record: IncomingHttpRecord,
    ) -> RecordedIncomingFuture<B>
    where
        F: Future<Output = Result<ServiceResponse<B>, ActixError>> + 'static,
        B: 'static,
    {
        RecordedIncomingFuture {
            inner: Box::pin(future),
            record: Some(record),
            event: None,
            caller: Location::caller(),
        }
    }

    pub(super) struct RecordedIncomingFuture<B> {
        inner: Pin<Box<dyn Future<Output = Result<ServiceResponse<B>, ActixError>> + 'static>>,
        record: Option<IncomingHttpRecord>,
        event: Option<deja::EventBuilder>,
        caller: &'static Location<'static>,
    }

    impl<B: MessageBody + 'static> Future for RecordedIncomingFuture<B> {
        type Output = Result<ServiceResponse<RecordingBody<B>>, ActixError>;

        fn poll(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Self::Output> {
            if self.event.is_none() {
                if let (Some(hook), Some(record)) = (hook(), self.record.as_ref()) {
                    if hook.capture_verdict().should_capture() {
                        let args = record.args();
                        self.event = Some(
                            deja::EventBuilder::start(
                                hook.as_ref(),
                                "http_incoming",
                                "RequestIdMiddleware",
                                "call",
                                self.caller,
                                args,
                            )
                            // Self-describe the correlation root so replay tooling
                            // reads a role rather than having to know this
                            // boundary's name.
                            .with_role(deja::ROLE_INGRESS)
                            .with_semantics(deja::BoundarySemantics {
                                replay_strategy: deja::ReplayStrategy::Substitute,
                                kind: None,
                                declaration: Some(
                                    deja::BoundaryDeclaration::default().reply_canon(
                                        deja::CanonRef::new(
                                            "project:!created_at,!last_synced,!modified_at",
                                        ),
                                    ),
                                ),
                            }),
                        );
                    }
                }
            }

            let result = match self.inner.as_mut().poll(cx) {
                Poll::Pending => return Poll::Pending,
                Poll::Ready(result) => result,
            };

            match result {
                Ok(response) => {
                    let partial = if let Some(record) = self.record.take() {
                        partial_result_json(&record, &response)
                    } else {
                        json!({})
                    };

                    let event = self.event.take().map(|event| {
                        let extensions = response.request().extensions();
                        with_stand_in_body(event, extensions.get::<RecordedRequestStandIn>())
                    });
                    let finalizer = if let (Some(event), Some(hook)) = (event, hook()) {
                        let hook_clone: Arc<deja::RuntimeHook> = Arc::clone(hook);
                        let hook_dyn: Arc<dyn DejaHook> = hook_clone;
                        Some(deja::LazyEventFinalizer::new(
                            event, hook_dyn, partial, false,
                        ))
                    } else {
                        None
                    };

                    let mapped = response.map_body(|_head, body| {
                        if let Some(finalizer) = finalizer {
                            RecordingBody::new(body, finalizer)
                        } else {
                            RecordingBody::passthrough(body)
                        }
                    });

                    Poll::Ready(Ok(mapped))
                }
                Err(error) => {
                    if let (Some(hook), Some(event), Some(record)) =
                        (hook(), self.event.take(), self.record.take())
                    {
                        let event = with_stand_in_body(event, None);
                        event.finish(hook.as_ref(), error_result_json(&record, &error), true);
                    }
                    Poll::Ready(Err(error))
                }
            }
        }
    }

    fn partial_result_json<B>(
        record: &IncomingHttpRecord,
        response: &ServiceResponse<B>,
    ) -> serde_json::Value {
        json!({
            "method": record.method.as_str(),
            "path": record.logged_path.as_str(),
            "query": record.query.peek().as_str(),
            "request_id": record.request_id.as_str(),
            "status": response.status().as_u16(),
        })
    }

    fn error_result_json(record: &IncomingHttpRecord, error: &ActixError) -> serde_json::Value {
        let status = error.as_response_error().status_code();
        json!({
            "method": record.method.as_str(),
            "path": record.logged_path.as_str(),
            "query": record.query.peek().as_str(),
            "request_id": record.request_id.as_str(),
            "status": status.as_u16(),
            "error": error.to_string(),
        })
    }
}

/// Custom result type for request ID operations.
pub type RequestIdResult<T> = Result<T, error_stack::Report<RequestIdError>>;

/// Errors that can occur when working with request IDs.
#[derive(Debug, Clone)]
pub enum RequestIdError {
    /// No request ID is associated with the current request.
    NoAssociatedId,
    /// Failed to convert header value to request ID.
    InvalidHeaderValue {
        /// The invalid header value that caused the error.
        value: String,
    },
}

impl error_stack::Context for RequestIdError {}

impl ResponseError for RequestIdError {}

impl Display for RequestIdError {
    fn fmt(&self, fmt: &mut Formatter<'_>) -> fmt::Result {
        match self {
            Self::NoAssociatedId => write!(fmt, "No request ID associated with this request"),
            Self::InvalidHeaderValue { value } => write!(fmt, "Invalid header value: {}", value),
        }
    }
}

/// Configuration for handling incoming request ID headers.
#[derive(Clone, Copy, PartialEq, Eq, Default, Debug, serde::Deserialize, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub enum IdReuse {
    /// Reuse the incoming request ID if present, otherwise generate a new one.
    UseIncoming,
    /// Always generate a new request ID, ignoring any incoming headers.
    #[default]
    IgnoreIncoming,
}

/// Generate a new UUID v7 request ID.
#[cfg_attr(feature = "deja", track_caller)]
fn generate_uuid_v7() -> String {
    #[cfg(feature = "deja")]
    {
        // Only INTERNAL generations — fired inside a correlated request, so
        // `current_correlation_id()` is `Some` — are instrumented as entropy seams
        // (recorded + substituted so a mid-request sub-id reproduces byte-exact).
        //
        // The TOP-LEVEL bootstrap request-id is minted in the ingress middleware
        // BEFORE the correlation scope exists (`current_correlation_id() == None`).
        // It is not a standalone seam: it IS the `http_incoming` boundary's
        // identity, captured there and anchored on replay via the injected
        // x-request-id header (the candidate reuses it instead of regenerating).
        // Recording it separately only produced omitted-on-replay noise, so we fold
        // it into `http_incoming` by generating it live without recording.
        if deja::__private::current_correlation_id().is_some() {
            let caller = std::panic::Location::caller();
            let request =
                hyperswitch_masking::Secret::new(serde_json::json!({ "source": "uuid_v7" }));

            // REPLAY: serve the recorded id for this call site (correlated, so it
            // matches robustly). A miss falls through to live generation.
            if let Some(recorded) =
                boundary::replay_id_generation("generate_uuid_v7", caller, &request)
            {
                return recorded;
            }

            // RECORD (or replay miss): generate live and record the value.
            #[allow(
                clippy::disallowed_methods,
                reason = "this IS the seam: the record/replay boundary is written out by hand just above, because router_env cannot depend on common_utils -- common_utils depends on router_env, so the reverse edge would be a cycle"
            )]
            let generated_value = Uuid::now_v7().to_string();
            boundary::record_id_generation(
                "generate_uuid_v7",
                caller,
                request,
                hyperswitch_masking::Secret::new(
                    serde_json::json!({ "generated_value": generated_value.clone() }),
                ),
            );
            return generated_value;
        }

        // Bootstrap / uncorrelated: generate live; identity folds into http_incoming.
        #[allow(
            clippy::disallowed_methods,
            reason = "uncorrelated bootstrap id: there is no correlation yet, so there is no recording to serve it from; it folds into http_incoming's identity. router_env cannot reach the common_utils seams anyway -- that edge would be a cycle"
        )]
        Uuid::now_v7().to_string()
    }

    #[cfg(not(feature = "deja"))]
    {
        #[allow(
            clippy::disallowed_methods,
            reason = "deja is off in this build, so there is no boundary to route through; and router_env cannot reach the common_utils seams either, that edge would be a cycle"
        )]
        Uuid::now_v7().to_string()
    }
}

/// Request ID middleware that takes a configurable header name
/// and determines how to handle incoming request IDs.
#[derive(Clone)]
// Feature-off the `recording_sampler` field is absent, so the struct derives
// Debug exactly as before; feature-on it holds a non-Debug trait object and
// uses the manual impl below.
#[cfg_attr(not(feature = "deja"), derive(Debug))]
pub struct RequestIdentifier {
    header_name: String,
    use_incoming_id: IdReuse,
    #[cfg(feature = "deja")]
    recording_sampler: Option<Arc<dyn RequestRecordingSampler>>,
}

/// Request ID value that can be extracted in route handlers.
///
/// Wraps an `Arc<str>` for optimal performance in web middleware.
#[derive(Clone, PartialEq, Eq, Debug, Hash)]
pub struct RequestId(Arc<str>);

/// Trusted ingress facts used to resolve Deja request recording sampling.
#[cfg(feature = "deja")]
#[derive(Clone, Debug)]
pub struct RequestRecordingFacts {
    /// Correlation/request identifier used as the OpenFeature targeting key.
    pub request_id: String,
    /// HTTP method observed at ingress.
    pub method: String,
    /// HTTP path with callback tokens hidden, or "/unmatched".
    pub path: String,
}

#[cfg(feature = "deja")]
fn instrument_http_incoming<F>(
    future: F,
    request_facts: &RequestRecordingFacts,
) -> impl Future<Output = F::Output>
where
    F: Future,
{
    future.instrument(tracing::info_span!(
        "deja::http_incoming",
        method = %request_facts.method,
        path = %request_facts.path,
        request_id = %request_facts.request_id,
    ))
}

/// Future returned by a Deja request recording sampler.
#[cfg(feature = "deja")]
pub type RequestRecordingSamplerFuture<'a> = Pin<Box<dyn Future<Output = bool> + Send + 'a>>;

/// Resolves whether a Deja record-mode request should allocate recording events.
#[cfg(feature = "deja")]
pub trait RequestRecordingSampler: Send + Sync {
    /// Return `true` to record this request, or `false` to sample it out.
    fn should_record(&self, facts: RequestRecordingFacts) -> RequestRecordingSamplerFuture<'_>;
}

#[cfg(feature = "deja")]
impl fmt::Debug for RequestIdentifier {
    fn fmt(&self, formatter: &mut Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("RequestIdentifier")
            .field("header_name", &self.header_name)
            .field("use_incoming_id", &self.use_incoming_id)
            .finish_non_exhaustive()
    }
}

#[cfg(feature = "deja")]
impl<S> fmt::Debug for RequestIdMiddleware<S> {
    fn fmt(&self, formatter: &mut Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("RequestIdMiddleware")
            .field("header_name", &self.header_name)
            .field("use_incoming_id", &self.use_incoming_id)
            .finish_non_exhaustive()
    }
}

/// The middleware implementation that processes requests.
#[cfg_attr(not(feature = "deja"), derive(Debug))]
pub struct RequestIdMiddleware<S> {
    #[cfg(feature = "deja")]
    service: Arc<S>,
    #[cfg(not(feature = "deja"))]
    service: S,
    header_name: HeaderName,
    use_incoming_id: IdReuse,
    #[cfg(feature = "deja")]
    recording_sampler: Option<Arc<dyn RequestRecordingSampler>>,
}

impl Display for RequestId {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.as_str())
    }
}

impl FromStr for RequestId {
    type Err = error_stack::Report<RequestIdError>;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        if s.is_empty() {
            Err(report!(RequestIdError::InvalidHeaderValue {
                value: s.to_string(),
            }))
        } else {
            Ok(Self(s.into()))
        }
    }
}

impl TryFrom<HeaderValue> for RequestId {
    type Error = error_stack::Report<RequestIdError>;

    fn try_from(value: HeaderValue) -> Result<Self, Self::Error> {
        let s = value
            .to_str()
            .change_context(RequestIdError::InvalidHeaderValue {
                value: format!("{:?}", value),
            })?;
        Self::from_str(s)
    }
}

impl From<RequestId> for String {
    fn from(request_id: RequestId) -> Self {
        request_id.0.to_string()
    }
}

impl TryFrom<String> for RequestId {
    type Error = error_stack::Report<RequestIdError>;

    fn try_from(s: String) -> Result<Self, Self::Error> {
        Self::from_str(s.as_str())
    }
}

impl TryFrom<&str> for RequestId {
    type Error = error_stack::Report<RequestIdError>;

    fn try_from(s: &str) -> Result<Self, Self::Error> {
        Self::from_str(s)
    }
}

impl RequestId {
    /// Generate a new request ID using UUID v7.
    #[cfg_attr(feature = "deja", track_caller)]
    pub fn new_generated() -> Self {
        Self(generate_uuid_v7().into())
    }

    /// Extract request ID from ServiceRequest header or generate UUID v7.
    ///
    /// This is the core logic: try to extract from the specified header,
    /// if not possible or not desired, generate a new UUID v7.
    #[cfg_attr(feature = "deja", track_caller)]
    pub fn extract_or_generate(
        request: &ServiceRequest,
        header_name: &HeaderName,
        use_incoming_id: IdReuse,
    ) -> Self {
        let request_id_string = match use_incoming_id {
            IdReuse::UseIncoming => {
                // Try to extract from incoming header
                if let Some(existing_header) = request.headers().get(header_name) {
                    Self::try_from(existing_header.clone())
                        .map(|id| id.0.to_string())
                        .unwrap_or_else(|e| {
                            tracing::warn!(
                                error = %e,
                                "Invalid request ID header, generating new UUID v7"
                            );
                            generate_uuid_v7()
                        })
                } else {
                    // No header found, generate new UUID v7
                    generate_uuid_v7()
                }
            }
            IdReuse::IgnoreIncoming => {
                // Always generate new UUID v7
                generate_uuid_v7()
            }
        };

        Self(request_id_string.into())
    }

    /// Convert this request ID to a `HeaderValue`.
    pub fn to_header_value(&self) -> RequestIdResult<HeaderValue> {
        HeaderValue::from_str(&self.0).change_context(RequestIdError::InvalidHeaderValue {
            value: self.0.to_string(),
        })
    }

    /// Get a string representation of this request ID.
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl RequestIdentifier {
    /// Create a request ID middleware with a custom header name.
    ///
    /// # Examples
    ///
    /// ```rust
    /// use router_env::RequestIdentifier;
    ///
    /// // Use any custom header name for request ID extraction
    /// let middleware = RequestIdentifier::new("x-request-id");
    /// ```
    #[must_use]
    pub fn new(header_name: &str) -> Self {
        Self {
            header_name: header_name.to_string(),
            use_incoming_id: IdReuse::default(),
            #[cfg(feature = "deja")]
            recording_sampler: None,
        }
    }

    /// Configure how incoming request ID headers should be handled.
    ///
    /// # Examples
    ///
    /// ```rust
    /// use router_env::{RequestIdentifier, IdReuse};
    ///
    /// let middleware = RequestIdentifier::new("x-request-id")
    ///     .use_incoming_id(IdReuse::IgnoreIncoming);
    /// ```
    #[must_use]
    pub fn use_incoming_id(self, use_incoming_id: IdReuse) -> Self {
        Self {
            use_incoming_id,
            ..self
        }
    }

    /// Configure a Deja request recording sampler.
    ///
    /// The sampler is invoked only while the process-level Deja hook is in record
    /// mode, before the request enters the correlation scope and before any
    /// request body capture can occur.
    #[cfg(feature = "deja")]
    #[must_use]
    pub fn with_recording_sampler(
        self,
        recording_sampler: Arc<dyn RequestRecordingSampler>,
    ) -> Self {
        Self {
            recording_sampler: Some(recording_sampler),
            ..self
        }
    }

    /// Get the header name used for request ID extraction.
    ///
    /// # Examples
    ///
    /// ```rust
    /// use router_env::RequestIdentifier;
    ///
    /// let identifier = RequestIdentifier::new("x-request-id");
    /// assert_eq!(identifier.header_name(), "x-request-id");
    /// ```
    pub fn header_name(&self) -> &str {
        &self.header_name
    }

    /// Get the configured strategy for reusing incoming request IDs.
    ///
    /// # Examples
    ///
    /// ```rust
    /// use router_env::{IdReuse, RequestIdentifier};
    ///
    /// let identifier = RequestIdentifier::new("x-request-id")
    ///     .use_incoming_id(IdReuse::IgnoreIncoming);
    /// assert_eq!(identifier.id_reuse_strategy(), IdReuse::IgnoreIncoming);
    /// ```
    pub fn id_reuse_strategy(&self) -> IdReuse {
        self.use_incoming_id
    }
}

impl IdReuse {
    /// Reuse the existing request ID or create a new one based on the configured strategy.
    ///
    /// Returns the request ID and a flag indicating whether it was newly generated.
    ///
    /// # Examples
    ///
    /// ```rust
    /// use router_env::{IdReuse, RequestId};
    ///
    /// let existing = RequestId::new_generated();
    /// let (id, generated) = IdReuse::UseIncoming.get_or_create_request_id(Some(&existing));
    /// assert_eq!(id, existing);
    /// assert!(!generated);
    ///
    /// let (_id, generated) = IdReuse::IgnoreIncoming.get_or_create_request_id(None);
    /// assert!(generated);
    /// ```
    #[cfg_attr(feature = "deja", track_caller)]
    pub fn get_or_create_request_id(&self, existing: Option<&RequestId>) -> (RequestId, bool) {
        match self {
            Self::UseIncoming => existing
                .cloned()
                .map(|id| (id, false))
                .unwrap_or_else(|| (RequestId::new_generated(), true)),
            Self::IgnoreIncoming => (RequestId::new_generated(), true),
        }
    }
}

// ---------------------------------------------------------------------------
// Transform / Service — note that when deja is compiled in the response body
// type can capture bytes and emit the finalizer sentinel at stream EOF.
// ---------------------------------------------------------------------------

#[cfg(feature = "deja")]
impl<S, B> Transform<S, ServiceRequest> for RequestIdentifier
where
    S: Service<ServiceRequest, Response = ServiceResponse<B>, Error = ActixError> + 'static,
    S::Future: 'static,
    B: actix_web::body::MessageBody + 'static,
{
    type Response =
        ServiceResponse<EitherBody<boundary::RecordingBody<B>, boundary::RecordingBody<B>>>;
    type Error = S::Error;
    type Transform = RequestIdMiddleware<S>;
    type InitError = ();
    type Future = Ready<Result<Self::Transform, Self::InitError>>;

    fn new_transform(&self, service: S) -> Self::Future {
        let header_name = HeaderName::from_str(&self.header_name).unwrap_or_else(|_| {
            tracing::error!(
                "Invalid header name '{}', using fallback 'x-request-id'",
                self.header_name
            );
            HeaderName::from_static("x-request-id")
        });

        ready(Ok(RequestIdMiddleware {
            service: Arc::new(service),
            header_name,
            use_incoming_id: self.use_incoming_id,
            recording_sampler: self.recording_sampler.clone(),
        }))
    }
}

#[cfg(not(feature = "deja"))]
impl<S, B> Transform<S, ServiceRequest> for RequestIdentifier
where
    S: Service<ServiceRequest, Response = ServiceResponse<B>, Error = ActixError>,
    S::Future: 'static,
    B: 'static,
{
    type Response = S::Response;
    type Error = S::Error;
    type Transform = RequestIdMiddleware<S>;
    type InitError = ();
    type Future = Ready<Result<Self::Transform, Self::InitError>>;

    fn new_transform(&self, service: S) -> Self::Future {
        let header_name = HeaderName::from_str(&self.header_name).unwrap_or_else(|_| {
            tracing::error!(
                "Invalid header name '{}', using fallback 'x-request-id'",
                self.header_name
            );
            HeaderName::from_static("x-request-id")
        });

        ready(Ok(RequestIdMiddleware {
            service,
            header_name,
            use_incoming_id: self.use_incoming_id,
        }))
    }
}

/// RAII guard for the per-request recording decision. Clearing the
/// `RECORD_DECISIONS` entry on drop (rather than with a straight-line call after
/// the handler) means a cancelled or panicking record-mode request — whose
/// future is dropped mid-flight, skipping the trailing clear — cannot leak a
/// registry entry forever.
#[cfg(feature = "deja")]
struct RecordingDecisionGuard(String);

#[cfg(feature = "deja")]
impl Drop for RecordingDecisionGuard {
    fn drop(&mut self) {
        deja::clear_recording_decision(&self.0);
    }
}

#[allow(clippy::type_complexity)]
#[cfg(feature = "deja")]
impl<S, B> Service<ServiceRequest> for RequestIdMiddleware<S>
where
    S: Service<ServiceRequest, Response = ServiceResponse<B>, Error = ActixError> + 'static,
    S::Future: 'static,
    B: actix_web::body::MessageBody + 'static,
{
    type Response =
        ServiceResponse<EitherBody<boundary::RecordingBody<B>, boundary::RecordingBody<B>>>;
    type Error = S::Error;
    type Future = Pin<Box<dyn Future<Output = Result<Self::Response, Self::Error>>>>;

    fn poll_ready(&self, ctx: &mut Context<'_>) -> Poll<Result<(), Self::Error>> {
        self.service.poll_ready(ctx)
    }

    fn call(&self, request: ServiceRequest) -> Self::Future {
        let service = Arc::clone(&self.service);
        let header_name = self.header_name.clone();

        let incoming_request_id = request.headers().get(&header_name).cloned();
        let request_id =
            RequestId::extract_or_generate(&request, &header_name, self.use_incoming_id);
        let header_value = request_id.to_header_value().unwrap_or_else(|e| {
            tracing::error!(
                error = %e,
                request_id = %request_id,
                "Failed to convert request ID to header value"
            );
            HeaderValue::from_static("invalid-request-id")
        });
        request.extensions_mut().insert(request_id.clone());

        let request_facts = RequestRecordingFacts {
            request_id: request_id.to_string(),
            method: request.method().as_str().to_owned(),
            path: crate::request_path::path_for_telemetry(request.request()).into_owned(),
        };
        let recording_sampler = self.recording_sampler.clone();

        Box::pin(async move {
            if let Some(upstream_request_id) = incoming_request_id {
                tracing::debug!(
                    ?upstream_request_id,
                    generated_request_id = %request_id,
                    "Received upstream request ID for correlation"
                );
            }

            let mut response: ServiceResponse<
                EitherBody<boundary::RecordingBody<B>, boundary::RecordingBody<B>>,
            > = if boundary::process_is_active() {
                // The guard clears the pushed decision on drop, covering the normal
                // return, the `?` early-return, AND a panic / cancellation of the
                // request future (any of which would otherwise skip a trailing clear
                // and leak the RECORD_DECISIONS entry).
                let mut _decision_guard: Option<RecordingDecisionGuard> = None;
                let should_record_http_incoming = if boundary::process_is_record_mode() {
                    let decision = match recording_sampler {
                        Some(sampler) => sampler.should_record(request_facts.clone()).await,
                        // No sampler attached means no policy to consult:
                        // record nothing, and warn once — this is a wiring
                        // defect, not a per-request condition.
                        None => {
                            static MISSING_SAMPLER: std::sync::Once = std::sync::Once::new();
                            MISSING_SAMPLER.call_once(|| {
                                tracing::warn!(
                                    "Deja is in record mode but no recording sampler is attached; \
                                     skipping every request. Expect an empty tape until a sampler \
                                     is wired into the application builder."
                                );
                            });
                            false
                        }
                    };
                    deja::set_recording_decision(request_id.to_string(), decision);
                    _decision_guard = Some(RecordingDecisionGuard(request_id.to_string()));
                    decision
                } else {
                    false
                };

                if should_record_http_incoming {
                    let (request, incoming_record) =
                        boundary::capture_incoming_request(request, request_id.as_str()).await;
                    let fut = service.call(request);
                    // Correlation rides the shared ingress span, which stamps
                    // `request_id` for DejaCorrelationLayer.
                    let recorded_result = instrument_http_incoming(
                        boundary::recorded_incoming(fut, incoming_record),
                        &request_facts,
                    )
                    .await;
                    let recorded = recorded_result?;
                    recorded.map_body(|_head, body| EitherBody::left(body))
                } else {
                    // Correlation rides the shared ingress span via DejaCorrelationLayer.
                    //
                    // A Substitute boundary's fail-stop is a panic, and actix
                    // has no per-request `catch_unwind` — uncontained it kills
                    // the connection with no response. Catch only deja's own
                    // fail-stop and turn it into a 5xx carrying its message;
                    // any other panic is re-raised, and outside replay the
                    // wrapper is a pure passthrough.
                    let response_result = match instrument_http_incoming(
                        deja::catch_fail_stop_async(service.call(request)),
                        &request_facts,
                    )
                    .await
                    {
                        Ok(result) => result,
                        Err(fail_stop) => Err(actix_web::error::ErrorInternalServerError(
                            fail_stop.into_message(),
                        )),
                    };
                    let response = response_result?;
                    response.map_body(|_head, body| {
                        EitherBody::right(boundary::RecordingBody::passthrough(body))
                    })
                }
            } else {
                let resp = service.call(request).await?;
                resp.map_body(|_head, body| {
                    EitherBody::right(boundary::RecordingBody::passthrough(body))
                })
            };

            response.headers_mut().insert(header_name, header_value);
            Ok(response)
        })
    }
}

#[allow(clippy::type_complexity)]
#[cfg(not(feature = "deja"))]
impl<S, B> Service<ServiceRequest> for RequestIdMiddleware<S>
where
    S: Service<ServiceRequest, Response = ServiceResponse<B>, Error = ActixError>,
    S::Future: 'static,
    B: 'static,
{
    type Response = S::Response;
    type Error = S::Error;
    type Future = Pin<Box<dyn Future<Output = Result<Self::Response, Self::Error>>>>;

    fn poll_ready(&self, ctx: &mut Context<'_>) -> Poll<Result<(), Self::Error>> {
        self.service.poll_ready(ctx)
    }

    fn call(&self, request: ServiceRequest) -> Self::Future {
        let header_name = self.header_name.clone();

        // Capture incoming request ID for logging
        let incoming_request_id = request.headers().get(&header_name).cloned();

        // Extract request ID from header or generate new UUID v7
        let request_id =
            RequestId::extract_or_generate(&request, &header_name, self.use_incoming_id);

        // Create header value for response
        let header_value = request_id.to_header_value().unwrap_or_else(|e| {
            tracing::error!(
                error = %e,
                request_id = %request_id,
                "Failed to convert request ID to header value"
            );
            HeaderValue::from_static("invalid-request-id")
        });

        // Store request ID for extraction in handlers
        request.extensions_mut().insert(request_id.clone());

        let fut = self.service.call(request);

        Box::pin(async move {
            // Log incoming request IDs for correlation
            if let Some(upstream_request_id) = incoming_request_id {
                tracing::debug!(
                    ?upstream_request_id,
                    generated_request_id = %request_id,
                    "Received upstream request ID for correlation"
                );
            }

            let mut response = fut.await?;

            // Add request ID to response headers
            response.headers_mut().insert(header_name, header_value);

            Ok(response)
        })
    }
}

impl FromRequest for RequestId {
    type Error = RequestIdError;
    type Future = Ready<Result<Self, Self::Error>>;

    fn from_request(req: &HttpRequest, _: &mut Payload) -> Self::Future {
        ready(
            req.extensions()
                .get::<Self>()
                .cloned()
                .ok_or(RequestIdError::NoAssociatedId),
        )
    }
}

#[cfg(test)]
mod tests;
