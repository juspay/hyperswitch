use common_utils::{
    consts,
    errors::CustomResult,
    outbound_url::HostMatcher,
    request::{EgressScope, Request},
};
use hyperswitch_interfaces::{errors::HttpClientError, types::Proxy};
use quick_xml::{
    events::{BytesDecl, BytesText, Event},
    Writer,
};
use request::{HeaderExt, RequestBuilderExt};
use reqwest::ResponseBuilderExt;
use router_env::{instrument, logger};
/// client module
pub mod client;
/// metrics module
pub mod metrics;
/// outbound_destination module
pub mod outbound_destination;
/// request module
pub mod request;

/// Boundary capture/replay for the outgoing HTTP client.
///
/// Public so the tape-conformance gate can reconstruct a recorded response
/// through the SAME codec replay runs, rather than reimplementing what that
/// codec accepts — a second copy of the rule is free to drift from the one that
/// actually decides whether a worker lives.
#[cfg(feature = "deja")]
pub mod boundary;

use std::{error::Error, sync::OnceLock, time::Duration};

pub use common_utils::request::{ContentType, Method, RequestBuilder};
use common_utils::request::{RequestContent, XmlConfig};
use error_stack::ResultExt;

/// The header that lets a server recognise a re-sent request.
const IDEMPOTENCY_KEY_HEADER: &str = "Idempotency-Key";

/// The `error.code` a server sends with HTTP 409 when a request arrives while an earlier request
/// with the same `Idempotency-Key` is still being processed.
const IDEMPOTENCY_KEY_IN_USE: &str = "idempotency_key_in_use";

/// How long to wait before each re-send of a request that was answered with
/// [`IDEMPOTENCY_KEY_IN_USE`]. The number of entries is the maximum number of re-sends.
const IDEMPOTENCY_KEY_IN_USE_RETRY_DELAYS: [Duration; 3] = [
    Duration::from_millis(500),
    Duration::from_millis(1000),
    Duration::from_millis(2000),
];

#[allow(missing_docs)]
#[instrument(skip_all)]
pub fn serialize_to_xml_bytes<T: serde::Serialize>(
    item: &T,
    config: Option<XmlConfig>,
) -> Result<Vec<u8>, error_stack::Report<HttpClientError>> {
    let mut xml_bytes = Vec::new();
    let mut writer = Writer::new(std::io::Cursor::new(&mut xml_bytes));

    if let Some(xml_config) = config {
        let xml_version = xml_config.xml_version;
        let xml_encoding = xml_config.xml_encoding.as_deref();
        let xml_standalone = xml_config.xml_standalone.as_deref();
        let xml_doc_type = xml_config.xml_doc_type.as_deref();

        writer
            .write_event(Event::Decl(BytesDecl::new(
                xml_version.as_str(),
                xml_encoding,
                xml_standalone,
            )))
            .change_context(HttpClientError::BodySerializationFailed)
            .attach_printable("Failed to write XML declaration")?;

        if let Some(xml_doc_type_data) = xml_doc_type {
            writer
                .write_event(Event::DocType(BytesText::from_escaped(xml_doc_type_data)))
                .change_context(HttpClientError::BodySerializationFailed)
                .attach_printable("Failed to write XML DOCTYPE declaration")?;
        }
    }

    let xml_body = quick_xml::se::to_string(item)
        .change_context(HttpClientError::BodySerializationFailed)
        .attach_printable("Failed to serialize XML body")?;

    writer
        .write_event(Event::Text(BytesText::from_escaped(xml_body)))
        .change_context(HttpClientError::BodySerializationFailed)
        .attach_printable("Failed to write XML body text")?;

    Ok(xml_bytes)
}

