pub mod day_slot;

use common_enums::RevenueRecoveryABAlgorithm;

use super::types::{
    ladder::StaticLadderRole,
    model::{
        DayCombine, DaySelection, RetryModel, RetryModelAnswer, RetryModelInputs, RetryModelKind,
        RetryModelVariant, SelectedRetryModel,
    },
};

/// The model behind each name an invoice runs under. This is the only place the experiment's arms
/// meet the models, which is why the match is exhaustive with no `_` arm: a new arm must fail to
/// compile here rather than fall through to some other model and quietly produce an experiment
/// that measures nothing.
///
/// Every arm spells its variant out rather than deferring to `Default`. An arm is saved on the
/// invoice and replayed across its retries, so one that tracked the default would switch model
/// mid-recovery the moment the default moved. Only the unenrolled baseline follows `Default`.
pub fn get_retry_model(selected_model: SelectedRetryModel) -> RetryModelKind {
    match selected_model {
        SelectedRetryModel::Assigned(RevenueRecoveryABAlgorithm::AdaptiveRetry) => {
            RetryModelKind::DaySlot(RetryModelVariant {
                combine: DayCombine::MaxAtSoftmax,
                selection: DaySelection::PerTick,
                ladder: StaticLadderRole::Standby,
            })
        }
        SelectedRetryModel::Assigned(RevenueRecoveryABAlgorithm::HybridAdaptiveRetry) => {
            RetryModelKind::DaySlot(RetryModelVariant {
                combine: DayCombine::MaxAtSoftmax,
                selection: DaySelection::PerTick,
                ladder: StaticLadderRole::Ceiling,
            })
        }
        SelectedRetryModel::Assigned(RevenueRecoveryABAlgorithm::SystematicKMaxAtSoftmax) => {
            RetryModelKind::DaySlot(RetryModelVariant {
                combine: DayCombine::MaxAtSoftmax,
                selection: DaySelection::SystematicK,
                ladder: StaticLadderRole::Standby,
            })
        }
        SelectedRetryModel::Assigned(RevenueRecoveryABAlgorithm::SystematicKMaxAtScore) => {
            RetryModelKind::DaySlot(RetryModelVariant {
                combine: DayCombine::MaxAtScore,
                selection: DaySelection::SystematicK,
                ladder: StaticLadderRole::Standby,
            })
        }
        SelectedRetryModel::Unenrolled => RetryModelKind::DaySlot(RetryModelVariant::default()),
    }
}

impl RetryModel for RetryModelKind {
    fn static_ladder_role(&self) -> StaticLadderRole {
        match self {
            Self::DaySlot(model) => model.static_ladder_role(),
        }
    }

    fn decide_retry_time(&self, inputs: &RetryModelInputs<'_>) -> RetryModelAnswer {
        match self {
            Self::DaySlot(model) => model.decide_retry_time(inputs),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The day-slot variant an arm runs. Every arm is a day-slot model so far; one that is not
    /// fails here, where the comparisons below have to be rethought for it.
    fn get_day_slot_variant(arm: RevenueRecoveryABAlgorithm) -> RetryModelVariant {
        match get_retry_model(SelectedRetryModel::Assigned(arm)) {
            RetryModelKind::DaySlot(variant) => variant,
        }
    }

    #[test]
    fn control_arm_is_pinned_and_does_not_track_the_default() {
        // AdaptiveRetry is persisted on live invoices, so it must keep its pairing whatever the
        // default becomes — otherwise an in-flight invoice switches algorithm mid-recovery.
        assert_eq!(
            get_retry_model(SelectedRetryModel::Assigned(
                RevenueRecoveryABAlgorithm::AdaptiveRetry
            )),
            RetryModelKind::DaySlot(RetryModelVariant {
                combine: DayCombine::MaxAtSoftmax,
                selection: DaySelection::PerTick,
                ladder: StaticLadderRole::Standby,
            })
        );
    }

    #[test]
    fn the_unenrolled_default_is_the_pairing_production_ran_before_systematic_sampling() {
        // This `Default` is the only thing selecting an unenrolled invoice's algorithm, so moving
        // it re-points every invoice outside the experiment.
        assert_eq!(
            RetryModelVariant::default(),
            RetryModelVariant {
                combine: DayCombine::MaxAtSoftmax,
                selection: DaySelection::PerTick,
                ladder: StaticLadderRole::Ceiling,
            }
        );
    }

    #[test]
    fn each_arm_varies_at_most_one_axis_from_its_reference() {
        // Attributability: SystematicKMaxAtSoftmax moves only the sampler from control,
        // SystematicKMaxAtScore only the combine from it, and HybridAdaptiveRetry only the
        // ladder's role. An arm moving two axes leaves nothing able to say which change caused
        // a result.
        use RevenueRecoveryABAlgorithm as Arm;
        let control = get_day_slot_variant(Arm::AdaptiveRetry);
        let hybrid = get_day_slot_variant(Arm::HybridAdaptiveRetry);
        let softmax_k = get_day_slot_variant(Arm::SystematicKMaxAtSoftmax);
        let score_k = get_day_slot_variant(Arm::SystematicKMaxAtScore);

        let axes_differing = |a: RetryModelVariant, b: RetryModelVariant| {
            usize::from(a.combine != b.combine)
                + usize::from(a.selection != b.selection)
                + usize::from(a.ladder != b.ladder)
        };
        assert_eq!(
            axes_differing(control, softmax_k),
            1,
            "sampler comparison must hold the combine and the ladder fixed"
        );
        assert_eq!(
            axes_differing(softmax_k, score_k),
            1,
            "combine comparison must hold the sampler and the ladder fixed"
        );
        assert_eq!(
            axes_differing(control, hybrid),
            1,
            "ladder comparison must hold the combine and the sampler fixed"
        );
    }

    #[test]
    fn arms_map_to_distinct_variants() {
        // Two arms on the same pairing compare an arm against itself, which reads as a null.
        use strum::IntoEnumIterator;
        let mut seen: Vec<RetryModelKind> = Vec::new();
        for arm in RevenueRecoveryABAlgorithm::iter() {
            let variant = get_retry_model(SelectedRetryModel::Assigned(arm));
            assert!(
                !seen.contains(&variant),
                "{arm:?} duplicates an earlier arm's variant: {variant:?}"
            );
            seen.push(variant);
        }
    }

    #[test]
    fn arm_config_strings_are_pinned() {
        // These are the values configured in the Superposition workspace, derived by strum rather
        // than written out — the trailing K is the kind of thing a derive can render either way.
        use RevenueRecoveryABAlgorithm as Arm;
        for (arm, expected) in [
            (Arm::AdaptiveRetry, "adaptive_retry"),
            (Arm::HybridAdaptiveRetry, "hybrid_adaptive_retry"),
            (Arm::SystematicKMaxAtSoftmax, "systematic_k_max_at_softmax"),
            (Arm::SystematicKMaxAtScore, "systematic_k_max_at_score"),
        ] {
            assert_eq!(arm.to_string(), expected);
            assert_eq!(
                expected.parse::<Arm>().expect("config string must parse"),
                arm,
                "a config value that does not round-trip falls back to the configured default, \
                 silently enrolling the invoice in an arm nobody chose"
            );
        }
    }
}
