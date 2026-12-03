CREATE TABLE alert_occurrence (
    id               VARCHAR(64) PRIMARY KEY,
    rule_id          VARCHAR(64) NOT NULL,
    severity         VARCHAR(32) NOT NULL,
    annotations      JSONB       NOT NULL DEFAULT '{}',
    metadata         JSONB       NOT NULL DEFAULT '{}',
    created_at       TIMESTAMP   NOT NULL DEFAULT CURRENT_TIMESTAMP,
    last_modified_at TIMESTAMP   NOT NULL DEFAULT CURRENT_TIMESTAMP
);

CREATE INDEX alert_occurrence_created_idx ON alert_occurrence (created_at DESC, id DESC);
CREATE INDEX alert_occurrence_rule_created_idx ON alert_occurrence (rule_id, created_at DESC);
