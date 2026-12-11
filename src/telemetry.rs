use crate::db::now_iso;
use rusqlite::{params, types::Value as SqlValue, Connection};
use serde::{Deserialize, Serialize};
use serde_json::Value;

/// Single append-only telemetry record owned by an application (`app`).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct TelemetryEntry {
    pub id: i64,
    pub ts: String,
    pub app: String,
    pub op: String,
    pub scope: String,
    pub duration_ms: i64,
    pub data: Value,
}

/// Filter parameters for [`query_telemetry`].
#[derive(Debug, Clone, Default)]
pub struct TelemetryQuery<'a> {
    pub app: &'a str,
    pub op: Option<&'a str>,
    pub scope: Option<&'a str>,
    pub since_ts: Option<&'a str>,
    pub limit: Option<usize>,
}

/// Append a telemetry record for `app` and `op` with the current UTC timestamp.
pub fn record_telemetry(
    conn: &Connection,
    app: &str,
    op: &str,
    scope: &str,
    duration_ms: i64,
    data: &Value,
) -> Result<i64, String> {
    record_telemetry_at(conn, &now_iso(), app, op, scope, duration_ms, data)
}

/// Append a telemetry record with an explicit ISO-8601 UTC timestamp `ts`.
pub fn record_telemetry_at(
    conn: &Connection,
    ts: &str,
    app: &str,
    op: &str,
    scope: &str,
    duration_ms: i64,
    data: &Value,
) -> Result<i64, String> {
    let app = app.trim();
    let op = op.trim();
    if app.is_empty() {
        return Err("telemetry app cannot be empty".to_string());
    }
    if op.is_empty() {
        return Err("telemetry op cannot be empty".to_string());
    }
    let data_str = serde_json::to_string(data)
        .map_err(|e| format!("Failed to serialize telemetry data: {}", e))?;
    conn.execute(
        "INSERT INTO telemetry_log (ts, app, op, scope, duration_ms, data)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
        params![ts, app, op, scope, duration_ms.max(0), data_str],
    )
    .map_err(|e| format!("Failed to insert telemetry record: {}", e))?;
    Ok(conn.last_insert_rowid())
}

/// Query telemetry entries for `q.app`, ordered newest-first (`ts DESC, id DESC`).
pub fn query_telemetry(
    conn: &Connection,
    q: &TelemetryQuery<'_>,
) -> Result<Vec<TelemetryEntry>, String> {
    let app = q.app.trim();
    if app.is_empty() {
        return Err("telemetry query app cannot be empty".to_string());
    }

    let mut sql = String::from(
        "SELECT id, ts, app, op, scope, duration_ms, data
         FROM telemetry_log
         WHERE app = ?",
    );
    let mut bind: Vec<SqlValue> = vec![SqlValue::Text(app.to_string())];

    if let Some(op) = q.op {
        sql.push_str(" AND op = ?");
        bind.push(SqlValue::Text(op.to_string()));
    }
    if let Some(scope) = q.scope {
        sql.push_str(" AND scope = ?");
        bind.push(SqlValue::Text(scope.to_string()));
    }
    if let Some(since_ts) = q.since_ts {
        sql.push_str(" AND ts >= ?");
        bind.push(SqlValue::Text(since_ts.to_string()));
    }

    sql.push_str(" ORDER BY ts DESC, id DESC");

    if let Some(limit) = q.limit {
        sql.push_str(" LIMIT ?");
        bind.push(SqlValue::Integer(limit as i64));
    }

    let mut stmt = conn
        .prepare(&sql)
        .map_err(|e| format!("Failed to prepare telemetry query: {}", e))?;
    let rows = stmt
        .query_map(rusqlite::params_from_iter(bind), |row| {
            let data_raw: String = row.get(6)?;
            let data = serde_json::from_str(&data_raw).unwrap_or(Value::Object(Default::default()));
            Ok(TelemetryEntry {
                id: row.get(0)?,
                ts: row.get(1)?,
                app: row.get(2)?,
                op: row.get(3)?,
                scope: row.get(4)?,
                duration_ms: row.get(5)?,
                data,
            })
        })
        .map_err(|e| format!("Failed to query telemetry_log: {}", e))?;

    let mut out = Vec::new();
    for r in rows {
        out.push(r.map_err(|e| format!("Failed to decode telemetry row: {}", e))?);
    }
    Ok(out)
}

