#![allow(clippy::unwrap_used)]

mod alerts_info {
    use api_models::observability::alert_manager::alerts_info as api;

    use crate::domain_models::alerts_info::AlertsInfo;

    fn request(name: &str, period: Option<i32>) -> api::AlertsInfoCreateRequest {
        serde_json::from_value(serde_json::json!({
            "name": name,
            "product": "payments",
            "period": period,
        }))
        .unwrap()
    }

    #[test]
    fn valid_request_gets_a_generated_id() {
        let alert = AlertsInfo::try_from(request("sr_drop", Some(5))).unwrap();
        assert!(alert.id.starts_with("alert_"));
        assert_eq!(alert.last_updated_at, None);
    }

    #[test]
    fn blank_or_long_name_and_negative_period_are_rejected() {
        assert!(AlertsInfo::try_from(request("  ", None)).is_err());
        assert!(AlertsInfo::try_from(request(&"n".repeat(65), None)).is_err());
        assert!(AlertsInfo::try_from(request("sr_drop", Some(-1))).is_err());
    }
}

mod blacklist {
    use api_models::observability::alert_manager::blacklist as api;

    use crate::domain_models::blacklist::BlacklistEntry;

    #[test]
    fn upsert_trims_the_scope_ids() {
        let entry = BlacklistEntry::try_from(api::BlacklistUpsertRequest {
            rule_id: "all".into(),
            merchant_id: " merchant_1 ".into(),
            profile_id: " profile_1 ".into(),
            reason: String::new(),
            created_by: "dashboard".into(),
        })
        .unwrap();
        assert_eq!(entry.merchant_id, "merchant_1");
        assert_eq!(entry.profile_id, "profile_1");
        assert!(!entry.is_deleted);
    }

    #[test]
    fn blank_keys_and_actor_are_rejected_but_empty_profile_is_valid() {
        let request =
            |rule_id: &str, merchant_id: &str, created_by: &str| api::BlacklistDeleteRequest {
                rule_id: rule_id.into(),
                merchant_id: merchant_id.into(),
                profile_id: String::new(),
                created_by: created_by.into(),
            };
        assert!(BlacklistEntry::try_from(request("all", "  ", "dashboard")).is_err());
        assert!(BlacklistEntry::try_from(request("  ", "merchant", "dashboard")).is_err());
        assert!(BlacklistEntry::try_from(request("all", "merchant", "  ")).is_err());
        let tombstone = BlacklistEntry::try_from(request("all", "merchant", "dashboard")).unwrap();
        assert!(tombstone.is_deleted);
    }
}

mod dictionary {
    use api_models::observability::alert_manager::dictionary as api;

    use crate::domain_models::dictionary::DictionaryEntry;

    fn request(name: &str, key: &str) -> api::DictionaryUpsertRequest {
        api::DictionaryUpsertRequest {
            name: name.into(),
            key: key.into(),
            product: "[]".into(),
            values: "[]".into(),
            metadata: "{}".into(),
            updated_by: "dashboard".into(),
        }
    }

    #[test]
    fn name_and_key_are_trimmed_and_blank_ones_are_rejected() {
        let entry = DictionaryEntry::try_from(request(" dashboard ", " merchant_id ")).unwrap();
        assert_eq!(entry.name, "dashboard");
        assert_eq!(entry.key, "merchant_id");
        assert!(DictionaryEntry::try_from(request("dashboard", "   ")).is_err());
    }
}

mod lifecycle_events {
    use api_models::observability::alert_manager::lifecycle_events as api;
    use time::macros::datetime;

    use crate::{
        domain_models::lifecycle_events::LifecycleEventsBatch,
        errors::alert_manager::AlertManagerError,
    };

    fn event() -> api::LifecycleEventRequest {
        api::LifecycleEventRequest {
            alert_key: "a".repeat(32),
            detector: "webhook_rejected".into(),
            merchant_id: "m1".into(),
            profile_id: String::new(),
            state: "firing".into(),
            first_seen: datetime!(2026-09-15 09:00),
            last_seen: datetime!(2026-09-15 09:45),
            recovered_at: datetime!(1970-01-01 00:00),
            runs: 4,
            severity: "critical".into(),
            sr: 0.0,
            failed: 11,
            total: 10,
            connector: String::new(),
            notified_at: datetime!(2026-09-15 09:45),
            ts_slack: String::new(),
            sent: false,
        }
    }

    fn batch(
        event: api::LifecycleEventRequest,
        version_bump_seconds: i64,
    ) -> api::LifecycleEventsBatchRequest {
        api::LifecycleEventsBatchRequest {
            events: vec![event],
            snapshot_at: datetime!(2026-09-15 08:30),
            version_bump_seconds,
        }
    }

    #[test]
    fn batch_rejects_a_snapshot_time_that_overflows_with_the_version_bump() {
        let request = api::LifecycleEventsBatchRequest {
            events: Vec::new(),
            snapshot_at: time::PrimitiveDateTime::MAX,
            version_bump_seconds: 1,
        };
        let error = LifecycleEventsBatch::try_from_request(request, datetime!(2026-09-15 09:45))
            .err()
            .unwrap();
        assert!(matches!(
            error.current_context(),
            AlertManagerError::InvalidRequest
        ));
    }

