pub mod transformers;

use common_utils::types::MinorUnit;
use euclid_macros::EnumNums;
use serde::{Deserialize, Serialize};
use strum::VariantNames;

use crate::{
    dssa::types::EuclidAnalysable,
    enums,
    frontend::{
        ast,
        dir::{
            enums::{
                CustomerDeviceDisplaySize, CustomerDevicePlatform, CustomerDeviceType,
                TransactionInitiator,
            },
            DirKeyKind, DirValue, EuclidDirFilter,
        },
    },
};

pub type Metadata = std::collections::HashMap<String, serde_json::Value>;

#[derive(
    Debug,
    Clone,
    EnumNums,
    Hash,
    PartialEq,
    Eq,
    strum::Display,
    strum::VariantNames,
    strum::EnumString,
)]
pub enum EuclidKey {
    #[strum(serialize = "payment_method")]
    PaymentMethod,
    #[strum(serialize = "card_bin")]
    CardBin,
    #[strum(serialize = "extended_card_bin")]
    ExtendedCardBin,
    #[strum(serialize = "metadata")]
    Metadata,
    #[strum(serialize = "mandate_type")]
    MandateType,
    #[strum(serialize = "mandate_acceptance_type")]
    MandateAcceptanceType,
    #[strum(serialize = "payment_type")]
    PaymentType,
    #[strum(serialize = "payment_method_type")]
    PaymentMethodType,
    #[strum(serialize = "card_network")]
    CardNetwork,
    #[strum(serialize = "authentication_type")]
    AuthenticationType,
    #[strum(serialize = "capture_method")]
    CaptureMethod,
    #[strum(serialize = "amount")]
    PaymentAmount,
    #[strum(serialize = "surcharge_amount")]
    SurchargeAmount,
    #[strum(serialize = "currency")]
    PaymentCurrency,
    #[cfg(feature = "payouts")]
    #[strum(serialize = "payout_currency")]
    PayoutCurrency,
    #[strum(serialize = "country", to_string = "business_country")]
    BusinessCountry,
    #[strum(serialize = "billing_country")]
    BillingCountry,
    #[strum(serialize = "business_label")]
    BusinessLabel,
    #[strum(serialize = "setup_future_usage")]
    SetupFutureUsage,
    #[strum(serialize = "issuer_name")]
    IssuerName,
    #[strum(serialize = "issuer_country")]
    IssuerCountry,
    #[strum(serialize = "acquirer_country")]
    AcquirerCountry,
    #[strum(serialize = "acquirer_fraud_rate")]
    AcquirerFraudRate,
    #[strum(serialize = "customer_device_type")]
    CustomerDeviceType,
    #[strum(serialize = "customer_device_display_size")]
    CustomerDeviceDisplaySize,
    #[strum(serialize = "customer_device_platform")]
    CustomerDevicePlatform,
    #[strum(serialize = "transaction_initiator")]
    TransactionInitiator,
    #[strum(serialize = "card_discovery")]
    CardDiscovery,
}

impl EuclidDirFilter for DummyOutput {
    const ALLOWED: &'static [DirKeyKind] = &[
        DirKeyKind::AuthenticationType,
        DirKeyKind::PaymentMethod,
        DirKeyKind::CardType,
        DirKeyKind::PaymentCurrency,
        DirKeyKind::CaptureMethod,
        DirKeyKind::AuthenticationType,
        DirKeyKind::CardBin,
        DirKeyKind::ExtendedCardBin,
        DirKeyKind::PayLaterType,
        DirKeyKind::PaymentAmount,
        DirKeyKind::MetaData,
        DirKeyKind::MandateAcceptanceType,
        DirKeyKind::MandateType,
        DirKeyKind::PaymentType,
        DirKeyKind::SetupFutureUsage,
        DirKeyKind::TransactionInitiator,
    ];
}
impl EuclidAnalysable for DummyOutput {
    fn get_dir_value_for_analysis(&self, rule_name: String) -> Vec<(DirValue, Metadata)> {
        self.outputs
            .iter()
            .map(|dummyc| {
                let metadata_key = "MetadataKey".to_string();
                let metadata_value = dummyc;
                (
                    DirValue::MetaData(MetadataValue {
                        key: metadata_key.clone(),
                        value: metadata_value.clone(),
                    }),
                    std::collections::HashMap::from_iter([(
                        "DUMMY_OUTPUT".to_string(),
                        serde_json::json!({
                            "rule_name":rule_name,
                             "Metadata_Key" :metadata_key,
                             "Metadata_Value" : metadata_value,
                        }),
                    )]),
                )
            })
            .collect()
    }
}
#[derive(Debug, Clone, Serialize)]
pub struct DummyOutput {
    pub outputs: Vec<String>,
}

