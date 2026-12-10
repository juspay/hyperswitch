-- Revenue recovery cards: one row per merchant, payment processor customer and card token.
-- The primary key is the unique index on all three, used to read one card.
CREATE TABLE IF NOT EXISTS revenue_recovery_payment_processor_token (
    merchant_id VARCHAR(64) NOT NULL,
    payment_processor_customer_id VARCHAR(255) NOT NULL,
    payment_processor_token VARCHAR(255) NOT NULL,
    payment_instrument_metadata JSONB,
    last_transaction_details JSONB,
    is_default BOOLEAN NOT NULL DEFAULT FALSE,
    created_at TIMESTAMP NOT NULL DEFAULT now(),
    modified_at TIMESTAMP NOT NULL DEFAULT now(),
    PRIMARY KEY (merchant_id, payment_processor_customer_id, payment_processor_token)
);

-- Lists a customer's cards.
CREATE INDEX IF NOT EXISTS merchant_id_payment_processor_customer_id_index
ON revenue_recovery_payment_processor_token (merchant_id, payment_processor_customer_id);
