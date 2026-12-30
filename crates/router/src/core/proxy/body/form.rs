//! `application/x-www-form-urlencoded` bodies: fields are decoded, placeholders are resolved
//! in values, and the fields are encoded again, so a vault value cannot add or change a field.

use common_utils::{errors::CustomResult, fp_utils::when};
use error_stack::report;
use serde_json::Value;
use url::form_urlencoded;

use super::{
    placeholder::{has_reference, substitute, validate_placeholders},
    ProxyBodyError,
};

/// Check that the template decodes as UTF-8 and that its placeholders are valid and sit in
/// field values only.
pub(super) fn validate(template: &str) -> CustomResult<(), ProxyBodyError> {
    let invalid = || Err(report!(ProxyBodyError::InvalidForm));
    // `form_urlencoded::parse` replaces invalid UTF-8 instead of failing, so it is rejected here.
    when(urlencoding::decode(template).is_err(), invalid)?;
    form_urlencoded::parse(template.as_bytes()).try_for_each(|(name, value)| {
        when(has_reference(&name)?, invalid)?;
        validate_placeholders(&value)
    })
}

/// Replace placeholders in field values with vault values and encode the fields again.
pub(super) fn render(template: &str, vault: &Value) -> CustomResult<Vec<u8>, ProxyBodyError> {
    let fields = form_urlencoded::parse(template.as_bytes())
        .map(|(name, value)| substitute(&value, vault, str::to_owned).map(|value| (name, value)))
        .collect::<Result<Vec<_>, _>>()?;
    Ok(form_urlencoded::Serializer::new(String::new())
        .extend_pairs(fields)
        .finish()
        .into_bytes())
}
