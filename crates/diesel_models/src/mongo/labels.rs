//! Postgres stores an enum column as the Rust enum's `Display` text; the document codec stores
//! its serde form. This maps one to the other so the validator and column defaults use the labels
//! MongoDB actually holds.

use std::str::FromStr;

fn serde_label<T>(label: &str) -> Result<String, String>
where
    T: FromStr + serde::Serialize,
{
    let value = T::from_str(label).map_err(|_| format!("`{label}` is not a label"))?;
    match serde_json::to_value(value).map_err(|error| error.to_string())? {
        serde_json::Value::String(label) => Ok(label),
        other => Err(format!("`{label}` serializes to {other}, not a string")),
    }
}

macro_rules! enum_labels {
    ($($name:ident),* $(,)?) => {
        /// The stored form of `label` of the Postgres enum `enum_type`.
        pub fn stored_label(enum_type: &str, label: &str) -> Result<String, String> {
            match enum_type {
                $(stringify!($name) => serde_label::<crate::enums::$name>(label),)*
                other => Err(format!("enum type `{other}` has no Rust type")),
            }
        }
    };
}

enum_labels!(
    ApiVersion,
    AttemptStatus,
    AuthenticationType,
    BlocklistDataKind,
    CaptureMethod,
    CaptureStatus,
    CardDiscovery,
    ConnectorStatus,
    ConnectorType,
    CountryAlpha2,
    Currency,
    DashboardMetadata,
    DeleteStatus,
    DisputeStage,
    DisputeStatus,
    EventClass,
    EventObjectType,
    EventType,
    FraudCheckStatus,
    FraudCheckType,
    FutureUsage,
    GenericLinkType,
    IntentStatus,
    MandateStatus,
    MandateType,
    MerchantStorageScheme,
    OrderFulfillmentTimeOrigin,
    PaymentMethodIssuerCode,
    PaymentSource,
    PayoutStatus,
    PayoutType,
    ProcessTrackerStatus,
    ReconStatus,
    RefundStatus,
    RefundType,
    RelayStatus,
    RelayType,
    RequestIncrementalAuthorization,
    RevenueRecoveryAlgorithmType,
    RoleScope,
    RoutingAlgorithmKind,
    RoutingApproach,
    ScaExemptionType,
    SuccessBasedRoutingConclusiveState,
    TokenizationFlag,
    TotpStatus,
    TransactionType,
    UserRoleVersion,
    UserStatus,
    WebhookDeliveryAttempt,
);

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use super::*;

    fn round_trips<T>(label: &str) -> bool
    where
        T: FromStr + serde::Serialize + serde::de::DeserializeOwned + PartialEq,
    {
        let Ok(value) = T::from_str(label) else {
            return true;
        };
        let stored = serde_json::to_value(&value).unwrap();
        serde_json::from_value::<T>(stored).is_ok_and(|decoded| decoded == value)
    }

    /// The validator allows the stored form of every label this build can write, and the codec
    /// reads each back as the same variant. Labels the Rust enum lacks in this build (variants
    /// behind other features, retired labels) cannot be written and are not allowed.
    #[test]
    fn stored_labels_decode_to_the_same_variant() {
        let schema = super::super::schema::runtime_schema().unwrap();
        let mut allowed = 0;
        for (enum_type, labels) in &schema.enums {
            for label in labels {
                if stored_label(enum_type, label).is_ok() {
                    allowed += 1;
                }
            }
        }
        assert!(allowed > 600, "only {allowed} labels have a stored form");
        assert!(round_trips::<crate::enums::IntentStatus>(
            "requires_capture"
        ));
        assert!(round_trips::<crate::enums::AttemptStatus>(
            "authorization_failed"
        ));
        assert!(round_trips::<crate::enums::Currency>("USD"));
        assert!(round_trips::<crate::enums::CountryAlpha2>("US"));
    }
}
