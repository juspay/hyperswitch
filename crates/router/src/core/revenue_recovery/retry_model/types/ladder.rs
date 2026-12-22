use time::PrimitiveDateTime;

/// How far along the static ladder an invoice has walked. A rung is one position in the
/// `pt_mapping_adaptive_retries` gap list; past the end the ladder is spent.
#[derive(Debug, Clone, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct StaticLadderProgress {
    /// Rungs already used; the next one to offer is `consumed_rungs + 1`.
    #[serde(default)]
    pub consumed_rungs: u32,
}

impl StaticLadderProgress {
    /// Opening position for an invoice entering recovery for the first time.
    pub fn seed_for_new_invoice(
        intent_retry_count: u16,
        max_hybrid_cascading_retry_count: u32,
    ) -> Self {
        Self {
            consumed_rungs: u32::from(intent_retry_count).min(max_hybrid_cascading_retry_count),
        }
    }

    /// Opening position for an invoice already in recovery whose ladder state was never recorded
    /// — a row written before this field existed.
    pub fn seed_for_existing_invoice(
        intent_retry_count: u16,
        max_hybrid_cascading_retry_count: u32,
    ) -> Self {
        Self {
            consumed_rungs: u32::from(intent_retry_count)
                .min(max_hybrid_cascading_retry_count.saturating_sub(1)),
        }
    }

    /// The rung to ask the ladder for on this decision — the one after those already used.
    pub fn next_rung(&self) -> u32 {
        self.consumed_rungs + 1
    }
}

/// What the static ladder is to the model's time.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StaticLadderRole {
    /// The model's time stands as it is; the ladder is not consulted at all.
    Standby,
    /// The earlier calendar day of the two wins, ties to the ladder.
    Ceiling,
}

/// The static ladder's time for the rung an invoice is on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StaticLadderTime {
    At(PrimitiveDateTime),
    /// The model keeps the ladder on standby, so it is not read.
    NotConsulted,
    /// The profile's hybrid allowance has no rung left for the invoice.
    HybridAllowanceSpent,
    /// The ladder's mapping has no time at this rung.
    NoTimeAtRung,
}

/// The cascading ladder's time, the fallback for every invoice a model leaves to it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FallbackTime {
    At(PrimitiveDateTime),
    /// The model settled on a time, so the fallback is not read.
    NotConsulted,
    /// The cascading ladder has no time left for the invoice's retry count.
    LadderExhausted,
}

/// The time an invoice is retried at, once the fallback has had its say.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FinalDecision {
    Scheduled(ScheduleDecision),
    /// Every source in play declined and the cascading ladder had nothing left.
    NoTimeAnywhere,
}

/// Which source produced the scheduled time.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ScheduleSource {
    /// Whichever retry model the invoice was routed to.
    Model,
    /// The static ladder, under `StaticLadderRole::Ceiling`.
    Static,
    /// The MIT cascading ladder, the global fallback for whatever the model declines.
    Fallback,
}

impl ScheduleSource {
    /// The algorithm to record on a retry at this source's time: `algorithm`, the one the decision
    /// ran with, and none for the fallback ladder, whose time is no algorithm's.
    pub fn get_retry_algorithm(
        self,
        algorithm: Option<common_enums::RevenueRecoveryABAlgorithm>,
    ) -> Option<common_enums::RevenueRecoveryABAlgorithm> {
        match self {
            Self::Model | Self::Static => algorithm,
            Self::Fallback => None,
        }
    }
}

/// Outcome of one scheduling decision.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScheduleDecision {
    /// Time to schedule the next retry for.
    pub schedule_time: PrimitiveDateTime,
    /// State to persist back onto the tracking data.
    pub next_progress: StaticLadderProgress,
    /// Which source won, for logging and analytics.
    pub source: ScheduleSource,
}

impl ScheduleDecision {
    /// A decision that leaves the ladder where it is, so the same rung is offered again.
    pub fn keep_rung(
        static_ladder_progress: &StaticLadderProgress,
        schedule_time: PrimitiveDateTime,
        source: ScheduleSource,
    ) -> Self {
        Self {
            schedule_time,
            next_progress: StaticLadderProgress {
                consumed_rungs: static_ladder_progress.consumed_rungs,
            },
            source,
        }
    }

