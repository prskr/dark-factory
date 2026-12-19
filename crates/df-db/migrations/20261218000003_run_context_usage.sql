-- The latest context window fill the harness reported for a run (acp-context-usage-bar design D3):
-- tokens used and the window size. NULL for a run without a report.
ALTER TABLE runs ADD COLUMN context_used BIGINT, ADD COLUMN context_size BIGINT;
