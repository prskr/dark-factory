-- Strategy of the continuation summary per project (better-continuation-summary design D5).
ALTER TABLE projects ADD COLUMN continuation_summary TEXT NOT NULL DEFAULT 'mechanical'
    CHECK (continuation_summary IN ('mechanical', 'minion'));