    /// A decision taken off the ladder, which uses up the rung it supplied. The only way the ladder
    /// advances, and so the only way it is spent.
    pub fn spend_rung(queried_rung: u32, schedule_time: PrimitiveDateTime) -> Self {
        Self {
            schedule_time,
            next_progress: StaticLadderProgress {
                consumed_rungs: queried_rung,
            },
            source: ScheduleSource::Static,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at_rung(consumed_rungs: u32) -> StaticLadderProgress {
        StaticLadderProgress { consumed_rungs }
    }

    // ---- seeding ----------------------------------------------------------
    //
    // Both constructors clamp the billing connector's own attempts against the cascading
    // allowance. They differ only in whether the ladder may open fully consumed: a new invoice
    // may, an invoice already in recovery keeps one position in hand.

    const HYBRID_CAP: u32 = 5;

    #[test]
    fn a_new_invoice_below_the_cap_consumes_what_the_connector_spent() {
        // Two billing-connector attempts, so the ladder resumes at position 3.
        let schedule = StaticLadderProgress::seed_for_new_invoice(2, HYBRID_CAP);

        assert_eq!(schedule.consumed_rungs, 2);
        assert_eq!(schedule.next_rung(), 3);
    }

    #[test]
    fn a_new_invoice_at_or_past_the_cap_opens_the_ladder_fully_consumed() {
        // The connector used the whole allowance before recovery ever saw the invoice, so there
        // is no cascading position left and the model carries it alone.
        assert_eq!(
            StaticLadderProgress::seed_for_new_invoice(5, HYBRID_CAP).consumed_rungs,
            5
        );
        // Beyond the cap clamps rather than running past it.
        assert_eq!(
            StaticLadderProgress::seed_for_new_invoice(9, HYBRID_CAP).consumed_rungs,
            5
        );
    }

    #[test]
    fn an_existing_invoice_below_the_cap_consumes_what_the_connector_spent() {
        let schedule = StaticLadderProgress::seed_for_existing_invoice(2, HYBRID_CAP);

        assert_eq!(schedule.consumed_rungs, 2);
        assert_eq!(schedule.next_rung(), 3);
    }

    #[test]
    fn an_existing_invoice_at_or_past_the_cap_keeps_one_position_in_hand() {
        // Unlike a new invoice, one position is held back — an invoice mid-recovery always has a
        // cascading retry left to offer.
        assert_eq!(
            StaticLadderProgress::seed_for_existing_invoice(5, HYBRID_CAP).consumed_rungs,
            4
        );
        assert_eq!(
            StaticLadderProgress::seed_for_existing_invoice(9, HYBRID_CAP).consumed_rungs,
            4
        );
        // And the position it offers is the last one on the ladder.
        assert_eq!(
            StaticLadderProgress::seed_for_existing_invoice(9, HYBRID_CAP).next_rung(),
            5
        );
    }

    #[test]
    fn an_unconfigured_cap_opens_the_ladder_at_the_top() {
        // A billing connector with no hybrid allowance configured reads as zero. Neither
        // constructor may underflow; both must leave the ladder unconsumed so the first decision
        // still has position 1 to offer.
        assert_eq!(
            StaticLadderProgress::seed_for_new_invoice(4, 0).consumed_rungs,
            0
        );
        assert_eq!(
            StaticLadderProgress::seed_for_existing_invoice(4, 0).consumed_rungs,
            0
        );
        assert_eq!(
            StaticLadderProgress::seed_for_existing_invoice(4, 0).next_rung(),
            1
        );
    }

    // ---- persistence ------------------------------------------------------

    #[test]
    fn round_trips_through_json_and_absent_fields_default() {
        let schedule = at_rung(3);
        let encoded = serde_json::to_value(&schedule).expect("serialises");
        let decoded: StaticLadderProgress = serde_json::from_value(encoded).expect("deserialises");
        assert_eq!(decoded, schedule);

        // Invoices already in flight have no `static_ladder_progress` at all.
        let empty: StaticLadderProgress = serde_json::from_value(serde_json::json!({}))
            .expect("absent fields fall back to defaults");
        assert_eq!(empty, StaticLadderProgress::default());
        assert_eq!(empty.consumed_rungs, 0);
        // …and therefore resume at whatever the ladder was already indexed by.
        assert_eq!(empty.next_rung(), 1);
    }
}
