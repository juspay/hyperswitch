//! Types that request models share.

use common_utils::types::Description as StoredDescription;
use serde::{Deserialize, Serialize};
use untrusted_input::IntoUntrustedInner;

/// A description from a request, such as of a payment or a customer. It is checked like any other
/// free-form text, and limited in length like the description it is stored as.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(transparent)]
pub struct Description(untrusted_input::UntrustedText<StoredDescription>);

impl From<Description> for StoredDescription {
    fn from(description: Description) -> Self {
        description.0.into_untrusted_inner()
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, reason = "a failed test is the intended outcome")]

    use serde_json::json;

    use super::{Description, StoredDescription};

    #[test]
    fn descriptions_are_hidden_and_keep_the_stored_length_limit() {
        let description: Description = serde_json::from_value(json!("Shoes")).unwrap();
        assert!(!format!("{description:?}").contains("Shoes"));
        assert_eq!(serde_json::to_value(&description).unwrap(), json!("Shoes"));
        assert_eq!(
            StoredDescription::from(description).get_string_repr(),
            "Shoes"
        );
        assert!(serde_json::from_value::<Description>(json!("")).is_err());
    }
}