#[derive(Debug, Clone, serde::Serialize, strum::Display)]
#[serde(rename_all = "snake_case")]
#[strum(serialize_all = "snake_case")]
pub enum DataType {
    Number,
    EnumVariant,
    MetadataValue,
    StrValue,
}

impl EuclidKey {
    pub fn key_type(&self) -> DataType {
        match self {
            Self::PaymentMethod => DataType::EnumVariant,
            Self::CardBin => DataType::StrValue,
            Self::ExtendedCardBin => DataType::StrValue,
            Self::Metadata => DataType::MetadataValue,
            Self::PaymentMethodType => DataType::EnumVariant,
            Self::CardNetwork => DataType::EnumVariant,
            Self::AuthenticationType => DataType::EnumVariant,
            Self::CaptureMethod => DataType::EnumVariant,
            Self::PaymentAmount => DataType::Number,
            Self::SurchargeAmount => DataType::Number,
            Self::PaymentCurrency => DataType::EnumVariant,
            #[cfg(feature = "payouts")]
            Self::PayoutCurrency => DataType::EnumVariant,
            Self::BusinessCountry => DataType::EnumVariant,
            Self::BillingCountry => DataType::EnumVariant,
            Self::MandateType => DataType::EnumVariant,
            Self::MandateAcceptanceType => DataType::EnumVariant,
            Self::PaymentType => DataType::EnumVariant,
            Self::BusinessLabel => DataType::StrValue,
            Self::SetupFutureUsage => DataType::EnumVariant,
            Self::IssuerName => DataType::StrValue,
            Self::IssuerCountry => DataType::EnumVariant,
            Self::AcquirerCountry => DataType::EnumVariant,
            Self::AcquirerFraudRate => DataType::Number,
            Self::CustomerDeviceType => DataType::EnumVariant,
            Self::CustomerDeviceDisplaySize => DataType::EnumVariant,
            Self::CustomerDevicePlatform => DataType::EnumVariant,
            Self::TransactionInitiator => DataType::EnumVariant,
            Self::CardDiscovery => DataType::EnumVariant,
        }
    }
}

enums::collect_variants!(EuclidKey);

#[derive(Debug, Clone, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NumValueRefinement {
    NotEqual,
    GreaterThan,
    LessThan,
    GreaterThanEqual,
    LessThanEqual,
}

impl From<ast::ComparisonType> for Option<NumValueRefinement> {
    fn from(comp_type: ast::ComparisonType) -> Self {
        match comp_type {
            ast::ComparisonType::Equal => None,
            ast::ComparisonType::NotEqual => Some(NumValueRefinement::NotEqual),
            ast::ComparisonType::GreaterThan => Some(NumValueRefinement::GreaterThan),
            ast::ComparisonType::LessThan => Some(NumValueRefinement::LessThan),
            ast::ComparisonType::LessThanEqual => Some(NumValueRefinement::LessThanEqual),
            ast::ComparisonType::GreaterThanEqual => Some(NumValueRefinement::GreaterThanEqual),
        }
    }
}

impl From<NumValueRefinement> for ast::ComparisonType {
    fn from(value: NumValueRefinement) -> Self {
        match value {
            NumValueRefinement::NotEqual => Self::NotEqual,
            NumValueRefinement::LessThan => Self::LessThan,
            NumValueRefinement::GreaterThan => Self::GreaterThan,
            NumValueRefinement::GreaterThanEqual => Self::GreaterThanEqual,
            NumValueRefinement::LessThanEqual => Self::LessThanEqual,
        }
    }
}

#[derive(Debug, Default, Clone, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
pub struct StrValue {
    pub value: String,
}

#[derive(Debug, Default, Clone, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
pub struct MetadataValue {
    pub key: String,
    pub value: String,
}

#[derive(Debug, Default, Clone, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
pub struct NumValue {
    pub number: MinorUnit,
    pub refinement: Option<NumValueRefinement>,
}

