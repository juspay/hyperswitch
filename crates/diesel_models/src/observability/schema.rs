// @generated automatically by Diesel CLI.

diesel::table! {
    alert_action (id) {
        #[max_length = 64]
        id -> Varchar,
        #[max_length = 64]
        alert_action_id -> Varchar,
        version -> Int4,
        #[max_length = 64]
        rule_id -> Varchar,
        config -> Jsonb,
        #[max_length = 32]
        status -> Varchar,
        priority -> Int4,
        #[max_length = 64]
        created_by -> Varchar,
        created_at -> Timestamp,
    }
}

diesel::table! {
    alert_action_data (id) {
        #[max_length = 64]
        id -> Varchar,
        #[max_length = 64]
        occurrence_id -> Varchar,
        #[max_length = 64]
        action_id -> Varchar,
        action_version -> Int4,
        metadata -> Jsonb,
        created_at -> Timestamp,
        last_modified_at -> Timestamp,
    }
}

diesel::table! {
    alert_blacklist (rule_id, merchant_id, profile_id) {
        rule_id -> Text,
        merchant_id -> Text,
        profile_id -> Text,
        reason -> Text,
        created_by -> Text,
        last_updated_at -> Timestamp,
        is_deleted -> Bool,
    }
}

diesel::table! {
    alert_blacklist_write_lock (lock_key) {
        lock_key -> Int2,
    }
}

diesel::table! {
    alert_dictionary (name, key) {
        name -> Text,
        key -> Text,
        product -> Text,
        values -> Text,
        metadata -> Text,
        updated_by -> Text,
        last_updated_at -> Timestamp,
    }
}

diesel::table! {
    alert_label (occurrence_id, key) {
        #[max_length = 64]
        occurrence_id -> Varchar,
        #[max_length = 64]
        rule_id -> Varchar,
        #[max_length = 64]
        key -> Varchar,
        value -> Text,
        created_at -> Timestamp,
    }
}

diesel::table! {
    alert_lifecycle_events (alert_key) {
        #[max_length = 32]
        alert_key -> Varchar,
        detector -> Text,
        merchant_id -> Text,
        profile_id -> Text,
        state -> Text,
        first_seen -> Timestamp,
        last_seen -> Timestamp,
        recovered_at -> Timestamp,
        runs -> Int8,
        severity -> Text,
        sr -> Float8,
        failed -> Int8,
        total -> Int8,
        connector -> Text,
        notified_at -> Timestamp,
        ts_slack -> Text,
        sent -> Bool,
        last_updated_at -> Timestamp,
    }
}

diesel::table! {
    alert_metadata (id) {
        id -> Text,
        metadata -> Text,
        snooze -> Text,
        updated_by -> Text,
        last_updated_at -> Timestamp,
    }
}

diesel::table! {
    alert_occurrence (id) {
        #[max_length = 64]
        id -> Varchar,
        #[max_length = 64]
        rule_id -> Varchar,
        #[max_length = 32]
        severity -> Varchar,
        occurrence_data -> Jsonb,
        created_at -> Timestamp,
        last_modified_at -> Timestamp,
    }
}

diesel::table! {
    alert_rule (id) {
        #[max_length = 64]
        id -> Varchar,
        #[max_length = 255]
        name -> Varchar,
        #[max_length = 32]
        status -> Varchar,
        alerts_configuration -> Jsonb,
        next_run_at -> Timestamp,
        created_at -> Timestamp,
        last_modified_at -> Timestamp,
    }
}

diesel::table! {
    alert_rule_toggles (rule_id) {
        rule_id -> Text,
        is_enabled -> Bool,
        updated_by -> Text,
        last_updated_at -> Timestamp,
    }
}

diesel::table! {
    alerts_dicts (id) {
        id -> Uuid,
        #[max_length = 64]
        name -> Varchar,
        #[max_length = 255]
        key_ -> Varchar,
        product -> Nullable<Json>,
        values_ -> Nullable<Json>,
        ts_created -> Nullable<Timestamp>,
        is_enabled -> Nullable<Bool>,
        #[max_length = 64]
        username -> Nullable<Varchar>,
        metadata -> Nullable<Json>,
    }
}

diesel::table! {
    alerts_info (id) {
        #[max_length = 64]
        id -> Varchar,
        #[max_length = 64]
        name -> Varchar,
        #[max_length = 64]
        product -> Varchar,
        #[max_length = 255]
        dimensions -> Nullable<Varchar>,
        period -> Nullable<Int4>,
        #[max_length = 64]
        default_channel -> Nullable<Varchar>,
        default_critical -> Nullable<Bool>,
        blacklist -> Nullable<Json>,
        snooze -> Nullable<Json>,
        history_window -> Nullable<Int4>,
        thresholds -> Nullable<Json>,
        metadata -> Nullable<Json>,
        is_enabled -> Nullable<Bool>,
        comments -> Nullable<Json>,
        call_period -> Nullable<Int4>,
        #[max_length = 64]
        author -> Nullable<Varchar>,
        #[max_length = 64]
        approver -> Nullable<Varchar>,
        last_updated_at -> Nullable<Timestamp>,
    }
}

