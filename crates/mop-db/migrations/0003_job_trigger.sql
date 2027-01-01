-- Distinguish user-submitted jobs from plugin watcher / automatic jobs.
ALTER TABLE jobs ADD COLUMN trigger TEXT NOT NULL DEFAULT 'manual'
  CHECK (trigger IN ('manual', 'automatic'));

CREATE INDEX IF NOT EXISTS idx_jobs_trigger_created_at ON jobs(trigger, created_at);
