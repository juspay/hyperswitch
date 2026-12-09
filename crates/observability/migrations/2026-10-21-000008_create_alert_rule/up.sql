CREATE TABLE alert_rule (
    id                   VARCHAR(64)  PRIMARY KEY,
    name                 VARCHAR(255) NOT NULL,
    status               VARCHAR(32)  NOT NULL,
    alerts_configuration JSONB        NOT NULL,
    next_run_at          TIMESTAMP    NOT NULL,
    created_at           TIMESTAMP    NOT NULL,
    last_modified_at     TIMESTAMP    NOT NULL
);

CREATE INDEX idx_alert_rule_next_run_at ON alert_rule (next_run_at) WHERE status = 'active';
