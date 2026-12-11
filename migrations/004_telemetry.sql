-- Schema v4: generic append-only per-app operation telemetry log
CREATE TABLE IF NOT EXISTS telemetry_log (
  id          INTEGER PRIMARY KEY,
  ts          TEXT NOT NULL,
  app         TEXT NOT NULL CHECK (length(trim(app)) > 0),
  op          TEXT NOT NULL CHECK (length(trim(op)) > 0),
  scope       TEXT NOT NULL DEFAULT '',
  duration_ms INTEGER NOT NULL DEFAULT 0,
  data        TEXT NOT NULL DEFAULT '{}' CHECK (json_valid(data))
);

CREATE INDEX IF NOT EXISTS idx_telemetry_app_ts
  ON telemetry_log(app, ts);
CREATE INDEX IF NOT EXISTS idx_telemetry_app_scope_ts
  ON telemetry_log(app, scope, ts);

PRAGMA user_version = 4;
