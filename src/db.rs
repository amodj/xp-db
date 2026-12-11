use chrono::Utc;
use rusqlite::{params, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};
use serde_json::Value;

pub const STATUS_CANDIDATE: &str = "candidate";
pub const STATUS_ACTIVE: &str = "active";
pub const STATUS_STALE: &str = "stale";
pub const STATUS_FADED: &str = "faded";
pub const STATUS_RETIRED: &str = "retired";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ScopeTag {
    pub dim: String,
    pub value: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MemoryRecord {
    pub id: i64,
    pub kind: String,
    pub title: String,
    pub body: String,
    pub status: String,
    pub origin: String,
    pub strength: f64,
    pub expires_at: Option<String>,
    pub attrs: Value,
    pub created_at: String,
    pub updated_at: String,
    pub scopes: Vec<ScopeTag>,
}

#[derive(Debug, Clone)]
pub struct NewMemory {
    pub kind: String,
    pub title: String,
    pub body: String,
    pub status: String,
    pub origin: String,
    pub strength: f64,
    pub attrs: Value,
    pub scopes: Vec<ScopeTag>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LinkRecord {
    pub from_id: i64,
    pub to_id: i64,
    pub kind: String,
}

pub fn now_iso() -> String {
    Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Secs, true)
}

pub fn insert_memory(conn: &mut Connection, mem: &NewMemory) -> Result<i64, String> {
    let tx = conn
        .transaction()
        .map_err(|e| format!("Failed to start transaction: {}", e))?;
    let id = insert_memory_tx(&tx, mem)?;
    tx.commit()
        .map_err(|e| format!("Failed to commit memory insert: {}", e))?;
    Ok(id)
}

pub fn insert_memory_tx(tx: &Connection, mem: &NewMemory) -> Result<i64, String> {
    let ts = now_iso();
    let attrs_str = serde_json::to_string(&mem.attrs)
        .map_err(|e| format!("Failed to serialize attrs: {}", e))?;
    tx.execute(
        "INSERT INTO memories
         (kind, title, body, status, origin, strength, attrs, created_at, updated_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
        params![
            mem.kind,
            mem.title,
            mem.body,
            mem.status,
            mem.origin,
            mem.strength,
            attrs_str,
            ts,
            ts,
        ],
    )
    .map_err(|e| format!("Failed to insert memory: {}", e))?;

    let id = tx.last_insert_rowid();
    let scopes: Vec<ScopeTag> = if mem.scopes.is_empty() {
        vec![ScopeTag {
            dim: "global".to_string(),
            value: String::new(),
        }]
    } else {
        mem.scopes.clone()
    };

    for s in scopes {
        tx.execute(
            "INSERT OR IGNORE INTO memory_scopes (memory_id, dim, value) VALUES (?1, ?2, ?3)",
            params![id, s.dim, s.value],
        )
        .map_err(|e| {
            format!(
                "Failed to insert memory scope ({}, {}): {}",
                s.dim, s.value, e
            )
        })?;
    }

    Ok(id)
}

pub fn get_scopes(conn: &Connection, memory_id: i64) -> Result<Vec<ScopeTag>, String> {
    let mut stmt = conn
        .prepare(
            "SELECT dim, value
             FROM memory_scopes
             WHERE memory_id = ?1
             ORDER BY
               CASE dim
                 WHEN 'global' THEN 0
                 WHEN 'language' THEN 1
                 WHEN 'project' THEN 2
                 WHEN 'task_type' THEN 3
                 ELSE 4
               END ASC,
               dim ASC,
               value ASC",
        )
        .map_err(|e| format!("Failed to prepare get_scopes: {}", e))?;
    let rows = stmt
        .query_map(params![memory_id], |row| {
            Ok(ScopeTag {
                dim: row.get(0)?,
                value: row.get(1)?,
            })
        })
        .map_err(|e| format!("Failed to query scopes: {}", e))?;
    let mut out = Vec::new();
    for r in rows {
        out.push(r.map_err(|e| format!("Failed to read scope row: {}", e))?);
    }
    Ok(out)
}

type RawMemoryRow = (
    i64,
    String,
    String,
    String,
    String,
    String,
    f64,
    Option<String>,
    String,
    String,
    String,
);

pub fn get_memory(conn: &Connection, id: i64) -> Result<Option<MemoryRecord>, String> {
    let row: Option<RawMemoryRow> = conn
        .query_row(
            "SELECT id, kind, title, body, status, origin, strength, expires_at, attrs, created_at, updated_at
             FROM memories WHERE id = ?1",
            params![id],
            |row| {
                Ok((
                    row.get(0)?,
                    row.get(1)?,
                    row.get(2)?,
                    row.get(3)?,
                    row.get(4)?,
                    row.get(5)?,
                    row.get(6)?,
                    row.get(7)?,
                    row.get(8)?,
                    row.get(9)?,
                    row.get(10)?,
                ))
            },
        )
        .optional()
        .map_err(|e| format!("Failed to fetch memory {}: {}", id, e))?;

    match row {
        None => Ok(None),
        Some((
            id,
            kind,
            title,
            body,
            status,
            origin,
            strength,
            expires_at,
            attrs_raw,
            created_at,
            updated_at,
        )) => {
            let attrs: Value =
                serde_json::from_str(&attrs_raw).unwrap_or(Value::Object(Default::default()));
            let scopes = get_scopes(conn, id)?;
            Ok(Some(MemoryRecord {
                id,
                kind,
                title,
                body,
                status,
                origin,
                strength,
                expires_at,
                attrs,
                created_at,
                updated_at,
                scopes,
            }))
        }
    }
}

pub fn get_embedding_blob(conn: &Connection, id: i64) -> Result<Option<Vec<u8>>, String> {
    conn.query_row(
        "SELECT embedding FROM memories WHERE id = ?1",
        params![id],
        |row| row.get(0),
    )
    .map_err(|e| format!("Failed to read embedding for memory {}: {}", id, e))
}

pub fn list_memories(
    conn: &Connection,
    status: Option<&str>,
    project: Option<&str>,
    language: Option<&str>,
    task_type: Option<&str>,
) -> Result<Vec<MemoryRecord>, String> {
    let mut filters: Vec<(&str, &str)> = Vec::new();
    if let Some(p) = project {
        filters.push(("project", p));
    }
    if let Some(l) = language {
        filters.push(("language", l));
    }
    if let Some(tt) = task_type {
        filters.push(("task_type", tt));
    }
    list_memories_by_scopes(conn, status, &filters)
}

/// Generic scope-filtered listing over arbitrary `(dim, value)` scope dimensions.
pub fn list_memories_by_scopes(
    conn: &Connection,
    status: Option<&str>,
    scope_filters: &[(&str, &str)],
) -> Result<Vec<MemoryRecord>, String> {
    let mut sql = String::from("SELECT m.id FROM memories m WHERE 1 = 1");
    let mut params_vec: Vec<String> = Vec::new();
    if let Some(st) = status {
        if st != "all" {
            sql.push_str(" AND m.status = ?");
            params_vec.push(st.to_string());
        }
    }
    for (dim, val) in scope_filters {
        sql.push_str(
            " AND EXISTS (SELECT 1 FROM memory_scopes ms WHERE ms.memory_id = m.id AND ms.dim = ? AND ms.value = ?)",
        );
        params_vec.push((*dim).to_string());
        params_vec.push((*val).to_string());
    }
    sql.push_str(" ORDER BY m.id ASC");

    let mut stmt = conn
        .prepare(&sql)
        .map_err(|e| format!("Failed to prepare list_memories: {}", e))?;
    let ids: Vec<i64> = stmt
        .query_map(rusqlite::params_from_iter(params_vec.iter()), |row| {
            row.get(0)
        })
        .map_err(|e| format!("Failed to query memories: {}", e))?
        .collect::<Result<Vec<_>, _>>()
        .map_err(|e| format!("Failed to read memory id: {}", e))?;

    let mut out = Vec::with_capacity(ids.len());
    for id in ids {
        if let Some(rec) = get_memory(conn, id)? {
            out.push(rec);
        }
    }
    Ok(out)
}

pub fn get_version_count(conn: &Connection, memory_id: i64) -> Result<i64, String> {
    conn.query_row(
        "SELECT COUNT(*) FROM memory_versions WHERE memory_id = ?1",
        params![memory_id],
        |row| row.get(0),
    )
    .map_err(|e| format!("Failed to count versions for memory {}: {}", memory_id, e))
}

pub fn get_links(conn: &Connection, memory_id: i64) -> Result<Vec<LinkRecord>, String> {
    let mut stmt = conn
        .prepare(
            "SELECT from_id, to_id, kind FROM links
             WHERE from_id = ?1 OR to_id = ?1
             ORDER BY kind ASC, from_id ASC, to_id ASC",
        )
        .map_err(|e| format!("Failed to prepare get_links: {}", e))?;
    let rows = stmt
        .query_map(params![memory_id], |row| {
            Ok(LinkRecord {
                from_id: row.get(0)?,
                to_id: row.get(1)?,
                kind: row.get(2)?,
            })
        })
        .map_err(|e| format!("Failed to query links: {}", e))?;
    let mut out = Vec::new();
    for r in rows {
        out.push(r.map_err(|e| format!("Failed to read link row: {}", e))?);
    }
    Ok(out)
}

pub fn snapshot_version(tx: &Connection, memory_id: i64, reason: &str) -> Result<(), String> {
    let (title, body, status, strength, attrs): (String, String, String, f64, String) = tx
        .query_row(
            "SELECT title, body, status, strength, attrs FROM memories WHERE id = ?1",
            params![memory_id],
            |row| {
                Ok((
                    row.get(0)?,
                    row.get(1)?,
                    row.get(2)?,
                    row.get(3)?,
                    row.get(4)?,
                ))
            },
        )
        .map_err(|e| {
            format!(
                "Failed to read memory {} for version snapshot: {}",
                memory_id, e
            )
        })?;

    let mut stmt = tx
        .prepare(
            "SELECT dim, value FROM memory_scopes WHERE memory_id = ?1 ORDER BY dim ASC, value ASC",
        )
        .map_err(|e| format!("Failed to prepare scopes snapshot: {}", e))?;
    let scopes: Vec<ScopeTag> = stmt
        .query_map(params![memory_id], |row| {
            Ok(ScopeTag {
                dim: row.get(0)?,
                value: row.get(1)?,
            })
        })
        .map_err(|e| format!("Failed to query scopes snapshot: {}", e))?
        .collect::<Result<Vec<_>, _>>()
        .map_err(|e| format!("Failed to read scope snapshot: {}", e))?;
    let scopes_json =
        serde_json::to_string(&scopes).map_err(|e| format!("Failed to serialize scopes: {}", e))?;

    tx.execute(
        "INSERT INTO memory_versions (memory_id, title, body, status, strength, attrs, scopes, reason, changed_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
        params![
            memory_id,
            title,
            body,
            status,
            strength,
            attrs,
            scopes_json,
            reason,
            now_iso()
        ],
    )
    .map_err(|e| format!("Failed to insert memory_versions row: {}", e))?;
    Ok(())
}

#[allow(clippy::too_many_arguments)]
pub fn update_memory_with_version(
    conn: &mut Connection,
    memory_id: i64,
    new_title: &str,
    new_body: &str,
    new_status: &str,
    new_strength: f64,
    new_attrs: &Value,
    reason: &str,
) -> Result<(), String> {
    let tx = conn
        .transaction()
        .map_err(|e| format!("Failed to begin update transaction: {}", e))?;
    update_memory_in(
        &tx,
        memory_id,
        new_title,
        new_body,
        new_status,
        new_strength,
        new_attrs,
        reason,
    )?;
    tx.commit()
        .map_err(|e| format!("Failed to commit memory update: {}", e))
}

/// Same mutation as `update_memory_with_version`, participating in the caller's transaction.
/// Invalidates `embedding` in the same UPDATE whenever `body` changes.
#[allow(clippy::too_many_arguments)]
pub fn update_memory_in(
    tx: &Connection,
    memory_id: i64,
    new_title: &str,
    new_body: &str,
    new_status: &str,
    new_strength: f64,
    new_attrs: &Value,
    reason: &str,
) -> Result<(), String> {
    snapshot_version(tx, memory_id, reason)?;
    let old_body: String = tx
        .query_row(
            "SELECT body FROM memories WHERE id = ?1",
            params![memory_id],
            |row| row.get(0),
        )
        .map_err(|e| format!("Failed to read body for memory {}: {}", memory_id, e))?;
    let attrs_str = serde_json::to_string(new_attrs)
        .map_err(|e| format!("Failed to serialize attrs: {}", e))?;
    let sql = if old_body != new_body {
        "UPDATE memories
         SET title = ?1, body = ?2, status = ?3, strength = ?4, attrs = ?5, updated_at = ?6, embedding = NULL
         WHERE id = ?7"
    } else {
        "UPDATE memories
         SET title = ?1, body = ?2, status = ?3, strength = ?4, attrs = ?5, updated_at = ?6
         WHERE id = ?7"
    };
    tx.execute(
        sql,
        params![
            new_title,
            new_body,
            new_status,
            new_strength,
            attrs_str,
            now_iso(),
            memory_id
        ],
    )
    .map_err(|e| format!("Failed to update memory {}: {}", memory_id, e))?;
    Ok(())
}

pub fn replace_scopes(
    conn: &Connection,
    memory_id: i64,
    scopes: &[ScopeTag],
) -> Result<(), String> {
    conn.execute(
        "DELETE FROM memory_scopes WHERE memory_id = ?1",
        params![memory_id],
    )
    .map_err(|e| format!("Failed to clear scopes for memory {}: {}", memory_id, e))?;
    let owned: Vec<ScopeTag> = if scopes.is_empty() {
        vec![ScopeTag {
            dim: "global".into(),
            value: String::new(),
        }]
    } else {
        scopes.to_vec()
    };
    for s in owned {
        conn.execute(
            "INSERT OR IGNORE INTO memory_scopes (memory_id, dim, value) VALUES (?1, ?2, ?3)",
            params![memory_id, s.dim, s.value],
        )
        .map_err(|e| format!("Failed to insert scope ({}, {}): {}", s.dim, s.value, e))?;
    }
    Ok(())
}

/// Link subsumed sources (`supersedes`, `consolidated_from`, `merged_into`) and transition
/// every source memory to `status = 'retired'` with a version snapshot.
pub fn retire_sources(
    tx: &Connection,
    winner_id: i64,
    source_ids: &[i64],
    link_kind: &str,
) -> Result<(), String> {
    let ts = now_iso();
    for &src_id in source_ids {
        if src_id == winner_id {
            continue;
        }
        snapshot_version(tx, src_id, link_kind)?;
        let (from_id, to_id) = if link_kind == "merged_into" {
            (src_id, winner_id)
        } else {
            (winner_id, src_id)
        };
        tx.execute(
            "INSERT OR IGNORE INTO links (from_id, to_id, kind) VALUES (?1, ?2, ?3)",
            params![from_id, to_id, link_kind],
        )
        .map_err(|e| {
            format!(
                "Failed to insert {} link ({} -> {}): {}",
                link_kind, from_id, to_id, e
            )
        })?;
        tx.execute(
            "UPDATE memories SET status = 'retired', updated_at = ?1 WHERE id = ?2",
            params![ts, src_id],
        )
        .map_err(|e| format!("Failed to retire source memory {}: {}", src_id, e))?;
    }
    Ok(())
}

pub fn insert_link(conn: &Connection, from_id: i64, to_id: i64, kind: &str) -> Result<(), String> {
    conn.execute(
        "INSERT OR IGNORE INTO links (from_id, to_id, kind) VALUES (?1, ?2, ?3)",
        params![from_id, to_id, kind],
    )
    .map_err(|e| format!("Failed to insert link: {}", e))?;
    Ok(())
}

pub fn delete_link(conn: &Connection, from_id: i64, to_id: i64, kind: &str) -> Result<(), String> {
    conn.execute(
        "DELETE FROM links WHERE from_id = ?1 AND to_id = ?2 AND kind = ?3",
        params![from_id, to_id, kind],
    )
    .map_err(|e| format!("Failed to delete link: {}", e))?;
    Ok(())
}

pub fn insert_event(
    conn: &Connection,
    memory_id: i64,
    kind: &str,
    context: &Value,
) -> Result<(), String> {
    let ctx_str = serde_json::to_string(context)
        .map_err(|e| format!("Failed to serialize event context: {}", e))?;
    conn.execute(
        "INSERT INTO events (ts, memory_id, kind, context) VALUES (?1, ?2, ?3, ?4)",
        params![now_iso(), memory_id, kind, ctx_str],
    )
    .map_err(|e| format!("Failed to insert event: {}", e))?;
    Ok(())
}

/// Track scope activity separately from epistemic `memories.strength`.
pub fn upsert_scope_activity(conn: &Connection, dim: &str, value: &str) -> Result<(), String> {
    upsert_scope_activity_at(conn, dim, value, &now_iso())
}

/// Record activity at `at` (RFC 3339, UTC). Never moves `last_active_at` backwards.
pub fn upsert_scope_activity_at(
    conn: &Connection,
    dim: &str,
    value: &str,
    at: &str,
) -> Result<(), String> {
    conn.execute(
        "INSERT INTO scope_activity (dim, value, last_active_at)
         VALUES (?1, ?2, ?3)
         ON CONFLICT(dim, value) DO UPDATE
           SET last_active_at = MAX(last_active_at, excluded.last_active_at)",
        params![dim, value, at],
    )
    .map_err(|e| {
        format!(
            "Failed to upsert scope_activity ({}, {}): {}",
            dim, value, e
        )
    })?;
    Ok(())
}

/// Delete all core memories (cascading to scopes, versions, events, links, and extensions)
/// and clear `scope_activity` inside the caller's transaction. Keeps `ext_namespaces` and
/// `app_migrations` intact.
pub fn delete_all_core_memories(tx: &Connection) -> Result<usize, String> {
    for sql in [
        "DELETE FROM memory_ext_index",
        "DELETE FROM memory_ext",
        "DELETE FROM memory_scopes",
        "DELETE FROM memory_versions",
        "DELETE FROM events",
        "DELETE FROM links",
        "DELETE FROM scope_activity",
    ] {
        tx.execute(sql, [])
            .map_err(|e| format!("Failed running '{}': {}", sql, e))?;
    }
    let deleted = tx
        .execute("DELETE FROM memories", [])
        .map_err(|e| format!("Failed deleting memories: {}", e))?;
    Ok(deleted)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ext::*;
    use crate::migrate::{open, open_in_memory, run_app_migration, CORE_SCHEMA_VERSION};
    use serde_json::json;

    #[test]
    fn fresh_schema_contains_only_minimal_core_tables_and_columns() {
        let conn = open_in_memory().unwrap();
        let version: i64 = conn
            .query_row("PRAGMA user_version", [], |r| r.get(0))
            .unwrap();
        assert_eq!(version, CORE_SCHEMA_VERSION);

        let mut stmt = conn
            .prepare("SELECT name FROM sqlite_master WHERE type = 'table' ORDER BY name")
            .unwrap();
        let tables: Vec<String> = stmt
            .query_map([], |r| r.get(0))
            .unwrap()
            .collect::<Result<Vec<_>, _>>()
            .unwrap();

        for forbidden in [
            "sessions",
            "categories",
            "memory_categories",
            "views",
            "memory_kinds",
            "statuses",
            "origins",
            "scope_dims",
            "link_kinds",
        ] {
            assert!(
                !tables.iter().any(|t| t == forbidden),
                "core schema must not contain app-specific/legacy table '{}'",
                forbidden
            );
        }

        let mut col_stmt = conn.prepare("PRAGMA table_info(memories)").unwrap();
        let cols: Vec<String> = col_stmt
            .query_map([], |r| r.get(1))
            .unwrap()
            .collect::<Result<Vec<_>, _>>()
            .unwrap();
        assert!(!cols.iter().any(|c| c == "scope_hint"));
        assert!(!cols.iter().any(|c| c == "session_id"));
    }

    #[test]
    fn open_core_types_accept_custom_values_and_reject_invalid_status() {
        let mut conn = open_in_memory().unwrap();
        let id = insert_memory(
            &mut conn,
            &NewMemory {
                kind: "code_invariant".into(),
                title: "Lock ordering".into(),
                body: "Acquire table lock before row lock.".into(),
                status: STATUS_ACTIVE.into(),
                origin: "static_analysis".into(),
                strength: 1.0,
                attrs: json!({}),
                scopes: vec![ScopeTag {
                    dim: "crate".into(),
                    value: "storage".into(),
                }],
            },
        )
        .unwrap();
        let rec = get_memory(&conn, id).unwrap().unwrap();
        assert_eq!(rec.kind, "code_invariant");
        assert_eq!(rec.origin, "static_analysis");
        assert_eq!(
            rec.scopes,
            vec![ScopeTag {
                dim: "crate".into(),
                value: "storage".into(),
            }]
        );

        let id2 = insert_memory(
            &mut conn,
            &NewMemory {
                kind: "code_invariant".into(),
                title: "Helper".into(),
                body: "Secondary note.".into(),
                status: STATUS_ACTIVE.into(),
                origin: "static_analysis".into(),
                strength: 0.8,
                attrs: json!({}),
                scopes: vec![],
            },
        )
        .unwrap();
        insert_link(&conn, id, id2, "depends_on").unwrap();
        assert_eq!(get_links(&conn, id).unwrap().len(), 1);

        let bad = insert_memory(
            &mut conn,
            &NewMemory {
                kind: "note".into(),
                title: "Bad status".into(),
                body: "Should fail CHECK.".into(),
                status: "bogus_status".into(),
                origin: "user".into(),
                strength: 1.0,
                attrs: json!({}),
                scopes: vec![],
            },
        );
        assert!(bad.is_err());
    }

    #[test]
    fn app_migrations_are_idempotent_and_isolated_per_app() {
        let mut conn = open_in_memory().unwrap();
        let applied1 = run_app_migration(
            &mut conn,
            "app_alpha",
            1,
            "CREATE TABLE alpha_notes (id INTEGER PRIMARY KEY, body TEXT NOT NULL);",
        )
        .unwrap();
        assert!(applied1);

        let applied_again = run_app_migration(
            &mut conn,
            "app_alpha",
            1,
            "CREATE TABLE should_not_run (id INTEGER PRIMARY KEY);",
        )
        .unwrap();
        assert!(!applied_again);

        let applied_beta = run_app_migration(
            &mut conn,
            "app_beta",
            1,
            "CREATE TABLE beta_items (id INTEGER PRIMARY KEY);",
        )
        .unwrap();
        assert!(applied_beta);

        let uv: i64 = conn
            .query_row("PRAGMA user_version", [], |r| r.get(0))
            .unwrap();
        assert_eq!(uv, CORE_SCHEMA_VERSION);
    }

    #[test]
    fn scope_activity_monotonic_and_retire_sources_versions() {
        let mut conn = open_in_memory().unwrap();
        upsert_scope_activity_at(&conn, "project", "demo", "2026-04-10T12:00:00Z").unwrap();
        upsert_scope_activity_at(&conn, "project", "demo", "2025-01-01T00:00:00Z").unwrap();
        let last: String = conn
            .query_row(
                "SELECT last_active_at FROM scope_activity WHERE dim = 'project' AND value = 'demo'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(last, "2026-04-10T12:00:00Z");

        let s1 = insert_memory(
            &mut conn,
            &NewMemory {
                kind: "episode".into(),
                title: "E1".into(),
                body: "First.".into(),
                status: STATUS_ACTIVE.into(),
                origin: "user".into(),
                strength: 0.7,
                attrs: json!({}),
                scopes: vec![],
            },
        )
        .unwrap();
        let winner = insert_memory(
            &mut conn,
            &NewMemory {
                kind: "pattern".into(),
                title: "P1".into(),
                body: "Consolidated.".into(),
                status: STATUS_ACTIVE.into(),
                origin: "user".into(),
                strength: 0.9,
                attrs: json!({}),
                scopes: vec![],
            },
        )
        .unwrap();
        let tx = conn.transaction().unwrap();
        retire_sources(&tx, winner, &[s1], "consolidated_from").unwrap();
        tx.commit().unwrap();

        assert_eq!(
            get_memory(&conn, s1).unwrap().unwrap().status,
            STATUS_RETIRED
        );
        assert_eq!(get_version_count(&conn, s1).unwrap(), 1);
    }

    #[test]
    fn lossless_v1_and_v2_upgrade_preserves_legacy_rows_and_ext_and_passes_fk_check() {
        let tmp = std::env::temp_dir().join(format!("xp_db_v1_upgrade_{}.db", std::process::id()));
        let _ = std::fs::remove_file(&tmp);

        // Build an authentic legacy v1 SQLite DB with sessions, categories, scope_hint, session_id, embedding.
        {
            let legacy = Connection::open(&tmp).unwrap();
            legacy
                .execute_batch(
                    "PRAGMA foreign_keys = ON;
                     CREATE TABLE memory_kinds (name TEXT PRIMARY KEY, description TEXT);
                     CREATE TABLE statuses (name TEXT PRIMARY KEY);
                     CREATE TABLE origins (name TEXT PRIMARY KEY);
                     CREATE TABLE scope_dims (name TEXT PRIMARY KEY, sort_order INTEGER NOT NULL);
                     CREATE TABLE link_kinds (name TEXT PRIMARY KEY);
                     INSERT INTO memory_kinds VALUES ('preference', 'p'), ('decision', 'd');
                     INSERT INTO statuses VALUES ('candidate'), ('active'), ('faded'), ('retired');
                     INSERT INTO origins VALUES ('experience'), ('user'), ('dreamer');
                     INSERT INTO scope_dims VALUES ('global', 0), ('project', 2);
                     INSERT INTO link_kinds VALUES ('refines');
                     CREATE TABLE sessions (
                       id TEXT PRIMARY KEY, started_at TEXT NOT NULL, ended_at TEXT,
                       transcript TEXT, last_scanned_offset INTEGER, scan_status TEXT NOT NULL DEFAULT 'pending',
                       scanned_at TEXT, purged_at TEXT, attrs TEXT NOT NULL DEFAULT '{}'
                     );
                     CREATE TABLE memories (
                       id INTEGER PRIMARY KEY,
                       kind TEXT NOT NULL REFERENCES memory_kinds(name),
                       title TEXT NOT NULL, body TEXT NOT NULL,
                       status TEXT NOT NULL DEFAULT 'candidate' REFERENCES statuses(name),
                       origin TEXT NOT NULL REFERENCES origins(name),
                       strength REAL NOT NULL DEFAULT 1.0,
                       scope_hint TEXT, session_id TEXT REFERENCES sessions(id),
                       embedding BLOB, expires_at TEXT,
                       attrs TEXT NOT NULL DEFAULT '{}',
                       created_at TEXT NOT NULL, updated_at TEXT NOT NULL
                     );
                     CREATE TABLE memory_scopes (
                       memory_id INTEGER NOT NULL REFERENCES memories(id),
                       dim TEXT NOT NULL REFERENCES scope_dims(name),
                       value TEXT NOT NULL DEFAULT '',
                       PRIMARY KEY (memory_id, dim, value)
                     );
                     CREATE TABLE memory_versions (
                       id INTEGER PRIMARY KEY, memory_id INTEGER NOT NULL REFERENCES memories(id),
                       title TEXT NOT NULL, body TEXT NOT NULL, status TEXT NOT NULL,
                       strength REAL NOT NULL, attrs TEXT NOT NULL, scopes TEXT NOT NULL,
                       reason TEXT, changed_at TEXT NOT NULL
                     );
                     CREATE TABLE events (
                       id INTEGER PRIMARY KEY, ts TEXT NOT NULL,
                       memory_id INTEGER NOT NULL REFERENCES memories(id),
                       kind TEXT NOT NULL, context TEXT NOT NULL DEFAULT '{}'
                     );
                     CREATE TABLE links (
                       from_id INTEGER NOT NULL REFERENCES memories(id),
                       to_id INTEGER NOT NULL REFERENCES memories(id),
                       kind TEXT NOT NULL REFERENCES link_kinds(name),
                       PRIMARY KEY (from_id, to_id, kind)
                     );
                     CREATE TABLE categories (
                       id INTEGER PRIMARY KEY, name TEXT NOT NULL,
                       parent_id INTEGER REFERENCES categories(id),
                       strength REAL NOT NULL DEFAULT 0.5,
                       status TEXT NOT NULL DEFAULT 'candidate' REFERENCES statuses(name),
                       created_at TEXT NOT NULL
                     );
                     CREATE TABLE memory_categories (
                       memory_id INTEGER NOT NULL REFERENCES memories(id),
                       category_id INTEGER NOT NULL REFERENCES categories(id),
                       PRIMARY KEY (memory_id, category_id)
                     );
                     CREATE TABLE scope_activity (
                       dim TEXT NOT NULL REFERENCES scope_dims(name),
                       value TEXT NOT NULL, last_active_at TEXT NOT NULL,
                       PRIMARY KEY (dim, value)
                     );
                     CREATE VIEW memory_stats AS
                     SELECT memory_id,
                            SUM(kind='loaded') AS loaded
                     FROM events GROUP BY memory_id;
                     INSERT INTO sessions (id, started_at, scan_status) VALUES ('sess-42', '2026-01-01T00:00:00Z', 'done');
                     INSERT INTO memories (id, kind, title, body, status, origin, strength, scope_hint, session_id, embedding, attrs, created_at, updated_at)
                     VALUES (7, 'preference', 'Keep concise', 'Be brief.', 'active', 'experience', 0.9, 'habitual', 'sess-42', X'01020304', '{\"source_project\":\"demo\"}', '2026-01-01T00:00:00Z', '2026-01-01T00:00:00Z');
                     INSERT INTO memory_scopes VALUES (7, 'project', 'demo');
                     INSERT INTO categories VALUES (1, 'style', NULL, 0.8, 'active', '2026-01-01T00:00:00Z');
                     INSERT INTO memory_categories VALUES (7, 1);
                     PRAGMA user_version = 1;",
                )
                .unwrap();
        }

        // Upgrade via xp_db::open -> v3.
        let mut conn = open(&tmp).unwrap();
        let uv: i64 = conn
            .query_row("PRAGMA user_version", [], |r| r.get(0))
            .unwrap();
        assert_eq!(uv, CORE_SCHEMA_VERSION);

        let rec = get_memory(&conn, 7).unwrap().unwrap();
        assert_eq!(rec.title, "Keep concise");
        assert_eq!(rec.attrs["_legacy_scope_hint"], "habitual");
        assert_eq!(rec.attrs["_legacy_session_id"], "sess-42");
        assert_eq!(rec.attrs["source_project"], "demo");
        assert_eq!(
            get_embedding_blob(&conn, 7).unwrap(),
            Some(vec![1, 2, 3, 4])
        );
        assert_eq!(
            rec.scopes,
            vec![ScopeTag {
                dim: "project".into(),
                value: "demo".into(),
            }]
        );

        // Legacy sessions and categories tables stayed intact for the owning app to adopt.
        let sess_cnt: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM sessions WHERE id = 'sess-42'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(sess_cnt, 1);
        let cat_cnt: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM memory_categories WHERE memory_id = 7",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(cat_cnt, 1);

        // Extensions work immediately on the upgraded DB.
        register_ext_namespace(&conn, "sample.ext", &["project", "symbol_id"], &json!({})).unwrap();
        set_memory_ext(
            &mut conn,
            7,
            "sample.ext",
            &json!({"project": "demo", "symbol_id": ["sym_a"]}),
        )
        .unwrap();
        let hits = query_memories_by_ext(
            &conn,
            "sample.ext",
            &[("symbol_id", &["sym_a".to_string()])],
            Some("active"),
        )
        .unwrap();
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].0.id, 7);

        let _ = std::fs::remove_file(&tmp);
    }

    #[test]
    fn extension_indexing_and_status_transitions_work_and_cascade_on_delete() {
        let mut conn = open_in_memory().unwrap();
        register_ext_namespace(
            &conn,
            "app.ext",
            &["project", "tags"],
            &json!({"exclude_from_render": true}),
        )
        .unwrap();
        let id = insert_memory(
            &mut conn,
            &NewMemory {
                kind: "decision".into(),
                title: "Keep invariant".into(),
                body: "Always hold lock.".into(),
                status: STATUS_ACTIVE.into(),
                origin: "user".into(),
                strength: 1.0,
                attrs: json!({}),
                scopes: vec![ScopeTag {
                    dim: "project".into(),
                    value: "demo".into(),
                }],
            },
        )
        .unwrap();
        set_memory_ext(
            &mut conn,
            id,
            "app.ext",
            &json!({"project": "demo", "tags": ["lock", "abi"]}),
        )
        .unwrap();

        let hits = query_memories_by_ext(
            &conn,
            "app.ext",
            &[
                ("project", &["demo".to_string()]),
                ("tags", &["abi".to_string()]),
            ],
            Some("active"),
        )
        .unwrap();
        assert_eq!(hits.len(), 1);

        let stale = transition_memory_status(
            &mut conn,
            id,
            STATUS_STALE,
            &json!({"escalated": true, "stale_reason": "ast_changed"}),
            "drift",
            "stale",
        )
        .unwrap();
        assert_eq!(stale.status, STATUS_STALE);
        assert_eq!(stale.attrs["escalated"], true);

        // Deleting memory cascades to memory_ext and memory_ext_index.
        conn.execute("DELETE FROM memories WHERE id = ?1", params![id])
            .unwrap();
        let ext_cnt: i64 = conn
            .query_row("SELECT COUNT(*) FROM memory_ext", [], |r| r.get(0))
            .unwrap();
        let idx_cnt: i64 = conn
            .query_row("SELECT COUNT(*) FROM memory_ext_index", [], |r| r.get(0))
            .unwrap();
        assert_eq!(ext_cnt, 0);
        assert_eq!(idx_cnt, 0);
    }
}