/// Delete telemetry rows belonging strictly to `app` (and optionally a single `scope`).
/// Never modifies memories or any other app's telemetry.
pub fn clear_telemetry(conn: &Connection, app: &str, scope: Option<&str>) -> Result<usize, String> {
    let app = app.trim();
    if app.is_empty() {
        return Err("telemetry clear app cannot be empty".to_string());
    }
    let deleted = match scope {
        Some(sc) => conn.execute(
            "DELETE FROM telemetry_log WHERE app = ?1 AND scope = ?2",
            params![app, sc],
        ),
        None => conn.execute("DELETE FROM telemetry_log WHERE app = ?1", params![app]),
    }
    .map_err(|e| format!("Failed to clear telemetry for '{}': {}", app, e))?;
    Ok(deleted)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::migrate::{open, open_in_memory, CORE_SCHEMA_VERSION};
    use serde_json::json;

    #[test]
    fn fresh_db_is_v4_and_isolates_apps_and_filters() {
        let conn = open_in_memory().unwrap();
        let uv: i64 = conn
            .query_row("PRAGMA user_version", [], |r| r.get(0))
            .unwrap();
        assert_eq!(uv, CORE_SCHEMA_VERSION);
        assert_eq!(uv, 4);

        record_telemetry_at(
            &conn,
            "2026-12-01T10:00:00Z",
            "patina",
            "scan",
            "",
            120,
            &json!({"sessions_scanned": 2}),
        )
        .unwrap();
        record_telemetry_at(
            &conn,
            "2026-12-05T10:00:00Z",
            "patina",
            "render",
            "libkvc",
            15,
            &json!({"rendered_tokens": 420}),
        )
        .unwrap();
        record_telemetry_at(
            &conn,
            "2026-12-06T10:00:00Z",
            "graft",
            "ask_local",
            "libkvc",
            850,
            &json!({"cached_tokens": 5000}),
        )
        .unwrap();
        record_telemetry_at(
            &conn,
            "2026-12-07T10:00:00Z",
            "graft",
            "context",
            "patina",
            36,
            &json!({"delivered_tokens": 1200}),
        )
        .unwrap();

        let pat_all = query_telemetry(
            &conn,
            &TelemetryQuery {
                app: "patina",
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(pat_all.len(), 2);
        assert_eq!(pat_all[0].op, "render");
        assert_eq!(pat_all[1].op, "scan");

        let graft_since = query_telemetry(
            &conn,
            &TelemetryQuery {
                app: "graft",
                since_ts: Some("2026-12-06T12:00:00Z"),
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(graft_since.len(), 1);
        assert_eq!(graft_since[0].scope, "patina");

        let graft_limited = query_telemetry(
            &conn,
            &TelemetryQuery {
                app: "graft",
                limit: Some(1),
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(graft_limited.len(), 1);
        assert_eq!(graft_limited[0].op, "context");

        // Clearing patina telemetry must leave graft telemetry untouched.
        let cleared = clear_telemetry(&conn, "patina", None).unwrap();
        assert_eq!(cleared, 2);
        assert!(query_telemetry(
            &conn,
            &TelemetryQuery {
                app: "patina",
                ..Default::default()
            }
        )
        .unwrap()
        .is_empty());
        assert_eq!(
            query_telemetry(
                &conn,
                &TelemetryQuery {
                    app: "graft",
                    ..Default::default()
                }
            )
            .unwrap()
            .len(),
            2
        );

        // Scope-filtered clear only removes that scope.
        let cleared_scope = clear_telemetry(&conn, "graft", Some("libkvc")).unwrap();
        assert_eq!(cleared_scope, 1);
        let remaining = query_telemetry(
            &conn,
            &TelemetryQuery {
                app: "graft",
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(remaining.len(), 1);
        assert_eq!(remaining[0].scope, "patina");
    }

    #[test]
    fn migrates_v3_database_to_v4_losslessly() {
        let tmp = std::env::temp_dir().join(format!("xp_db_v3_to_v4_{}.db", std::process::id()));
        let _ = std::fs::remove_file(&tmp);

        {
            let conn = Connection::open(&tmp).unwrap();
            conn.execute_batch(
                "CREATE TABLE memories (
                   id INTEGER PRIMARY KEY,
                   kind TEXT NOT NULL,
                   title TEXT NOT NULL,
                   body TEXT NOT NULL,
                   status TEXT NOT NULL DEFAULT 'active',
                   origin TEXT NOT NULL,
                   strength REAL NOT NULL DEFAULT 1.0,
                   embedding BLOB,
                   expires_at TEXT,
                   attrs TEXT NOT NULL DEFAULT '{}',
                   created_at TEXT NOT NULL,
                   updated_at TEXT NOT NULL
                 );
                 CREATE TABLE memory_scopes (
                   memory_id INTEGER NOT NULL REFERENCES memories(id) ON DELETE CASCADE,
                   dim TEXT NOT NULL,
                   value TEXT NOT NULL DEFAULT '',
                   PRIMARY KEY (memory_id, dim, value)
                 );
                 INSERT INTO memories (id, kind, title, body, status, origin, strength, attrs, created_at, updated_at)
                 VALUES (1, 'decision', 'Keep v3 row', 'Must survive v4 migration.', 'active', 'user', 1.0, '{}', '2026-12-01T00:00:00Z', '2026-12-01T00:00:00Z');
                 PRAGMA user_version = 3;",
            )
            .unwrap();
        }

        let conn = open(&tmp).unwrap();
        let uv: i64 = conn
            .query_row("PRAGMA user_version", [], |r| r.get(0))
            .unwrap();
        assert_eq!(uv, 4);

        let title: String = conn
            .query_row("SELECT title FROM memories WHERE id = 1", [], |r| r.get(0))
            .unwrap();
        assert_eq!(title, "Keep v3 row");

        let id =
            record_telemetry(&conn, "graft", "sync", "demo", 42, &json!({"ok": true})).unwrap();
        assert!(id > 0);

        let _ = std::fs::remove_file(&tmp);
    }
}
