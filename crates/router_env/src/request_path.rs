//! Request paths for telemetry. Keep resource IDs while hiding secret tokens.

use std::borrow::Cow;

use actix_web::HttpRequest;

/// Route placeholders whose concrete values are credentials and must never
/// reach telemetry: payment callback tokens and connector webhook tokens.
const SECRET_SEGMENTS: [&str; 2] = ["{callback_token}", "{webhook_token}"];

/// Use the concrete path except for matched secret token segments. An
/// unmatched path has no trustworthy token position, so its path is omitted
/// from telemetry.
pub fn path_for_telemetry(request: &HttpRequest) -> Cow<'_, str> {
    let is_secret = |segment: &str| SECRET_SEGMENTS.iter().any(|name| segment.contains(name));
    match request.match_pattern() {
        Some(pattern) if is_secret(&pattern) => {
            let pattern_segments = pattern.split('/').collect::<Vec<_>>();
            let mut path_segments = request.path().split('/').collect::<Vec<_>>();
            if pattern_segments.len() != path_segments.len() {
                return Cow::Owned(pattern);
            }
            for (segment, pattern_segment) in path_segments.iter_mut().zip(pattern_segments) {
                if is_secret(pattern_segment) {
                    *segment = pattern_segment;
                }
            }
            Cow::Owned(path_segments.join("/"))
        }
        Some(_) => Cow::Borrowed(request.path()),
        None => Cow::Borrowed("/unmatched"),
    }
}

#[cfg(test)]
mod tests;