impl NumValue {
    pub fn fits(&self, other: &Self) -> bool {
        // Widen before shifting a strict bound by one minor unit.
        let this_num = i128::from(self.number.get_amount_as_i64());
        let other_num = i128::from(other.number.get_amount_as_i64());

        match (&self.refinement, &other.refinement) {
            (None, None) => this_num == other_num,

            (Some(NumValueRefinement::GreaterThan), None) => other_num > this_num,

            (Some(NumValueRefinement::LessThan), None) => other_num < this_num,

            (Some(NumValueRefinement::NotEqual), Some(NumValueRefinement::NotEqual)) => {
                other_num == this_num
            }

            // Every amount above (or below) `other_num` is also above (or below) `this_num`
            // when the bounds are equal, so an identical strict bound fits.
            (Some(NumValueRefinement::GreaterThan), Some(NumValueRefinement::GreaterThan)) => {
                other_num >= this_num
            }
            (Some(NumValueRefinement::LessThan), Some(NumValueRefinement::LessThan)) => {
                other_num <= this_num
            }

            (Some(NumValueRefinement::GreaterThanEqual), None) => other_num >= this_num,
            (Some(NumValueRefinement::LessThanEqual), None) => other_num <= this_num,
            // A strict bound fits an inclusive one (and vice versa) when every amount it
            // allows is also allowed by `self`.
            (Some(NumValueRefinement::GreaterThanEqual), Some(NumValueRefinement::GreaterThan)) => {
                other_num + 1 >= this_num
            }
            (Some(NumValueRefinement::GreaterThan), Some(NumValueRefinement::GreaterThanEqual)) => {
                other_num > this_num
            }
            (Some(NumValueRefinement::LessThanEqual), Some(NumValueRefinement::LessThan)) => {
                other_num - 1 <= this_num
            }
            (Some(NumValueRefinement::LessThan), Some(NumValueRefinement::LessThanEqual)) => {
                other_num < this_num
            }

            (
                Some(NumValueRefinement::GreaterThanEqual),
                Some(NumValueRefinement::GreaterThanEqual),
            ) => other_num >= this_num,

            (Some(NumValueRefinement::LessThanEqual), Some(NumValueRefinement::LessThanEqual)) => {
                other_num <= this_num
            }

            _ => false,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum EuclidValue {
    PaymentMethod(enums::PaymentMethod),
    CardBin(StrValue),
    ExtendedCardBin(StrValue),
    Metadata(MetadataValue),
    PaymentMethodType(enums::PaymentMethodType),
    CardNetwork(enums::CardNetwork),
    AuthenticationType(enums::AuthenticationType),
    CaptureMethod(enums::CaptureMethod),
    PaymentType(enums::PaymentType),
    MandateAcceptanceType(enums::MandateAcceptanceType),
    MandateType(enums::MandateType),
    PaymentAmount(NumValue),
    SurchargeAmount(NumValue),
    PaymentCurrency(enums::Currency),
    #[cfg(feature = "payouts")]
    PayoutCurrency(enums::Currency),
    BusinessCountry(enums::Country),
    BillingCountry(enums::Country),
    BusinessLabel(StrValue),
    SetupFutureUsage(enums::SetupFutureUsage),
    IssuerName(StrValue),
    IssuerCountry(enums::Country),
    AcquirerCountry(enums::Country),
    AcquirerFraudRate(NumValue),
    CustomerDeviceType(CustomerDeviceType),
    CustomerDeviceDisplaySize(CustomerDeviceDisplaySize),
    CustomerDevicePlatform(CustomerDevicePlatform),
    TransactionInitiator(TransactionInitiator),
    CardDiscovery(enums::CardDiscovery),
}

impl EuclidValue {
    pub fn get_num_value(&self) -> Option<NumValue> {
        match self {
            Self::PaymentAmount(val) => Some(val.clone()),
            Self::SurchargeAmount(val) => Some(val.clone()),
            _ => None,
        }
    }

    pub fn get_key(&self) -> EuclidKey {
        match self {
            Self::PaymentMethod(_) => EuclidKey::PaymentMethod,
            Self::CardBin(_) => EuclidKey::CardBin,
            Self::ExtendedCardBin(_) => EuclidKey::ExtendedCardBin,
            Self::Metadata(_) => EuclidKey::Metadata,
            Self::PaymentMethodType(_) => EuclidKey::PaymentMethodType,
            Self::MandateType(_) => EuclidKey::MandateType,
            Self::PaymentType(_) => EuclidKey::PaymentType,
            Self::MandateAcceptanceType(_) => EuclidKey::MandateAcceptanceType,
            Self::CardNetwork(_) => EuclidKey::CardNetwork,
            Self::AuthenticationType(_) => EuclidKey::AuthenticationType,
            Self::CaptureMethod(_) => EuclidKey::CaptureMethod,
            Self::PaymentAmount(_) => EuclidKey::PaymentAmount,
            Self::SurchargeAmount(_) => EuclidKey::SurchargeAmount,
            Self::PaymentCurrency(_) => EuclidKey::PaymentCurrency,
            #[cfg(feature = "payouts")]
            Self::PayoutCurrency(_) => EuclidKey::PayoutCurrency,
            Self::BusinessCountry(_) => EuclidKey::BusinessCountry,
            Self::BillingCountry(_) => EuclidKey::BillingCountry,
            Self::BusinessLabel(_) => EuclidKey::BusinessLabel,
            Self::SetupFutureUsage(_) => EuclidKey::SetupFutureUsage,
            Self::IssuerName(_) => EuclidKey::IssuerName,
            Self::IssuerCountry(_) => EuclidKey::IssuerCountry,
            Self::AcquirerCountry(_) => EuclidKey::AcquirerCountry,
            Self::AcquirerFraudRate(_) => EuclidKey::AcquirerFraudRate,
            Self::CustomerDeviceType(_) => EuclidKey::CustomerDeviceType,
            Self::CustomerDeviceDisplaySize(_) => EuclidKey::CustomerDeviceDisplaySize,
            Self::CustomerDevicePlatform(_) => EuclidKey::CustomerDevicePlatform,
            Self::TransactionInitiator(_) => EuclidKey::TransactionInitiator,
            Self::CardDiscovery(_) => EuclidKey::CardDiscovery,
        }
    }
}

#[cfg(test)]
mod global_type_tests {
    use super::*;

    #[test]
    fn test_num_value_fits_greater_than() {
        let val1 = NumValue {
            number: MinorUnit::new(10),
            refinement: Some(NumValueRefinement::GreaterThan),
        };
        let val2 = NumValue {
            number: MinorUnit::new(30),
            refinement: Some(NumValueRefinement::GreaterThan),
        };

        assert!(val1.fits(&val2))
    }

    #[test]
    fn test_num_value_fits_less_than() {
        let val1 = NumValue {
            number: MinorUnit::new(30),
            refinement: Some(NumValueRefinement::LessThan),
        };
        let val2 = NumValue {
            number: MinorUnit::new(10),
            refinement: Some(NumValueRefinement::LessThan),
        };

        assert!(val1.fits(&val2));
    }

    #[test]
    fn test_num_value_fits_amount_bounds() {
        use NumValueRefinement::{
            GreaterThan as Gt, GreaterThanEqual as Ge, LessThan as Lt, LessThanEqual as Le,
        };

        let bound = |refinement, number| NumValue {
            number: MinorUnit::new(number),
            refinement,
        };
        let cases = [
            (bound(Some(Ge), 100), bound(Some(Gt), 99), true),
            (bound(Some(Le), 100), bound(Some(Lt), 101), true),
            (bound(Some(Ge), 100), bound(Some(Gt), 98), false),
            (bound(Some(Le), 100), bound(Some(Lt), 102), false),
            (bound(Some(Ge), 100), bound(Some(Gt), 500), true),
            (bound(Some(Ge), 100), bound(Some(Gt), 100), true),
            (bound(Some(Le), 10000), bound(Some(Lt), 5000), true),
            (bound(Some(Gt), 100), bound(Some(Ge), 101), true),
            (bound(Some(Lt), 100), bound(Some(Le), 99), true),
            (bound(Some(Gt), 100), bound(Some(Gt), 100), true),
            (bound(Some(Lt), 100), bound(Some(Lt), 100), true),
            (bound(Some(Gt), 100), bound(Some(Gt), 99), false),
            (bound(Some(Lt), 100), bound(Some(Lt), 101), false),
            (bound(Some(Gt), 100), bound(Some(Ge), 100), false),
            (bound(Some(Lt), 100), bound(Some(Le), 100), false),
            (bound(Some(Gt), 100), bound(None, 100), false),
            (bound(Some(Lt), 100), bound(None, 100), false),
            (bound(Some(Ge), i64::MAX), bound(Some(Gt), i64::MAX), true),
            (bound(Some(Le), i64::MIN), bound(Some(Lt), i64::MIN), true),
        ];

        let mismatches = cases
            .iter()
            .filter(|(graph, rule, expected)| graph.fits(rule) != *expected)
            .collect::<Vec<_>>();
        assert!(
            mismatches.is_empty(),
            "Unexpected fits results: {mismatches:?}"
        );
    }
}
