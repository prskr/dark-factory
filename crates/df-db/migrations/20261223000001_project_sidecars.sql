-- Sidecar services (change `sidecar-services`, design D1, D3, D17).

-- The sidecars of a project, in start order. `definition` is a `df_core::sidecar::SidecarSpec`;
-- only `df-core` checks its content.
CREATE TABLE project_sidecars (
    project_id uuid    NOT NULL REFERENCES projects (id) ON DELETE CASCADE,
    name       text    NOT NULL,
    position   integer NOT NULL,
    definition jsonb   NOT NULL,
    PRIMARY KEY (project_id, name)
);

-- The project's sidecars when the run was created; empty for chat runs.
ALTER TABLE runs ADD COLUMN sidecars jsonb NOT NULL DEFAULT '[]';
-- The base branch commit the run's sidecar files are read at; NULL until resolved.
ALTER TABLE runs ADD COLUMN sidecar_files_commit text;
