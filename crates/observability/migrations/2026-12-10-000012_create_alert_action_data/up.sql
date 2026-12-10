CREATE TABLE alert_action_data (
    id               VARCHAR(64) PRIMARY KEY,
    occurrence_id    VARCHAR(64) NOT NULL,
    action_id        VARCHAR(64) NOT NULL,
    action_version   INT         NOT NULL,
    metadata         JSONB       NOT NULL,
    created_at       TIMESTAMP   NOT NULL,
    last_modified_at TIMESTAMP   NOT NULL
);

CREATE UNIQUE INDEX uniq_idx_alert_action_data_occurrence_id_action_id ON alert_action_data (occurrence_id, action_id);
