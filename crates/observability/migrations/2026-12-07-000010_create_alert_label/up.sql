CREATE TABLE alert_label (
    occurrence_id VARCHAR(64) NOT NULL,
    rule_id       VARCHAR(64) NOT NULL,
    key           VARCHAR(64) NOT NULL,
    value         TEXT        NOT NULL,
    created_at    TIMESTAMP   NOT NULL,
    PRIMARY KEY (occurrence_id, key)
);
