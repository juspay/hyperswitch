pub mod cloudwatch;
pub mod loki;

use std::collections::{BTreeMap, HashMap};

use common_utils::{
    date_time::convert_to_pdt,
    request::{Method, RequestBuilder, RequestContent},
};
use error_stack::{report, Report, ResultExt};
use hyperswitch_interfaces::{errors::HttpClientError, types::Proxy};
use hyperswitch_masking::{Mask as _, PeekInterface, Secret};
use reqwest::StatusCode;
use serde::{Deserialize, Serialize};
use time::{OffsetDateTime, PrimitiveDateTime};
use url::Url;

use crate::{
    domain::metrics::{MetricPoint, MetricRange, MetricSeries},
    errors::metrics::{MetricsError, MetricsResult},
};

const QUERY_PATH: &str = "/api/ds/query";
const QUERY_TIMEOUT_SECONDS: u64 = 10;
const QUERY_REF_ID: &str = "A";
const REDACTED: &str = "[REDACTED]";

#[derive(Debug, Clone, Default, Deserialize)]
pub struct GrafanaConfig {
    pub base_url: Option<Url>,
    pub api_token: Secret<String>,
}

#[derive(Debug, Clone)]
pub struct GrafanaClient {
    config: GrafanaConfig,
    proxy: Proxy,
}

impl GrafanaClient {
    pub fn new(config: GrafanaConfig, proxy: Proxy) -> Self {
        Self { config, proxy }
    }

    async fn query<Q>(&self, query: Q, range: MetricRange) -> MetricsResult<Vec<MetricSeries>>
    where
        Q: Serialize + std::fmt::Debug + Send + 'static,
    {
        let (status, body) = self.post(QueryRequest::new(query, range)).await?;
        let response = QueryResponse::parse(&body, status)?;
        let frames = response.frames(status, self.config.api_token.peek())?;
        frames.into_iter().map(Frame::into_series).collect()
    }

    async fn post<Q>(&self, request: QueryRequest<Q>) -> MetricsResult<(StatusCode, String)>
    where
        Q: Serialize + std::fmt::Debug + Send + 'static,
    {
        let base_url = self
            .config
            .base_url
            .as_ref()
            .ok_or_else(|| report!(MetricsError::MissingGrafanaBaseUrl))?;
        let url = format!("{}{QUERY_PATH}", base_url.as_str().trim_end_matches('/'));
        let authorization = format!("Bearer {}", self.config.api_token.peek()).into_masked();
        let request = RequestBuilder::new()
            .method(Method::Post)
            .url(&url)
            .attach_default_headers()
            .headers(vec![(
                reqwest::header::AUTHORIZATION.to_string(),
                authorization,
            )])
            .set_body(RequestContent::Json(Box::new(request)))
            .build();
        let response = external_services::http_client::send_request(
            &self.proxy,
            request,
            Some(QUERY_TIMEOUT_SECONDS),
        )
        .await
        .map_err(|error| match error.current_context() {
            HttpClientError::RequestTimeoutReceived => {
                error.change_context(MetricsError::RequestTimedOut)
            }
            _ => error.change_context(MetricsError::RequestFailed),
        })?;
        let status = response.status();
        let body = response.text().await.map_err(|error| {
            let failure = if error.is_timeout() {
                MetricsError::RequestTimedOut
            } else {
                MetricsError::RequestFailed
            };
            Report::from(error).change_context(failure)
        })?;
        Ok((status, body))
    }

