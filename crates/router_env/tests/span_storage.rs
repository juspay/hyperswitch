//! What the storage layer puts on log lines: fields inherited from enclosing spans, a span's own
//! fields, fields recorded later, and the persistent keys a closing span hands to its parent.

use std::{
    io::Write,
    sync::{Arc, Mutex, PoisonError},
};

use router_env::{FormattingLayer, StorageSubscription};
use serde_json::Value;
use tracing_subscriber::{fmt::MakeWriter, layer::SubscriberExt};

#[derive(Clone, Default)]
struct Buffer(Arc<Mutex<Vec<u8>>>);

impl Write for Buffer {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        self.0
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .extend_from_slice(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

impl<'a> MakeWriter<'a> for Buffer {
    type Writer = Self;

    fn make_writer(&'a self) -> Self::Writer {
        self.clone()
    }
}

/// A request-shaped tree: a root span with request fields, field-less spans (`skip_all`), a span
/// with its own fields that is recorded into later, and events at several depths.
fn request() {
    let root = tracing::info_span!("root", tenant = "t_1", connector_name = "stripe");
    let _root = root.enter();
    for attempt in 0..2 {
        let outer = tracing::info_span!("skip_all_outer");
        let _outer = outer.enter();
        let with_fields = tracing::info_span!(
            "with_fields",
            payment_id = "pay_1",
            attempt,
            status_code = tracing::field::Empty
        );
        let _with_fields = with_fields.enter();
        let inner = tracing::info_span!("skip_all_inner");
        let _inner = inner.enter();
        tracing::info!(step = attempt, "inside");
        with_fields.record("status_code", 200);
    }
    tracing::info!("after");
}

fn log_lines(run: impl FnOnce()) -> Vec<serde_json::Map<String, Value>> {
    let buffer = Buffer::default();
    #[allow(clippy::expect_used)]
    let formatting =
        FormattingLayer::new("test", buffer.clone(), serde_json::ser::CompactFormatter)
            .expect("formatting layer");
    let subscriber = tracing_subscriber::registry()
        .with(StorageSubscription)
        .with(formatting);
    tracing::subscriber::with_default(subscriber, run);
    let bytes = buffer
        .0
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .clone();
    #[allow(clippy::expect_used)]
    String::from_utf8(bytes)
        .expect("utf-8 logs")
        .lines()
        .map(|line| serde_json::from_str(line).expect("a JSON log line"))
        .collect()
}

/// Every line, without the fields that vary between runs (time, host, process, source line).
fn fields(lines: Vec<serde_json::Map<String, Value>>) -> Vec<Value> {
    const VARYING: [&str; 11] = [
        "time",
        "hostname",
        "pid",
        "env",
        "service",
        "line",
        "file",
        "target",
        "full_name",
        "level",
        "elapsed_milliseconds",
    ];
    lines
        .into_iter()
        .map(|mut line| {
            VARYING.iter().for_each(|key| {
                line.remove(*key);
            });
            Value::Object(line)
        })
        .collect()
}

#[test]
fn log_lines_carry_inherited_recorded_and_persistent_fields() {
    // A span inherits its parent's fields as they are when it is created; a closing span hands
    // its persistent keys (payment_id, status_code, connector_name, …) to its parent, so the
    // second attempt and the root see status_code recorded during the first.
    let expected = serde_json::json!([
        { "fn": "skip_all_inner", "tenant": "t_1", "connector_name": "stripe",
          "payment_id": "pay_1", "attempt": 0, "step": 0 },
        { "fn": "skip_all_inner", "tenant": "t_1", "connector_name": "stripe",
          "payment_id": "pay_1", "attempt": 1, "step": 1, "status_code": 200 },
        { "fn": "root", "tenant": "t_1", "connector_name": "stripe",
          "payment_id": "pay_1", "status_code": 200 },
        { "fn": "root", "tenant": "t_1", "connector_name": "stripe",
          "payment_id": "pay_1", "status_code": 200 },
    ]);
    assert_eq!(Value::Array(fields(log_lines(request))), expected);
}
