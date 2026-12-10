-- Legacy v1 -> v2 bridge: generic application-namespaced memory extensions and stale status
PRAGMA foreign_keys = ON;

INSERT OR IGNORE INTO statuses(name) VALUES ('stale');

CREATE TABLE IF NOT EXISTS ext_namespaces (
  namespace            TEXT PRIMARY KEY,
  indexed_fields_json  TEXT NOT NULL DEFAULT '[]' CHECK (json_valid(indexed_fields_json)),
  policy_json          TEXT NOT NULL DEFAULT '{}' CHECK (json_valid(policy_json)),
  registered_at        TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS memory_ext (
  memory_id   INTEGER NOT NULL REFERENCES memories(id) ON DELETE CASCADE,
  namespace   TEXT NOT NULL REFERENCES ext_namespaces(namespace),
  data        TEXT NOT NULL CHECK (json_valid(data)),
  updated_at  TEXT NOT NULL,
  PRIMARY KEY (memory_id, namespace)
);

CREATE TABLE IF NOT EXISTS memory_ext_index (
  memory_id   INTEGER NOT NULL REFERENCES memories(id) ON DELETE CASCADE,
  namespace   TEXT NOT NULL REFERENCES ext_namespaces(namespace),
  field       TEXT NOT NULL,
  value       TEXT NOT NULL,
  PRIMARY KEY (memory_id, namespace, field, value)
);

CREATE INDEX IF NOT EXISTS idx_ext_lookup
  ON memory_ext_index(namespace, field, value);

PRAGMA user_version = 2;
