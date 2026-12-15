-- The rule "the project has a usable image" in one place (`specs/image-builds`, "Project image
-- state"): the latest build of a project that wasn't cancelled decides whether a project that
-- builds its image can start runs.

CREATE FUNCTION decisive_build_id(project UUID) RETURNS UUID
LANGUAGE sql STABLE AS $$
    SELECT id FROM image_builds
    WHERE project_id = project AND state <> 'cancelled'
    ORDER BY number DESC LIMIT 1
$$;

-- Whether a project with image source `source` can start runs, given which sources the instance
-- offers: an explicit image always, the instance default when one is set, a build when builds are
-- enabled and the decisive build succeeded.
CREATE FUNCTION project_image_usable(
    source TEXT, project UUID, default_offered BOOLEAN, builds_enabled BOOLEAN
) RETURNS BOOLEAN
LANGUAGE sql STABLE AS $$
    SELECT CASE source
        WHEN 'image' THEN TRUE
        WHEN 'default' THEN default_offered
        WHEN 'build' THEN builds_enabled AND COALESCE(
            (SELECT b.state = 'succeeded' FROM image_builds b WHERE b.id = decisive_build_id(project)),
            FALSE)
        ELSE FALSE
    END
$$;
