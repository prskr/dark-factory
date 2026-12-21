-- The mistral-vibe harness (mistral-vibe-harness design D3): a persona can use Mistral Vibe.
ALTER TABLE personas DROP CONSTRAINT personas_harness_check;
ALTER TABLE personas
    ADD CONSTRAINT personas_harness_check CHECK (harness IN ('claude-code', 'opencode', 'mistral-vibe'));