    /// Grafana's own `GET /api/health`: `200` when its web server answers and it can reach its
    /// database, `503` when it cannot. It needs no token, so it does not show whether ours works.
    pub async fn server_health(&self) -> MetricsResult<()> {
        let base_url = self
            .config
            .base_url
            .as_ref()
            .ok_or_else(|| report!(MetricsError::MissingGrafanaBaseUrl))?;
        let url = format!("{}/api/health", base_url.as_str().trim_end_matches('/'));
        let request = RequestBuilder::new()
            .method(Method::Get)
            .url(&url)
            .attach_default_headers()
            .build();
        let response = external_services::http_client::send_request(
            &self.proxy,
            request,
            Some(QUERY_TIMEOUT_SECONDS),
        )
        .await
        .map_err(|error| match error.current_context() {
            HttpClientError::RequestTimeoutReceived => {
                error.change_context(MetricsError::RequestTimedOut)
            }
            _ => error.change_context(MetricsError::RequestFailed),
        })?;
        match response.status() {
            status if status.is_success() => Ok(()),
            StatusCode::SERVICE_UNAVAILABLE => Err(report!(MetricsError::Unhealthy {
                reason: "Grafana cannot reach its own database".to_owned(),
            })),
            status => Err(report!(MetricsError::HttpStatus {
                status: status.as_u16(),
            })),
        }
    }

    /// Grafana's datasource test (`GET /api/datasources/uid/{uid}/health`, its "Save & test"
    /// button): Grafana runs the datasource's own check. CloudWatch calls `ListMetrics` and
    /// `DescribeLogGroups` with the datasource's AWS credentials; Loki runs `vector(1)+vector(1)`.
    /// It needs the same `datasources:query` permission as `/api/ds/query`, and answers `400` with
    /// a reason when the datasource is unhealthy.
    pub async fn test_datasource(&self, datasource_uid: &str) -> MetricsResult<()> {
        let base_url = self
            .config
            .base_url
            .as_ref()
            .ok_or_else(|| report!(MetricsError::MissingGrafanaBaseUrl))?;
        let url = format!(
            "{}/api/datasources/uid/{datasource_uid}/health",
            base_url.as_str().trim_end_matches('/')
        );
        let authorization = format!("Bearer {}", self.config.api_token.peek()).into_masked();
        let request = RequestBuilder::new()
            .method(Method::Get)
            .url(&url)
            .attach_default_headers()
            .headers(vec![(
                reqwest::header::AUTHORIZATION.to_string(),
                authorization,
            )])
            .build();
        let response = external_services::http_client::send_request(
            &self.proxy,
            request,
            Some(QUERY_TIMEOUT_SECONDS),
        )
        .await
        .map_err(|error| match error.current_context() {
            HttpClientError::RequestTimeoutReceived => {
                error.change_context(MetricsError::RequestTimedOut)
            }
            _ => error.change_context(MetricsError::RequestFailed),
        })?;
        match response.status() {
            status if status.is_success() => Ok(()),
            StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN => {
                Err(report!(MetricsError::Unauthorized))
            }
            StatusCode::BAD_REQUEST => {
                let reason = response
                    .text()
                    .await
                    .ok()
                    .and_then(|body| serde_json::from_str::<DatasourceHealth>(&body).ok())
                    .and_then(|health| health.message)
                    .unwrap_or_else(|| "Grafana gave no reason".to_owned());
                let api_token = self.config.api_token.peek();
                let reason = if api_token.is_empty() {
                    reason
                } else {
                    reason.replace(api_token.as_str(), REDACTED)
                };
                Err(report!(MetricsError::Unhealthy { reason }))
            }
            status => Err(report!(MetricsError::HttpStatus {
                status: status.as_u16(),
            })),
        }
    }
}

#[derive(Debug, Deserialize)]
struct DatasourceHealth {
    message: Option<String>,
}

#[derive(Debug, Serialize)]
struct QueryRequest<Q> {
    from: String,
    to: String,
    queries: [Q; 1],
}

impl<Q> QueryRequest<Q> {
    fn new(query: Q, range: MetricRange) -> Self {
        Self {
            from: epoch_millis(range.from),
            to: epoch_millis(range.to),
            queries: [query],
        }
    }
}

fn epoch_millis(timestamp: PrimitiveDateTime) -> String {
    (timestamp.assume_utc().unix_timestamp_nanos() / 1_000_000).to_string()
}

#[derive(Debug, Serialize)]
struct Datasource {
    #[serde(rename = "type")]
    kind: &'static str,
    uid: String,
}

#[derive(Debug, Deserialize)]
struct QueryResponse {
    results: Option<HashMap<String, QueryResult>>,
}