diesel::table! {
    alerts_intermediate (id_intermediate) {
        id_intermediate -> Uuid,
        id -> Nullable<Uuid>,
        #[max_length = 64]
        name -> Varchar,
        #[max_length = 64]
        product -> Varchar,
        dimensions -> Nullable<Jsonb>,
        #[max_length = 255]
        ts_slack -> Nullable<Varchar>,
        ts_alert -> Nullable<Timestamp>,
        latest_ts_alert -> Nullable<Timestamp>,
        max_duration -> Nullable<Int4>,
        other_metrics -> Nullable<Jsonb>,
        metadata -> Nullable<Jsonb>,
        metadata_alert_details -> Nullable<Jsonb>,
        rca_metadata -> Nullable<Jsonb>,
        #[max_length = 64]
        group_id -> Varchar,
        #[max_length = 64]
        priority -> Nullable<Varchar>,
        last_updated_at -> Nullable<Timestamp>,
        recovered_ts -> Nullable<Timestamp>,
    }
}

diesel::table! {
    alerts_intermediate_xyne (id_intermediate) {
        id_intermediate -> Uuid,
        id -> Nullable<Uuid>,
        #[max_length = 64]
        name -> Varchar,
        #[max_length = 64]
        product -> Varchar,
        dimensions -> Nullable<Jsonb>,
        #[max_length = 255]
        ts_slack -> Nullable<Varchar>,
        ts_alert -> Nullable<Timestamp>,
        latest_ts_alert -> Nullable<Timestamp>,
        max_duration -> Nullable<Int4>,
        other_metrics -> Nullable<Jsonb>,
        metadata -> Nullable<Jsonb>,
        metadata_alert_details -> Nullable<Jsonb>,
        rca_metadata -> Nullable<Jsonb>,
        #[max_length = 64]
        group_id -> Varchar,
        #[max_length = 64]
        priority -> Nullable<Varchar>,
        last_updated_at -> Nullable<Timestamp>,
        recovered_ts -> Nullable<Timestamp>,
    }
}

diesel::table! {
    alerts_main (id) {
        id -> Uuid,
        #[max_length = 64]
        name -> Varchar,
        #[max_length = 64]
        product -> Varchar,
        dimensions -> Nullable<Json>,
        #[max_length = 255]
        ts_slack -> Nullable<Varchar>,
        ts_alert -> Nullable<Timestamp>,
        duration -> Nullable<Int4>,
        sent -> Nullable<Bool>,
        critical -> Nullable<Bool>,
        rca_metadata -> Nullable<Jsonb>,
        metadata -> Nullable<Json>,
        last_updated_at -> Nullable<Timestamp>,
    }
}

diesel::table! {
    alerts_main_xyne (id) {
        id -> Uuid,
        #[max_length = 64]
        name -> Varchar,
        #[max_length = 64]
        product -> Varchar,
        dimensions -> Nullable<Json>,
        #[max_length = 255]
        ts_slack -> Nullable<Varchar>,
        ts_alert -> Nullable<Timestamp>,
        duration -> Nullable<Int4>,
        sent -> Nullable<Bool>,
        critical -> Nullable<Bool>,
        rca_metadata -> Nullable<Jsonb>,
        metadata -> Nullable<Json>,
        last_updated_at -> Nullable<Timestamp>,
    }
}

diesel::table! {
    merchants_alert_external (id_merchant_table) {
        id -> Nullable<Uuid>,
        id_merchant_table -> Uuid,
        id_intermediate -> Nullable<Uuid>,
        #[max_length = 64]
        name -> Varchar,
        #[max_length = 64]
        product -> Varchar,
        #[max_length = 64]
        merchant_id -> Varchar,
        dimensions -> Nullable<Jsonb>,
        auxiliary_dimensions -> Nullable<Jsonb>,
        current_metric -> Float8,
        expected_metric -> Float8,
        #[max_length = 255]
        attribution -> Nullable<Varchar>,
        max_duration -> Int4,
        start_time -> Timestamp,
        is_visible -> Bool,
        recovered_ts -> Nullable<Timestamp>,
        #[max_length = 255]
        ts_slack -> Varchar,
        ts_alert -> Timestamp,
        latest_ts_alert -> Nullable<Timestamp>,
        last_updated_at -> Nullable<Timestamp>,
        slack_info -> Nullable<Jsonb>,
        communication_info -> Nullable<Jsonb>,
        metadata -> Nullable<Jsonb>,
        metadata_alert_details -> Nullable<Jsonb>,
        #[max_length = 64]
        priority -> Nullable<Varchar>,
        #[max_length = 64]
        tenant_id -> Nullable<Varchar>,
    }
}

