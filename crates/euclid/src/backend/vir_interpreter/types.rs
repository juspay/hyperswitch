use std::cmp::Ordering;

use rustc_hash::{FxHashMap, FxHashSet};

use crate::{
    backend::inputs::BackendInput,
    dssa,
    types::{self, EuclidKey, EuclidValue, MetadataValue, NumValueRefinement, StrValue},
};

#[derive(Debug, Clone, serde::Serialize, thiserror::Error)]
pub enum VirInterpreterError {
    #[error("Error when lowering the program: {0:?}")]
    LoweringError(dssa::types::AnalysisError),
}

pub struct Context {
    atomic_values: FxHashSet<EuclidValue>,
    numeric_values: FxHashMap<EuclidKey, EuclidValue>,
    float_values: FxHashMap<EuclidKey, f64>,
}

fn compare_f64_to_i64(ctx: f64, target: i64) -> Option<Ordering> {
    if !ctx.is_finite() {
        return None;
    }

    if let Ok(target_i32) = i32::try_from(target) {
        return ctx.partial_cmp(&f64::from(target_i32));
    }

    const TWO_POW_32: f64 = 4_294_967_296.0;
    let hi = i32::try_from(target >> 32).ok()?;
    let lo = u32::try_from(target & 0xffff_ffff).ok()?;
    let base = f64::from(hi) * TWO_POW_32;

    if ctx < base {
        Some(Ordering::Less)
    } else if ctx >= base + TWO_POW_32 {
        Some(Ordering::Greater)
    } else {
        (ctx - base).partial_cmp(&f64::from(lo))
    }
}

impl Context {
    pub fn check_presence(&self, value: &EuclidValue) -> bool {
        let key = value.get_key();

        match key.key_type() {
            types::DataType::MetadataValue => self.atomic_values.contains(value),
            types::DataType::StrValue => self.atomic_values.contains(value),
            types::DataType::EnumVariant => self.atomic_values.contains(value),
            types::DataType::Number => {
                if let Some(ctx_float) = self.float_values.get(&key).copied() {
                    return value
                        .get_num_value()
                        .and_then(|program_value| {
                            compare_f64_to_i64(ctx_float, program_value.number.get_amount_as_i64())
                                .map(|ordering| (program_value.refinement, ordering))
                        })
                        .is_some_and(|(refinement, ordering)| match refinement {
                            None => ordering == Ordering::Equal,
                            Some(NumValueRefinement::NotEqual) => ordering != Ordering::Equal,
                            Some(NumValueRefinement::GreaterThan) => ordering == Ordering::Greater,
                            Some(NumValueRefinement::GreaterThanEqual) => {
                                ordering != Ordering::Less
                            }
                            Some(NumValueRefinement::LessThanEqual) => {
                                ordering != Ordering::Greater
                            }
                            Some(NumValueRefinement::LessThan) => ordering == Ordering::Less,
                        });
                }

                let ctx_num_value = self
                    .numeric_values
                    .get(&key)
                    .and_then(|value| value.get_num_value());

                value.get_num_value().zip(ctx_num_value).is_some_and(
                    |(program_value, ctx_value)| {
                        let program_num = program_value.number;
                        let ctx_num = ctx_value.number;

                        match &program_value.refinement {
                            None => program_num == ctx_num,
                            Some(NumValueRefinement::NotEqual) => ctx_num != program_num,
                            Some(NumValueRefinement::GreaterThan) => ctx_num > program_num,
                            Some(NumValueRefinement::GreaterThanEqual) => ctx_num >= program_num,
                            Some(NumValueRefinement::LessThanEqual) => ctx_num <= program_num,
                            Some(NumValueRefinement::LessThan) => ctx_num < program_num,
                        }
                    },
                )
            }
        }
    }

