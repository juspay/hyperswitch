use std::time::Duration;

use hyperswitch_interfaces::secrets_interface::secret_state::SecuredSecret;
use observability::{build_state, db::Store, settings::Settings, start_server};
use serde_json::Value;

const INTERNAL_API_KEY: &str = "test_internal_api_key";

pub struct TestApp {
    pub base_url: String,
    pub client: reqwest::Client,
    pub store: Store,
}

impl TestApp {
    pub async fn new() -> Self {
        Self::with_config(|_| {}).await
    }

    pub async fn with_config(customize: impl FnOnce(&mut Settings<SecuredSecret>)) -> Self {
        let config_path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests")
            .join("config")
            .join("test.toml");
        let mut conf = Settings::with_config_path(Some(config_path))
            .expect("Failed to load test configuration");
        customize(&mut conf);
        let state = build_state(conf)
            .await
            .expect("Failed to build the application state");
        let host = state.conf.server.host.clone();
        let store = state.store.clone();
        let (server, port) = start_server(state).expect("Failed to start test server");
        actix_web::rt::spawn(server);
        actix_web::rt::time::sleep(Duration::from_millis(100)).await;
        Self {
            base_url: format!("http://{host}:{port}"),
            client: reqwest::Client::new(),
            store,
        }
    }

    pub fn url(&self, path: &str) -> String {
        format!("{}{path}", self.base_url)
    }

    pub fn internal(&self, method: reqwest::Method, path: &str) -> reqwest::RequestBuilder {
        self.client
            .request(method, self.url(path))
            .header("x-internal-api-key", INTERNAL_API_KEY)
    }

    pub async fn get_json(&self, path: &str) -> Value {
        let response = self
            .internal(reqwest::Method::GET, path)
            .send()
            .await
            .unwrap();
        json_body(response, 200).await
    }
}

pub async fn json_body(response: reqwest::Response, expected_status: u16) -> Value {
    let status = response.status();
    let body = response.text().await.unwrap();
    assert_eq!(status, expected_status, "unexpected body: {body}");
    serde_json::from_str(&body).unwrap()
}

// Tests share one database, so every row they write is keyed by a fresh id.
pub fn unique_id() -> String {
    common_utils::generate_time_ordered_id_without_prefix()
}
