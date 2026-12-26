-- Sidecar scratch size limit (change `sidecar-scratch-size-limit`, design D5): the ephemeral
-- storage limit of a stored sidecar becomes its scratch size limit when the sidecar has a
-- scratch path, and is dropped otherwise. `runs.sidecars` keeps what a run was created with.

UPDATE project_sidecars
SET definition = CASE
    WHEN NULLIF(definition ->> 'scratch_path', '') IS NOT NULL THEN
        jsonb_set(
            definition #- '{resources,limits,ephemeral-storage}',
            '{scratch_size_limit}',
            definition #> '{resources,limits,ephemeral-storage}'
        )
    ELSE
        definition #- '{resources,limits,ephemeral-storage}'
END
WHERE definition #> '{resources,limits}' ? 'ephemeral-storage';
