CREATE TABLE alert_occurrence (
    id               VARCHAR(64) PRIMARY KEY,
    rule_id          VARCHAR(64) NOT NULL,
    severity         VARCHAR(32) NOT NULL,
    occurrence_data  JSONB       NOT NULL,
    created_at       TIMESTAMP   NOT NULL,
    last_modified_at TIMESTAMP   NOT NULL
);

CREATE INDEX idx_alert_occurrence_rule_id ON alert_occurrence (rule_id);
