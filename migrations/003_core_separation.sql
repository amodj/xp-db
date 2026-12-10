-- Lossless v2 -> v3 upgrade: decouple core tables from legacy enum tables and app-specific columns.
-- Caller executes this inside a transaction with PRAGMA foreign_keys = OFF, then validates with
-- PRAGMA foreign_key_check after re-enabling foreign keys.

UPDATE memories
SET attrs = json_set(attrs, '$._legacy_scope_hint', scope_hint)
WHERE scope_hint IS NOT NULL AND length(trim(scope_hint)) > 0;

UPDATE memories
SET attrs = json_set(attrs, '$._legacy_session_id', session_id)
WHERE session_id IS NOT NULL AND length(trim(session_id)) > 0;

CREATE TABLE memories_v3 (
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

INSERT INTO memories_v3
  (id, kind, title, body, status, origin, strength, embedding, expires_at, attrs, created_at, updated_at)
SELECT
  id, kind, title, body, status, origin, strength, embedding, expires_at, attrs, created_at, updated_at
FROM memories;

DROP TABLE memories;
ALTER TABLE memories_v3 RENAME TO memories;

CREATE TABLE memory_scopes_v3 (
  memory_id INTEGER NOT NULL REFERENCES memories(id) ON DELETE CASCADE,
  dim       TEXT NOT NULL CHECK (length(trim(dim)) > 0),
  value     TEXT NOT NULL DEFAULT '',
  PRIMARY KEY (memory_id, dim, value)
);
INSERT INTO memory_scopes_v3 (memory_id, dim, value)
SELECT memory_id, dim, value FROM memory_scopes;
DROP TABLE memory_scopes;
ALTER TABLE memory_scopes_v3 RENAME TO memory_scopes;

CREATE TABLE memory_versions_v3 (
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
INSERT INTO memory_versions_v3
  (id, memory_id, title, body, status, strength, attrs, scopes, reason, changed_at)
SELECT
  id, memory_id, title, body, status, strength, attrs, scopes, reason, changed_at
FROM memory_versions;
DROP TABLE memory_versions;
ALTER TABLE memory_versions_v3 RENAME TO memory_versions;

CREATE TABLE events_v3 (
  id        INTEGER PRIMARY KEY,
  ts        TEXT NOT NULL,
  memory_id INTEGER NOT NULL REFERENCES memories(id) ON DELETE CASCADE,
  kind      TEXT NOT NULL,
  context   TEXT NOT NULL DEFAULT '{}' CHECK (json_valid(context))
);
INSERT INTO events_v3 (id, ts, memory_id, kind, context)
SELECT id, ts, memory_id, kind, context FROM events;
DROP TABLE events;
ALTER TABLE events_v3 RENAME TO events;

CREATE TABLE links_v3 (
  from_id INTEGER NOT NULL REFERENCES memories(id) ON DELETE CASCADE,
  to_id   INTEGER NOT NULL REFERENCES memories(id) ON DELETE CASCADE,
  kind    TEXT NOT NULL CHECK (length(trim(kind)) > 0),
  PRIMARY KEY (from_id, to_id, kind)
);
INSERT INTO links_v3 (from_id, to_id, kind)
SELECT from_id, to_id, kind FROM links;
DROP TABLE links;
ALTER TABLE links_v3 RENAME TO links;

CREATE TABLE scope_activity_v3 (
  dim            TEXT NOT NULL CHECK (length(trim(dim)) > 0),
  value          TEXT NOT NULL,
  last_active_at TEXT NOT NULL,
  PRIMARY KEY (dim, value)
);
INSERT INTO scope_activity_v3 (dim, value, last_active_at)
SELECT dim, value, last_active_at FROM scope_activity;
DROP TABLE scope_activity;
ALTER TABLE scope_activity_v3 RENAME TO scope_activity;

CREATE TABLE IF NOT EXISTS app_migrations (
  app_name   TEXT NOT NULL,
  version    INTEGER NOT NULL,
  applied_at TEXT NOT NULL,
  PRIMARY KEY (app_name, version)
);

DROP TABLE IF EXISTS memory_kinds;
DROP TABLE IF EXISTS origins;
DROP TABLE IF EXISTS scope_dims;
DROP TABLE IF EXISTS link_kinds;

CREATE INDEX IF NOT EXISTS idx_memories_status ON memories(status);
CREATE INDEX IF NOT EXISTS idx_scopes_dim_val  ON memory_scopes(dim, value);
CREATE INDEX IF NOT EXISTS idx_events_mem_kind ON events(memory_id, kind, ts);
CREATE INDEX IF NOT EXISTS idx_ext_lookup      ON memory_ext_index(namespace, field, value);

PRAGMA user_version = 3;
