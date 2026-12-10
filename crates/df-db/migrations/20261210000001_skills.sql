-- Skills (iter4-skills design D2): instance skills with versions, their assignment to personas and
-- projects, and the snapshot of the skills a run got. Built-in skills are not rows: they ship in
-- the binary.

CREATE TABLE skills (
    id         UUID PRIMARY KEY,
    -- Never changes after creation: it is the directory name and other text refers to it.
    name       TEXT NOT NULL UNIQUE CHECK (name ~ '^[a-z0-9]+(-[a-z0-9]+)*$' AND length(name) <= 64),
    -- The current version: the highest number in `skill_versions`.
    version    INTEGER NOT NULL CHECK (version >= 1),
    created_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    updated_at TIMESTAMPTZ NOT NULL DEFAULT now()
);

CREATE TABLE skill_versions (
    skill_id    UUID NOT NULL REFERENCES skills(id) ON DELETE CASCADE,
    version     INTEGER NOT NULL CHECK (version >= 1),
    description TEXT NOT NULL,
    body        TEXT NOT NULL,
    -- [{"path", "content", "executable"}]
    files       JSONB NOT NULL DEFAULT '[]',
    -- Display name of the author at the time of the save.
    created_by  TEXT NOT NULL,
    created_at  TIMESTAMPTZ NOT NULL DEFAULT now(),
    PRIMARY KEY (skill_id, version)
);

CREATE TABLE persona_skills (
    persona_id UUID NOT NULL REFERENCES personas(id) ON DELETE CASCADE,
    skill_id   UUID NOT NULL REFERENCES skills(id) ON DELETE CASCADE,
    PRIMARY KEY (persona_id, skill_id)
);

CREATE INDEX persona_skills_skill_idx ON persona_skills (skill_id);

CREATE TABLE project_skills (
    project_id UUID NOT NULL REFERENCES projects(id) ON DELETE CASCADE,
    skill_id   UUID NOT NULL REFERENCES skills(id) ON DELETE CASCADE,
    PRIMARY KEY (project_id, skill_id)
);

CREATE INDEX project_skills_skill_idx ON project_skills (skill_id);

-- The skills a run got, written by the first Assign of the run and read by every later one, so a
-- reconnect gets the same content after an edit, a delete or a release upgrade. Deleted when the
-- run ends. No reference to `skills`: a deleted skill stays in the snapshot.
CREATE TABLE run_skills (
    run_id  UUID NOT NULL REFERENCES runs(id) ON DELETE CASCADE,
    name    TEXT NOT NULL,
    version TEXT NOT NULL,
    -- [{"path", "content", "executable"}]: the rendered SKILL.md and the supporting files.
    files   JSONB NOT NULL,
    PRIMARY KEY (run_id, name)
);
