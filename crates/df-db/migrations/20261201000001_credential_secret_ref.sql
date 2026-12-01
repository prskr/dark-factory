-- A credential reference holds one secret reference (`<scheme>://<path>`, ADR-0065) instead of
-- a Kubernetes Secret name and key. Existing rows address the Kubernetes store.
DO $$
DECLARE bad TEXT;
BEGIN
    SELECT string_agg(name, ', ' ORDER BY name) INTO bad
    FROM credential_refs WHERE secret_key IN ('.', '..');
    IF bad IS NOT NULL THEN
        RAISE EXCEPTION 'credential references with key "." or "..": %; Kubernetes never accepts these keys, change or delete the references, then migrate again', bad;
    END IF;
END $$;

ALTER TABLE credential_refs ADD COLUMN secret_ref TEXT;
UPDATE credential_refs SET secret_ref = 'k8s://' || secret_name || '/' || secret_key;
ALTER TABLE credential_refs
    ALTER COLUMN secret_ref SET NOT NULL,
    ADD CONSTRAINT credential_refs_secret_ref_length CHECK (octet_length(secret_ref) <= 1024),
    DROP COLUMN secret_name,
    DROP COLUMN secret_key;