#[allow(missing_docs)]
#[cfg_attr(
    feature = "deja",
    deja::http(outgoing,
        component = "external_services::http_client",
        operation = "send_request",
        correlation = boundary::request_id(&request),
        // The deja handoff: expose the Secret-wrapped payload so the tape
        // records full fidelity (Secret only redacts Debug/log output).
        args = hyperswitch_masking::ExposeInterface::expose(boundary::request_args(&request, option_timeout_secs)),
        // Rebuild the recorded reqwest::Response (status+headers+body) so the
        // outgoing call (e.g. Stripe) is served from the lookup table with no
        // network. A recorded value this build cannot reconstruct fail-stops the
        // request; it is not a silent fallback to a live call.
        owned_codec = boundary::HttpResponseCodec,
        // A miss answers as a send failure: nobody answered, and a fabricated status
        // could report a payment outcome that never happened. The url comes from the
        // recorded args because the real call moves `request`.
        on_miss = Err(HttpClientError::RequestNotSent(
            format!(
                "deja: no recorded response for this outbound call (url {}, occurrence {})",
                __deja_miss
                    .args
                    .get("url")
                    .and_then(serde_json::Value::as_str)
                    .unwrap_or("unknown"),
                __deja_miss.occurrence,
            ),
        )
        .into()),
    )
)]
#[instrument(skip_all)]
pub async fn send_request(
    client_proxy: &Proxy,
    request: Request,
    option_timeout_secs: Option<u64>,
) -> CustomResult<reqwest::Response, HttpClientError> {
    logger::info!(method=?request.method, headers=?request.headers, payload=?request.body, ?request);

    let url = url::Url::parse(&request.url).change_context(HttpClientError::UrlParsingFailed)?;

    let egress_scope = effective_egress_scope(request.egress_scope, &url, client_proxy);
    ensure_destination_allowed(egress_scope, &url)?;

    let client = client::create_scoped_client(
        client_proxy,
        egress_scope,
        request.certificate,
        request.certificate_key,
        request.ca_certificate,
    )?;

    let headers = request.headers.construct_header_map()?;
    let metrics_tag = router_env::metric_attributes!((
        consts::METRICS_HOST_TAG_NAME,
        url.host_str().unwrap_or_default().to_owned()
    ));

    let request_builder = {
        match request.method {
            Method::Get => client.get(url),
            Method::Post => {
                let client = client.post(url);
                match request.body {
                    Some(RequestContent::Json(payload)) => client.json(&payload),
                    Some(RequestContent::FormData((form, _))) => client.multipart(form),
                    Some(RequestContent::FormUrlEncoded(payload)) => client.form(&payload),
                    Some(RequestContent::Xml(payload, config)) => {
                        let body = serialize_to_xml_bytes(&payload, config)?;
                        client.body(body).header("Content-Type", "application/xml")
                    }
                    Some(RequestContent::RawBytes(payload)) => client.body(payload),
                    None => client,
                }
            }
            Method::Put => {
                let client = client.put(url);
                match request.body {
                    Some(RequestContent::Json(payload)) => client.json(&payload),
                    Some(RequestContent::FormData((form, _))) => client.multipart(form),
                    Some(RequestContent::FormUrlEncoded(payload)) => client.form(&payload),
                    Some(RequestContent::Xml(payload, config)) => {
                        let body = serialize_to_xml_bytes(&payload, config)?;
                        client.body(body).header("Content-Type", "application/xml")
                    }
                    Some(RequestContent::RawBytes(payload)) => client.body(payload),
                    None => client,
                }
            }
            Method::Patch => {
                let client = client.patch(url);
                match request.body {
                    Some(RequestContent::Json(payload)) => client.json(&payload),
                    Some(RequestContent::FormData((form, _))) => client.multipart(form),
                    Some(RequestContent::FormUrlEncoded(payload)) => client.form(&payload),
                    Some(RequestContent::Xml(payload, config)) => {
                        let body = serialize_to_xml_bytes(&payload, config)?;
                        client.body(body).header("Content-Type", "application/xml")
                    }
                    Some(RequestContent::RawBytes(payload)) => client.body(payload),
                    None => client,
                }
            }
            Method::Delete => client.delete(url),
        }
    };

    let request = match request.query_params.as_ref() {
        Some(params) => request_builder.query(params),
        None => request_builder,
    };

    let has_idempotency_key = headers.contains_key(IDEMPOTENCY_KEY_HEADER);

    let request = request.add_headers(headers).timeout(Duration::from_secs(
        option_timeout_secs.unwrap_or(consts::REQUEST_TIME_OUT),
    ));

    // Retain the typed cause so callers can distinguish transport errors from
    // request-construction errors within RequestNotSent, including on retries.
    let map_request_error =
        |error: reqwest::Error| {
            let context = outbound_destination::find_destination_not_allowed(&error)
                .unwrap_or_else(|| match &error {
                    error if error.is_timeout() => {
                        metrics::REQUEST_BUILD_FAILURE.add(1, metrics_tag);
                        HttpClientError::RequestTimeoutReceived
                    }
                    error if is_connection_closed_before_message_could_complete(error) => {
                        metrics::REQUEST_BUILD_FAILURE.add(1, metrics_tag);
                        HttpClientError::ConnectionClosedIncompleteMessage
                    }
                    _ => HttpClientError::RequestNotSent(error.to_string()),
                });
            error_stack::Report::new(error).change_context(context)
        };

    // Kept so that the same request, with the same key, can be sent again if the key is in use.
    let key_in_use_retry_request = has_idempotency_key.then(|| request.try_clone()).flatten();

    // We cannot clone the request type, because it has Form trait which is not cloneable. So we are cloning the request builder here.
    let cloned_send_request = request.try_clone().map(|cloned_request| async {
        cloned_request
            .send()
            .await
            .map_err(map_request_error)
            .attach_printable("Unable to send request to connector")
    });

    let send_request = async {
        request
            .send()
            .await
            .map_err(map_request_error)
            .attach_printable("Unable to send request to connector")
    };

    let response = common_utils::metrics::utils::record_operation_time(
        send_request,
        &metrics::EXTERNAL_REQUEST_TIME,
        metrics_tag,
    )
    .await;
    // Retry once if the response is connection closed.
    //
    // This is just due to the racy nature of networking.
    // hyper has a connection pool of idle connections, and it selected one to send your request.
    // Most of the time, hyper will receive the server’s FIN and drop the dead connection from its pool.
    // But occasionally, a connection will be selected from the pool
    // and written to at the same time the server is deciding to close the connection.
    // Since hyper already wrote some of the request,
    // it can’t really retry it automatically on a new connection, since the server may have acted already
    let response = match response {
        Err(error)
            if error.current_context() == &HttpClientError::ConnectionClosedIncompleteMessage =>
        {
            metrics::AUTO_RETRY_CONNECTION_CLOSED.add(1, metrics_tag);
            match cloned_send_request {
                Some(cloned_request) => {
                    logger::info!(
                        "Retrying request due to connection closed before message could complete"
                    );
                    common_utils::metrics::utils::record_operation_time(
                        cloned_request,
                        &metrics::EXTERNAL_REQUEST_TIME,
                        metrics_tag,
                    )
                    .await
                }
                None => {
                    logger::info!("Retrying request due to connection closed before message could complete failed as request is not cloneable");
                    Err(error)
                }
            }
        }
        response => response,
    };

    let Some(retry_request) = key_in_use_retry_request else {
        return response;
    };

    // Send the request again if its idempotency key is in use.
    //
    // This happens when the retry above reaches the server while the first copy is still being
    // processed. The first copy may still succeed, so the 409 is not the outcome of the operation.
    // Once the first copy is done, a request with the same key is answered with its saved result.
    let mut response = response?;
    for delay in IDEMPOTENCY_KEY_IN_USE_RETRY_DELAYS {
        let (received_response, is_key_in_use) = check_idempotency_key_in_use(response).await?;
        response = received_response;

        if !is_key_in_use {
            break;
        }
        let Some(cloned_request) = retry_request.try_clone() else {
            break;
        };

        metrics::AUTO_RETRY_IDEMPOTENCY_KEY_IN_USE.add(1, metrics_tag);
        logger::info!(?delay, "Retrying request due to idempotency key in use");
        tokio::time::sleep(delay).await;

        response = common_utils::metrics::utils::record_operation_time(
            async {
                cloned_request
                    .send()
                    .await
                    .map_err(map_request_error)
                    .attach_printable("Unable to send request to connector")
            },
            &metrics::EXTERNAL_REQUEST_TIME,
            metrics_tag,
        )
        .await?;
    }

    Ok(response)
}

