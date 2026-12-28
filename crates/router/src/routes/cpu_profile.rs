//! CPU profile of a running router, for load tests on the build branch only.
//!
//! `GET /debug/cpu_profile?seconds=60` samples every thread of this pod for that long and answers
//! with folded stacks (`root;caller;callee count`, one stack per line), the input of flame-graph
//! tools. The caller must send the admin API key in the `api-key` header.

use std::{fmt::Write, time::Duration};

use actix_web::{web, HttpRequest, HttpResponse};
use hyperswitch_masking::PeekInterface;

use super::app::AppState;

#[derive(Debug, serde::Deserialize)]
pub struct ProfileQuery {
    seconds: Option<u64>,
    frequency: Option<i32>,
}

pub async fn cpu_profile(
    state: web::Data<AppState>,
    request: HttpRequest,
    query: web::Query<ProfileQuery>,
) -> HttpResponse {
    let admin_api_key = state.conf.secrets.get_inner().admin_api_key.peek().clone();
    let given = request
        .headers()
        .get("api-key")
        .and_then(|value| value.to_str().ok());
    if admin_api_key.is_empty() || given != Some(admin_api_key.as_str()) {
        return HttpResponse::Unauthorized().finish();
    }

    let seconds = query.seconds.unwrap_or(30).clamp(1, 300);
    let frequency = query.frequency.unwrap_or(99).clamp(1, 999);
    // Only one profile runs at a time: pprof refuses a second one while the first samples.
    let guard = match pprof::ProfilerGuardBuilder::default()
        .frequency(frequency)
        .blocklist(&["libc", "libgcc", "pthread", "vdso"])
        .build()
    {
        Ok(guard) => guard,
        Err(error) => return HttpResponse::Conflict().body(error.to_string()),
    };
    tokio::time::sleep(Duration::from_secs(seconds)).await;
    let report = match guard.report().build() {
        Ok(report) => report,
        Err(error) => return HttpResponse::InternalServerError().body(error.to_string()),
    };

    let mut folded = String::new();
    for (frames, count) in &report.data {
        // pprof lists frames from the sampled function out to the thread's entry; folded stacks
        // start at the entry.
        let names: Vec<String> = frames
            .frames
            .iter()
            .rev()
            .flat_map(|inlined| inlined.iter().rev().map(|symbol| symbol.name()))
            .collect();
        let _ = writeln!(folded, "{};{} {count}", frames.thread_name, names.join(";"));
    }
    HttpResponse::Ok()
        .content_type("text/plain; charset=utf-8")
        .body(folded)
}