#[derive(Debug, Deserialize)]
struct QueryResult {
    frames: Option<Vec<Frame>>,
    error: Option<String>,
}

impl QueryResponse {
    fn parse(body: &str, status: StatusCode) -> MetricsResult<Self> {
        serde_json::from_str::<Self>(body).map_err(|_| match status {
            StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN => {
                report!(MetricsError::Unauthorized)
            }
            status if !status.is_success() => report!(MetricsError::HttpStatus {
                status: status.as_u16(),
            }),
            _ => report!(MetricsError::UnexpectedResponse),
        })
    }

    fn frames(self, status: StatusCode, api_token: &str) -> MetricsResult<Vec<Frame>> {
        let mut results = self.results.unwrap_or_default();
        let refusal = results.values().find_map(|result| result.error.as_deref());
        if let Some(reason) = refusal {
            // Grafana can echo the request's credential back in its error text.
            let reason = if api_token.is_empty() {
                reason.to_owned()
            } else {
                reason.replace(api_token, REDACTED)
            };
            return Err(report!(MetricsError::QueryRefused { reason }));
        }
        if matches!(status, StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN) {
            return Err(report!(MetricsError::Unauthorized));
        }
        if !status.is_success() {
            return Err(report!(MetricsError::HttpStatus {
                status: status.as_u16(),
            }));
        }
        let result = results
            .remove(QUERY_REF_ID)
            .ok_or(MetricsError::UnexpectedResponse)
            .attach_printable_lazy(|| format!("response is missing query result {QUERY_REF_ID}"))?;
        Ok(result.frames.unwrap_or_default())
    }
}

#[derive(Debug, Deserialize)]
struct Frame {
    schema: Option<FrameSchema>,
    data: Option<FrameData>,
}

#[derive(Debug, Deserialize)]
struct FrameSchema {
    fields: Vec<FrameField>,
}

#[derive(Debug, Deserialize)]
struct FrameField {
    labels: Option<BTreeMap<String, String>>,
}

#[derive(Debug, Deserialize)]
struct FrameData {
    values: Option<FrameValues>,
}

#[derive(Debug, Deserialize)]
#[serde(untagged)]
enum FrameValues {
    Series((Vec<i64>, Vec<Option<f64>>)),
    Empty([(); 0]),
}

impl Frame {
    fn into_series(self) -> MetricsResult<MetricSeries> {
        let labels = self
            .schema
            .and_then(|schema| {
                schema
                    .fields
                    .into_iter()
                    .find_map(|field| field.labels.filter(|labels| !labels.is_empty()))
            })
            .unwrap_or_default();
        let values = self
            .data
            .ok_or(MetricsError::UnexpectedResponse)
            .attach_printable("frame is missing data")?
            .values
            .ok_or(MetricsError::UnexpectedResponse)
            .attach_printable("frame data is missing values")?;
        let (timestamps, values) = match values {
            FrameValues::Series(series) => series,
            FrameValues::Empty([]) => (Vec::new(), Vec::new()),
        };
        if timestamps.len() != values.len() {
            return Err(
                report!(MetricsError::UnexpectedResponse).attach_printable(format!(
                    "frame contains {} timestamps and {} metric values",
                    timestamps.len(),
                    values.len()
                )),
            );
        }
        let points = timestamps
            .into_iter()
            .zip(values)
            .filter_map(|(milliseconds, value)| value.map(|value| (milliseconds, value)))
            .map(|(milliseconds, value)| {
                if !value.is_finite() {
                    return Err(report!(MetricsError::UnexpectedResponse)
                        .attach_printable("frame contains a non-finite metric value"));
                }
                let nanoseconds = i128::from(milliseconds) * 1_000_000;
                let timestamp = OffsetDateTime::from_unix_timestamp_nanos(nanoseconds)
                    .change_context(MetricsError::UnexpectedResponse)
                    .attach_printable("frame contains an out-of-range timestamp")?;
                Ok(MetricPoint {
                    timestamp: convert_to_pdt(timestamp),
                    value,
                })
            })
            .collect::<MetricsResult<_>>()?;
        Ok(MetricSeries { points, labels })
    }
}