/// Whether the server refused the request because its idempotency key is in use: HTTP 409 with
/// `error.code` set to [`IDEMPOTENCY_KEY_IN_USE`].
///
/// The body of a 409 has to be read to find out, so the response is rebuilt and handed back for the
/// caller to read as usual. Any other response is handed back untouched.
async fn check_idempotency_key_in_use(
    response: reqwest::Response,
) -> CustomResult<(reqwest::Response, bool), HttpClientError> {
    if response.status() != http::StatusCode::CONFLICT {
        return Ok((response, false));
    }

    let builder = http::Response::builder()
        .status(response.status())
        .version(response.version())
        .url(response.url().clone());
    let headers = response.headers().clone();
    let body = response
        .bytes()
        .await
        .change_context(HttpClientError::ResponseDecodingFailed)
        .attach_printable("Failed to read the body of a 409 response")?;

    let is_key_in_use = serde_json::from_slice::<serde_json::Value>(&body).is_ok_and(|body| {
        body.pointer("/error/code")
            .and_then(serde_json::Value::as_str)
            == Some(IDEMPOTENCY_KEY_IN_USE)
    });

    let mut response = builder
        .body(reqwest::Body::from(body))
        .change_context(HttpClientError::ResponseDecodingFailed)
        .attach_printable("Failed to rebuild a 409 response")?;
    *response.headers_mut() = headers;

    Ok((reqwest::Response::from(response), is_key_in_use))
}

