use std::time::Duration;

use observability::{build_state, settings::Settings, start_server};

pub struct TestApp {
    pub base_url: String,
    pub client: reqwest::Client,
}

impl TestApp {
    pub async fn new() -> Self {
        let config_path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests")
            .join("config")
            .join("test.toml");
        let conf = Settings::with_config_path(Some(config_path))
            .expect("Failed to load test configuration");
        let state = build_state(conf)
            .await
            .expect("Failed to build the application state");
        let host = state.conf.server.host.clone();
        let (server, port) = start_server(state).expect("Failed to start test server");
        actix_web::rt::spawn(server);
        actix_web::rt::time::sleep(Duration::from_millis(100)).await;
        Self {
            base_url: format!("http://{host}:{port}"),
            client: reqwest::Client::new(),
        }
    }

    pub fn url(&self, path: &str) -> String {
        format!("{}{path}", self.base_url)
    }
}
