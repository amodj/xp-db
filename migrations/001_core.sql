-- Fresh core schema (user_version = 4): bare-minimum memory store + generic extensions + telemetry
PRAGMA foreign_keys = ON;

CREATE TABLE memories (
  id         INTEGER PRIMARY KEY,
  kind       TEXT NOT NULL CHECK (length(trim(kind)) > 0),
  title      TEXT NOT NULL,
  body       TEXT NOT NULL,
  status     TEXT NOT NULL DEFAULT 'candidate'
             CHECK (status IN ('candidate', 'active', 'stale', 'faded', 'retired')),
  origin     TEXT NOT NULL CHECK (length(trim(origin)) > 0),
  strength   REAL NOT NULL DEFAULT 1.0,
  embedding  BLOB,
  expires_at TEXT,
  attrs      TEXT NOT NULL DEFAULT '{}' CHECK (json_valid(attrs)),
  created_at TEXT NOT NULL,
  updated_at TEXT NOT NULL
);

CREATE TABLE memory_scopes (
  memory_id INTEGER NOT NULL REFERENCES memories(id) ON DELETE CASCADE,
  dim       TEXT NOT NULL CHECK (length(trim(dim)) > 0),
  value     TEXT NOT NULL DEFAULT '',
  PRIMARY KEY (memory_id, dim, value)
);

CREATE TABLE memory_versions (
  id         INTEGER PRIMARY KEY,
  memory_id  INTEGER NOT NULL REFERENCES memories(id) ON DELETE CASCADE,
  title      TEXT NOT NULL,
  body       TEXT NOT NULL,
  status     TEXT NOT NULL,
  strength   REAL NOT NULL,
  attrs      TEXT NOT NULL,
  scopes     TEXT NOT NULL,
  reason     TEXT,
  changed_at TEXT NOT NULL
);

CREATE TABLE events (
  id        INTEGER PRIMARY KEY,
  ts        TEXT NOT NULL,
  memory_id INTEGER NOT NULL REFERENCES memories(id) ON DELETE CASCADE,
  kind      TEXT NOT NULL,
  context   TEXT NOT NULL DEFAULT '{}' CHECK (json_valid(context))
);

CREATE TABLE links (
  from_id INTEGER NOT NULL REFERENCES memories(id) ON DELETE CASCADE,
  to_id   INTEGER NOT NULL REFERENCES memories(id) ON DELETE CASCADE,
  kind    TEXT NOT NULL CHECK (length(trim(kind)) > 0),
  PRIMARY KEY (from_id, to_id, kind)
);

CREATE TABLE scope_activity (
  dim            TEXT NOT NULL CHECK (length(trim(dim)) > 0),
  value          TEXT NOT NULL,
  last_active_at TEXT NOT NULL,
  PRIMARY KEY (dim, value)
);

CREATE TABLE ext_namespaces (
  namespace            TEXT PRIMARY KEY,
  indexed_fields_json  TEXT NOT NULL DEFAULT '[]' CHECK (json_valid(indexed_fields_json)),
  policy_json          TEXT NOT NULL DEFAULT '{}' CHECK (json_valid(policy_json)),
  registered_at        TEXT NOT NULL
);

CREATE TABLE memory_ext (
  memory_id   INTEGER NOT NULL REFERENCES memories(id) ON DELETE CASCADE,
  namespace   TEXT NOT NULL REFERENCES ext_namespaces(namespace),
  data        TEXT NOT NULL CHECK (json_valid(data)),
  updated_at  TEXT NOT NULL,
  PRIMARY KEY (memory_id, namespace)
);

CREATE TABLE memory_ext_index (
  memory_id   INTEGER NOT NULL REFERENCES memories(id) ON DELETE CASCADE,
  namespace   TEXT NOT NULL REFERENCES ext_namespaces(namespace),
  field       TEXT NOT NULL,
  value       TEXT NOT NULL,
  PRIMARY KEY (memory_id, namespace, field, value)
);

CREATE TABLE app_migrations (
  app_name   TEXT NOT NULL,
  version    INTEGER NOT NULL,
  applied_at TEXT NOT NULL,
  PRIMARY KEY (app_name, version)
);

CREATE TABLE telemetry_log (
  id          INTEGER PRIMARY KEY,
  ts          TEXT NOT NULL,
  app         TEXT NOT NULL CHECK (length(trim(app)) > 0),
  op          TEXT NOT NULL CHECK (length(trim(op)) > 0),
  scope       TEXT NOT NULL DEFAULT '',
  duration_ms INTEGER NOT NULL DEFAULT 0,
  data        TEXT NOT NULL DEFAULT '{}' CHECK (json_valid(data))
);

CREATE INDEX idx_memories_status      ON memories(status);
CREATE INDEX idx_scopes_dim_val       ON memory_scopes(dim, value);
CREATE INDEX idx_events_mem_kind      ON events(memory_id, kind, ts);
CREATE INDEX idx_ext_lookup           ON memory_ext_index(namespace, field, value);
CREATE INDEX idx_telemetry_app_ts     ON telemetry_log(app, ts);
CREATE INDEX idx_telemetry_app_scope_ts ON telemetry_log(app, scope, ts);

PRAGMA user_version = 4;