static BYPASS_PROXY_HOSTS: OnceLock<HostMatcher> = OnceLock::new();

fn effective_egress_scope(
    declared_scope: EgressScope,
    url: &url::Url,
    client_proxy: &Proxy,
) -> EgressScope {
    let targets_bypass_proxy_host = BYPASS_PROXY_HOSTS
        .get_or_init(|| HostMatcher::parse(client_proxy.bypass_proxy_hosts.as_deref()))
        .matches(url.host().as_ref());
    match declared_scope {
        EgressScope::Intranet => EgressScope::Intranet,
        EgressScope::Internet if targets_bypass_proxy_host => EgressScope::Intranet,
        EgressScope::Internet => EgressScope::Internet,
    }
}

fn ensure_destination_allowed(
    egress_scope: EgressScope,
    url: &url::Url,
) -> CustomResult<(), HttpClientError> {
    match egress_scope {
        EgressScope::Intranet => Ok(()),
        EgressScope::Internet => outbound_destination::ensure_public_url_host(url)
            .map_err(error_stack::Report::new)
            .attach_printable("Destination is an IP address that is not publicly routable"),
    }
}

fn is_connection_closed_before_message_could_complete(error: &reqwest::Error) -> bool {
    let mut source = error.source();
    while let Some(err) = source {
        if let Some(hyper_err) = err.downcast_ref::<hyper::Error>() {
            if hyper_err.is_incomplete_message() {
                return true;
            }
        }
        source = err.source();
    }
    false
}

#[cfg(test)]
mod idempotency_key_in_use_tests {
    #![allow(clippy::expect_used, clippy::indexing_slicing)]

    use std::{
        io::{BufRead, BufReader, Read, Write},
        net::TcpListener,
        sync::mpsc,
    };

    use super::*;

    const KEY: &str = "2f0c1d9e-9d0f-4d0b-8a55-0c8f7d9b1c11";
    const KEY_IN_USE: &str =
        r#"{"error":{"code":"idempotency_key_in_use","type":"idempotency_error"}}"#;
    const LOCK_TIMEOUT: &str =
        r#"{"error":{"code":"lock_timeout","type":"invalid_request_error"}}"#;
    const SUCCEEDED: &str = r#"{"id":"pi_1","status":"succeeded"}"#;

    /// What the server does with one request.
    enum Reply {
        /// Reads the request, then closes the connection without an answer.
        Close,
        Answer(u16, &'static str),
    }

    /// The idempotency key and the body of a request, as the server received them.
    #[derive(Debug, PartialEq)]
    struct Received {
        key: Option<String>,
        body: String,
    }

    /// Serves `replies` in order, one per connection, and reports each request received.
    /// A request beyond the last reply is reported too, and its connection is closed.
    fn serve(replies: Vec<Reply>) -> (String, mpsc::Receiver<Received>) {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
        let url = format!("http://{}/v1/refunds", listener.local_addr().expect("addr"));
        let (sender, receiver) = mpsc::channel();

        std::thread::spawn(move || {
            let mut replies = replies.into_iter();
            for stream in listener.incoming() {
                let mut reader = BufReader::new(stream.expect("accept"));
                let (mut key, mut length) = (None, 0);
                loop {
                    let mut line = String::new();
                    reader.read_line(&mut line).expect("read the head");
                    let Some((name, value)) = line.trim_end().split_once(": ") else {
                        if line.trim_end().is_empty() {
                            break;
                        }
                        continue;
                    };
                    if name.eq_ignore_ascii_case(IDEMPOTENCY_KEY_HEADER) {
                        key = Some(value.to_owned());
                    } else if name.eq_ignore_ascii_case("content-length") {
                        length = value.parse().expect("content-length");
                    }
                }
                let mut body = vec![0; length];
                reader.read_exact(&mut body).expect("read the body");
                let body = String::from_utf8(body).expect("utf-8 body");
                if sender.send(Received { key, body }).is_err() {
                    break;
                }

                if let Some(Reply::Answer(status, body)) = replies.next() {
                    let _ = reader.get_mut().write_all(
                        format!(
                            "HTTP/1.1 {status} Reply\r\ncontent-type: application/json\r\n\
                             request-id: req_1\r\ncontent-length: {}\r\n\
                             connection: close\r\n\r\n{body}",
                            body.len(),
                        )
                        .as_bytes(),
                    );
                }
            }
        });
        (url, receiver)
    }

