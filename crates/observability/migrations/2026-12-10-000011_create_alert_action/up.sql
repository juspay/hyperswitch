CREATE TABLE alert_action (
    id          VARCHAR(64) NOT NULL,
    version     INT         NOT NULL,
    rule_id     VARCHAR(64) NOT NULL,
    config      JSONB       NOT NULL,
    status      VARCHAR(32) NOT NULL,
    priority    INT         NOT NULL,
    created_by  VARCHAR(64) NOT NULL,
    created_at  TIMESTAMP   NOT NULL,
    PRIMARY KEY (id, version)
);

CREATE INDEX idx_alert_action_rule_id_id_version ON alert_action (rule_id, id, version DESC);