diesel::table! {
    merchants_alert_external_config (name, product) {
        #[max_length = 64]
        name -> Varchar,
        #[max_length = 64]
        product -> Varchar,
        #[max_length = 64]
        category -> Nullable<Varchar>,
        is_enabled -> Nullable<Bool>,
        metadata -> Nullable<Jsonb>,
        last_updated_at -> Nullable<Timestamp>,
    }
}

diesel::table! {
    merchants_alert_external_dimension (id_merchant_table) {
        id -> Nullable<Uuid>,
        id_merchant_table -> Uuid,
        id_intermediate -> Nullable<Uuid>,
        #[max_length = 64]
        name -> Varchar,
        #[max_length = 64]
        product -> Varchar,
        #[max_length = 64]
        dimension_key -> Varchar,
        #[max_length = 255]
        dimension_value -> Varchar,
        dimensions -> Nullable<Jsonb>,
        auxiliary_dimensions -> Nullable<Jsonb>,
        current_metric -> Float8,
        expected_metric -> Float8,
        #[max_length = 255]
        attribution -> Nullable<Varchar>,
        max_duration -> Int4,
        is_visible -> Bool,
        start_time -> Timestamp,
        recovered_ts -> Nullable<Timestamp>,
        #[max_length = 255]
        ts_slack -> Nullable<Varchar>,
        ts_alert -> Timestamp,
        latest_ts_alert -> Nullable<Timestamp>,
        last_updated_at -> Nullable<Timestamp>,
        slack_info -> Nullable<Jsonb>,
        communication_info -> Nullable<Jsonb>,
        metadata -> Nullable<Jsonb>,
        metadata_alert_details -> Nullable<Jsonb>,
        #[max_length = 64]
        priority -> Nullable<Varchar>,
        #[max_length = 64]
        tenant_id -> Nullable<Varchar>,
    }
}

diesel::table! {
    merchants_alert_external_xyne (id_merchant_table) {
        id -> Nullable<Uuid>,
        id_merchant_table -> Uuid,
        id_intermediate -> Nullable<Uuid>,
        #[max_length = 64]
        name -> Varchar,
        #[max_length = 64]
        product -> Varchar,
        #[max_length = 64]
        merchant_id -> Varchar,
        dimensions -> Nullable<Jsonb>,
        auxiliary_dimensions -> Nullable<Jsonb>,
        current_metric -> Float8,
        expected_metric -> Float8,
        #[max_length = 255]
        attribution -> Nullable<Varchar>,
        max_duration -> Int4,
        start_time -> Timestamp,
        is_visible -> Bool,
        recovered_ts -> Nullable<Timestamp>,
        #[max_length = 255]
        ts_slack -> Varchar,
        ts_alert -> Timestamp,
        latest_ts_alert -> Nullable<Timestamp>,
        last_updated_at -> Nullable<Timestamp>,
        slack_info -> Nullable<Jsonb>,
        communication_info -> Nullable<Jsonb>,
        metadata -> Nullable<Jsonb>,
        metadata_alert_details -> Nullable<Jsonb>,
        #[max_length = 64]
        priority -> Nullable<Varchar>,
        #[max_length = 64]
        tenant_id -> Nullable<Varchar>,
    }
}

diesel::table! {
    notification_reads (user_name) {
        #[max_length = 255]
        user_name -> Varchar,
        last_read_at -> Timestamp,
    }
}

diesel::table! {
    success_rate_threshold_overrides (name, product, merchant_id, profile_id) {
        name -> Text,
        product -> Text,
        merchant_id -> Text,
        profile_id -> Text,
        min_volume -> Nullable<Float8>,
        min_impacted_volume -> Nullable<Float8>,
        tolerance -> Nullable<Float8>,
        diff_threshold -> Nullable<Float8>,
        updated_by -> Text,
        last_updated_at -> Timestamp,
        is_deleted -> Bool,
    }
}

diesel::joinable!(alerts_intermediate -> alerts_main (id));
diesel::joinable!(alerts_intermediate_xyne -> alerts_main_xyne (id));
diesel::joinable!(merchants_alert_external -> alerts_main (id));
diesel::joinable!(merchants_alert_external_dimension -> alerts_main (id));
diesel::joinable!(merchants_alert_external_xyne -> alerts_main_xyne (id));

diesel::allow_tables_to_appear_in_same_query!(
    alert_action,
    alert_action_data,
    alert_blacklist,
    alert_blacklist_write_lock,
    alert_dictionary,
    alert_label,
    alert_lifecycle_events,
    alert_metadata,
    alert_occurrence,
    alert_rule,
    alert_rule_toggles,
    alerts_dicts,
    alerts_info,
    alerts_intermediate,
    alerts_intermediate_xyne,
    alerts_main,
    alerts_main_xyne,
    merchants_alert_external,
    merchants_alert_external_config,
    merchants_alert_external_dimension,
    merchants_alert_external_xyne,
    notification_reads,
    success_rate_threshold_overrides,
);