    /// Sends one request to a server that gives `replies`. Returns the response and every request
    /// the server received.
    async fn send(key: Option<&str>, replies: Vec<Reply>) -> (reqwest::Response, Vec<Received>) {
        let (url, received) = serve(replies);
        let mut builder = RequestBuilder::new()
            .method(Method::Post)
            .url(&url)
            .set_body(RequestContent::RawBytes(b"amount=100".to_vec()));
        if let Some(key) = key {
            builder = builder.header(IDEMPOTENCY_KEY_HEADER, key);
        }
        let mut request = builder.build();
        // The server listens on a loopback address.
        request.egress_scope = EgressScope::Intranet;

        let response = send_request(&Proxy::default(), request, None)
            .await
            .expect("a response");
        (response, received.try_iter().collect())
    }

    /// `count` identical requests, each carrying the key.
    fn copies(count: usize) -> Vec<Received> {
        (0..count)
            .map(|_| Received {
                key: Some(KEY.to_owned()),
                body: "amount=100".to_owned(),
            })
            .collect()
    }

    #[tokio::test]
    async fn a_key_in_use_after_a_closed_connection_ends_with_the_first_result() {
        let (response, received) = send(
            Some(KEY),
            vec![
                Reply::Close,
                Reply::Answer(409, KEY_IN_USE),
                Reply::Answer(200, SUCCEEDED),
            ],
        )
        .await;

        assert_eq!(response.status(), 200);
        assert_eq!(response.text().await.expect("body"), SUCCEEDED);
        assert_eq!(received, copies(3));
    }

    #[tokio::test]
    async fn a_409_with_another_code_is_not_sent_again() {
        let (response, received) = send(Some(KEY), vec![Reply::Answer(409, LOCK_TIMEOUT)]).await;

        assert_eq!(response.status(), 409);
        assert_eq!(response.headers()["request-id"], "req_1");
        assert_eq!(response.url().path(), "/v1/refunds");
        assert_eq!(response.text().await.expect("body"), LOCK_TIMEOUT);
        assert_eq!(received, copies(1));
    }

    #[tokio::test]
    async fn a_409_without_a_json_body_is_not_sent_again() {
        let (response, received) = send(Some(KEY), vec![Reply::Answer(409, "conflict")]).await;

        assert_eq!(response.status(), 409);
        assert_eq!(response.text().await.expect("body"), "conflict");
        assert_eq!(received, copies(1));
    }

    #[tokio::test]
    async fn the_code_with_another_status_is_not_sent_again() {
        let (response, received) = send(Some(KEY), vec![Reply::Answer(400, KEY_IN_USE)]).await;

        assert_eq!(response.status(), 400);
        assert_eq!(response.text().await.expect("body"), KEY_IN_USE);
        assert_eq!(received, copies(1));
    }

    #[tokio::test]
    async fn a_request_without_a_key_is_not_sent_again() {
        let (response, received) = send(None, vec![Reply::Answer(409, KEY_IN_USE)]).await;

        assert_eq!(response.status(), 409);
        assert_eq!(response.text().await.expect("body"), KEY_IN_USE);
        assert_eq!(received.len(), 1);
        assert_eq!(received[0].key, None);
    }

    #[tokio::test]
    async fn a_key_that_stays_in_use_returns_the_409_after_the_last_retry() {
        let sends = 1 + IDEMPOTENCY_KEY_IN_USE_RETRY_DELAYS.len();
        let replies = (0..sends + 1)
            .map(|_| Reply::Answer(409, KEY_IN_USE))
            .collect();
        let (response, received) = send(Some(KEY), replies).await;

        assert_eq!(response.status(), 409);
        assert_eq!(response.text().await.expect("body"), KEY_IN_USE);
        assert_eq!(received, copies(sends));
    }
}
