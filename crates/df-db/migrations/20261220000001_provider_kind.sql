-- Provider kind (mistral-vibe-harness design D10): the API dialect clients speak to the
-- provider on top of its wire APIs. Existing providers keep `generic`.
ALTER TABLE model_providers
    ADD COLUMN kind TEXT NOT NULL DEFAULT 'generic',
    ADD CONSTRAINT model_providers_kind_check CHECK (kind IN ('generic', 'mistral'));