    pub fn from_input(input: BackendInput) -> Self {
        let payment = input.payment;
        let payment_method = input.payment_method;
        let meta_data = input.metadata;
        let acquirer_data = input.acquirer_data;
        let customer_device_data = input.customer_device_data;
        let issuer_data = input.issuer_data;
        let payment_mandate = input.mandate;

        let mut enum_values: FxHashSet<EuclidValue> =
            FxHashSet::from_iter([EuclidValue::PaymentCurrency(payment.currency)]);

        if let Some(pm) = payment_method.payment_method {
            enum_values.insert(EuclidValue::PaymentMethod(pm));
        }

        if let Some(pmt) = payment_method.payment_method_type {
            enum_values.insert(EuclidValue::PaymentMethodType(pmt));
        }

        if let Some(met) = meta_data {
            for (key, value) in met.into_iter() {
                enum_values.insert(EuclidValue::Metadata(MetadataValue { key, value }));
            }
        }

        if let Some(card_network) = payment_method.card_network {
            enum_values.insert(EuclidValue::CardNetwork(card_network));
        }

        if let Some(card_discovery) = payment_method.card_discovery {
            enum_values.insert(EuclidValue::CardDiscovery(card_discovery));
        }

        if let Some(at) = payment.authentication_type {
            enum_values.insert(EuclidValue::AuthenticationType(at));
        }

        if let Some(capture_method) = payment.capture_method {
            enum_values.insert(EuclidValue::CaptureMethod(capture_method));
        }

        if let Some(country) = payment.business_country {
            enum_values.insert(EuclidValue::BusinessCountry(country));
        }

        if let Some(transaction_initiator) = payment.transaction_initiator {
            enum_values.insert(EuclidValue::TransactionInitiator(transaction_initiator));
        }

        if let Some(country) = payment.billing_country {
            enum_values.insert(EuclidValue::BillingCountry(country));
        }
        if let Some(card_bin) = payment.card_bin {
            enum_values.insert(EuclidValue::CardBin(StrValue { value: card_bin }));
        }
        if let Some(extended_card_bin) = payment.extended_card_bin {
            enum_values.insert(EuclidValue::ExtendedCardBin(StrValue {
                value: extended_card_bin,
            }));
        }
        if let Some(business_label) = payment.business_label {
            enum_values.insert(EuclidValue::BusinessLabel(StrValue {
                value: business_label,
            }));
        }
        if let Some(setup_future_usage) = payment.setup_future_usage {
            enum_values.insert(EuclidValue::SetupFutureUsage(setup_future_usage));
        }
        if let Some(payment_type) = payment_mandate.payment_type {
            enum_values.insert(EuclidValue::PaymentType(payment_type));
        }
        if let Some(mandate_type) = payment_mandate.mandate_type {
            enum_values.insert(EuclidValue::MandateType(mandate_type));
        }
        if let Some(mandate_acceptance_type) = payment_mandate.mandate_acceptance_type {
            enum_values.insert(EuclidValue::MandateAcceptanceType(mandate_acceptance_type));
        }

        let mut float_values: FxHashMap<EuclidKey, f64> = FxHashMap::default();
        if let Some(acquirer_data) = acquirer_data {
            if let Some(acquirer_country) = acquirer_data.country {
                enum_values.insert(EuclidValue::AcquirerCountry(acquirer_country));
            }
            if let Some(fraud_rate) = acquirer_data.fraud_rate.filter(|rate| rate.is_finite()) {
                float_values.insert(EuclidKey::AcquirerFraudRate, fraud_rate);
            }
        }

        // Handle customer device data
        if let Some(device_data) = customer_device_data {
            if let Some(platform) = device_data.platform {
                enum_values.insert(EuclidValue::CustomerDevicePlatform(platform));
            }
            if let Some(device_type) = device_data.device_type {
                enum_values.insert(EuclidValue::CustomerDeviceType(device_type));
            }
            if let Some(display_size) = device_data.display_size {
                enum_values.insert(EuclidValue::CustomerDeviceDisplaySize(display_size));
            }
        }

        // Handle issuer data
        if let Some(issuer) = issuer_data {
            if let Some(name) = issuer.name {
                enum_values.insert(EuclidValue::IssuerName(StrValue { value: name }));
            }
            if let Some(country) = issuer.country {
                enum_values.insert(EuclidValue::IssuerCountry(country));
            }
        }

        let numeric_values: FxHashMap<EuclidKey, EuclidValue> = FxHashMap::from_iter([
            (
                EuclidKey::PaymentAmount,
                EuclidValue::PaymentAmount(types::NumValue {
                    number: payment.amount,
                    refinement: None,
                }),
            ),
            (
                EuclidKey::SurchargeAmount,
                EuclidValue::SurchargeAmount(types::NumValue {
                    number: payment
                        .surcharge_amount
                        .unwrap_or(common_utils::types::MinorUnit::zero()),
                    refinement: None,
                }),
            ),
        ]);

        Self {
            atomic_values: enum_values,
            numeric_values,
            float_values,
        }
    }
}
