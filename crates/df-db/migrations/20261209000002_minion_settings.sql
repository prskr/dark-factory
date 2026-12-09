-- The instance setting of the factory minion (factory-minion design D11): one row that always
-- exists. NULL provider and model mean the minion is off. The model cannot be removed while the
-- minion uses it.

CREATE TABLE minion_settings (
    id               BOOLEAN PRIMARY KEY DEFAULT true CHECK (id),
    provider_id      UUID,
    model_id         TEXT,
    -- Sent to the model as given; the accepted values depend on the model.
    reasoning_effort TEXT CHECK (reasoning_effort ~ '^[a-z][a-z0-9_-]{0,31}$'),
    updated_at       TIMESTAMPTZ NOT NULL DEFAULT now(),
    CONSTRAINT minion_settings_model_check CHECK ((provider_id IS NULL) = (model_id IS NULL)),
    FOREIGN KEY (provider_id, model_id)
        REFERENCES model_provider_models (provider_id, model_id) ON DELETE RESTRICT
);

INSERT INTO minion_settings (id) VALUES (true);
