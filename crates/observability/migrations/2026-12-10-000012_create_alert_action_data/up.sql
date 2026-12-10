CREATE TABLE alert_action_data (
    occurrence_id    VARCHAR(64) NOT NULL,
    action_id        VARCHAR(64) NOT NULL,
    action_version   INT         NOT NULL,
    metadata         JSONB       NOT NULL,
    created_at       TIMESTAMP   NOT NULL,
    last_modified_at TIMESTAMP   NOT NULL,
    PRIMARY KEY (occurrence_id, action_id)
);