    #[test]
    fn batch_sets_the_version_and_the_retention_cutoff() {
        let batch =
            LifecycleEventsBatch::try_from_request(batch(event(), 1), datetime!(2026-09-15 09:45))
                .unwrap();
        assert_eq!(
            batch.events.first().map(|event| event.last_updated_at),
            Some(datetime!(2026-09-15 08:30:01))
        );
        assert_eq!(batch.retention_cutoff, datetime!(2026-06-17 09:45));
    }

    #[test]
    fn invalid_key_state_counters_sr_and_version_bump_are_rejected() {
        let now = datetime!(2026-09-15 09:45);
        let mutations: [fn(&mut api::LifecycleEventRequest); 4] = [
            |event| event.alert_key = "short".into(),
            |event| event.state = "unknown".into(),
            |event| event.failed = -1,
            |event| event.sr = f64::NAN,
        ];
        for mutate in mutations {
            let mut invalid = event();
            mutate(&mut invalid);
            assert!(LifecycleEventsBatch::try_from_request(batch(invalid, 0), now).is_err());
        }
        assert!(LifecycleEventsBatch::try_from_request(batch(event(), 2), now).is_err());
    }
}

mod metadata {
    use api_models::observability::alert_manager::metadata as api;

    use crate::domain_models::metadata::AlertMetadataPatch;

    fn request(snooze: Option<&str>, updated_by: &str) -> api::AlertMetadataPatchRequest {
        api::AlertMetadataPatchRequest {
            metadata: None,
            snooze: snooze.map(Into::into),
            updated_by: updated_by.into(),
        }
    }

    #[test]
    fn id_is_trimmed_and_blank_id_or_actor_is_rejected() {
        let patch =
            AlertMetadataPatch::try_from_request(" alert_1 ".into(), request(None, "dashboard"))
                .unwrap();
        assert_eq!(patch.id, "alert_1");
        assert!(
            AlertMetadataPatch::try_from_request("   ".into(), request(None, "dashboard")).is_err()
        );
        assert!(
            AlertMetadataPatch::try_from_request("alert_1".into(), request(None, "  ")).is_err()
        );
    }

    #[test]
    fn omitted_patch_fields_get_insert_defaults_and_stay_out_of_the_changeset() {
        let patch = AlertMetadataPatch::try_from_request(
            "alert_1".into(),
            request(Some("{\"until\":\"tomorrow\"}"), "dashboard"),
        )
        .unwrap();
        let (new, changeset) = patch.into_storage();
        assert_eq!(new.metadata, "{}");
        assert_eq!(new.snooze, "{\"until\":\"tomorrow\"}");
        assert_eq!(changeset.metadata, None);
    }
}

mod rule_toggles {
    use api_models::observability::alert_manager::rule_toggles as api;

    use crate::domain_models::rule_toggles::RuleToggle;

    fn request(updated_by: &str) -> api::RuleToggleSetRequest {
        api::RuleToggleSetRequest {
            is_enabled: false,
            updated_by: updated_by.into(),
        }
    }

    #[test]
    fn rule_id_is_trimmed_and_blank_rule_id_or_actor_is_rejected() {
        let toggle =
            RuleToggle::try_from_request(" composite_id ".into(), request("dashboard")).unwrap();
        assert_eq!(toggle.rule_id, "composite_id");
        assert!(RuleToggle::try_from_request("   ".into(), request("dashboard")).is_err());
        assert!(RuleToggle::try_from_request("rule".into(), request("   ")).is_err());
    }
}

mod thresholds {
    use api_models::observability::alert_manager::thresholds as api;

    use crate::domain_models::thresholds::ThresholdOverride;

    fn upsert_request(merchant_id: &str, min_volume: Option<f64>) -> api::ThresholdUpsertRequest {
        api::ThresholdUpsertRequest {
            name: "Success-rate drop".into(),
            product: "payments".into(),
            merchant_id: merchant_id.into(),
            profile_id: " profile_123 ".into(),
            min_volume,
            min_impacted_volume: Some(-1.0),
            tolerance: None,
            diff_threshold: None,
            updated_by: "dashboard".into(),
        }
    }

    #[test]
    fn upsert_trims_scope_ids_and_keeps_nullable_values() {
        let threshold =
            ThresholdOverride::try_from(upsert_request(" merchant_123 ", None)).unwrap();
        assert_eq!(threshold.merchant_id, "merchant_123");
        assert_eq!(threshold.profile_id, "profile_123");
        assert_eq!(threshold.min_volume, None);
        assert_eq!(threshold.min_impacted_volume, Some(-1.0));
    }

    #[test]
    fn blank_merchant_and_non_finite_values_are_rejected() {
        assert!(ThresholdOverride::try_from(upsert_request("  ", None)).is_err());
        assert!(ThresholdOverride::try_from(upsert_request("m1", Some(f64::INFINITY))).is_err());
    }

    #[test]
    fn delete_with_blank_actor_is_rejected() {
        let request = api::ThresholdDeleteRequest {
            name: "name".into(),
            product: "product".into(),
            merchant_id: "merchant".into(),
            profile_id: String::new(),
            updated_by: "  ".into(),
        };
        assert!(ThresholdOverride::try_from(request).is_err());
    }
}
