//! Request paths for telemetry. Keep resource IDs while hiding bearer tokens.

use std::borrow::Cow;

use actix_web::HttpRequest;

/// A route path segment is a bearer token placeholder (and must be hidden from telemetry)
/// if it is named `{..._token}`, e.g. `{callback_token}` or `{webhook_token}`.
fn is_token_segment(pattern_segment: &str) -> bool {
    pattern_segment
        .strip_suffix('}')
        .is_some_and(|segment| segment.ends_with("_token"))
}

/// Use the concrete path except for a matched bearer token. An unmatched path
/// has no trustworthy token position, so its path is omitted from telemetry.
pub fn path_for_telemetry(request: &HttpRequest) -> Cow<'_, str> {
    match request.match_pattern() {
        Some(pattern) if pattern.split('/').any(is_token_segment) => {
            let pattern_segments = pattern.split('/').collect::<Vec<_>>();
            let mut path_segments = request.path().split('/').collect::<Vec<_>>();
            if pattern_segments.len() != path_segments.len() {
                return Cow::Owned(pattern);
            }
            for (segment, pattern_segment) in path_segments.iter_mut().zip(pattern_segments) {
                if is_token_segment(pattern_segment) {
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
