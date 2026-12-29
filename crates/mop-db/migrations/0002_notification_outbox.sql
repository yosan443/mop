-- mop SQLite Schema v2: durable notification outbox (M7 R6)
--
-- Stores only identity/counters/timestamps. The webhook endpoint, bearer
-- token reference and payload are intentionally NOT persisted here (the
-- endpoint/secret come from runtime config; the payload is derived from the
-- jobs row at delivery time). last_error only holds a short non-sensitive
-- code (e.g. "http_500"), never a URL or error body.

CREATE TABLE IF NOT EXISTS notification_outbox (
  id              TEXT PRIMARY KEY,
  job_id          TEXT NOT NULL REFERENCES jobs(id),
  attempt_count   INTEGER NOT NULL DEFAULT 0,
  next_attempt_at TEXT,
  last_attempt_at TEXT,
  last_error      TEXT,
  created_at      TEXT NOT NULL
);

CREATE INDEX IF NOT EXISTS idx_notification_outbox_due
  ON notification_outbox(next_attempt_at);
