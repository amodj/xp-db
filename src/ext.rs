use crate::db::{self, MemoryRecord};
use rusqlite::{params, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ExtNamespace {
    pub namespace: String,
    pub indexed_fields: Vec<String>,
    pub policy: Value,
    pub registered_at: String,
}

/// Register or update an application extension namespace (idempotent).
/// Updating `indexed_fields` re-indexes existing `memory_ext` rows in that namespace.
pub fn register_ext_namespace(
    conn: &Connection,
    namespace: &str,
    indexed_fields: &[&str],
    policy: &Value,
) -> Result<(), String> {
    let ns = namespace.trim();
    if ns.is_empty() {
        return Err("Extension namespace cannot be empty".to_string());
    }
    if !policy.is_object() {
        return Err("Extension policy must be a JSON object".to_string());
    }
    let fields_owned: Vec<String> = indexed_fields
        .iter()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .collect();
    let fields_json = serde_json::to_string(&fields_owned)
        .map_err(|e| format!("Failed to serialize indexed_fields: {}", e))?;
    let policy_json = serde_json::to_string(policy)
        .map_err(|e| format!("Failed to serialize policy: {}", e))?;
    let ts = db::now_iso();

    conn.execute(
        "INSERT INTO ext_namespaces (namespace, indexed_fields_json, policy_json, registered_at)
         VALUES (?1, ?2, ?3, ?4)
         ON CONFLICT(namespace) DO UPDATE SET
           indexed_fields_json = excluded.indexed_fields_json,
           policy_json = excluded.policy_json",
        params![ns, fields_json, policy_json, ts],
    )
    .map_err(|e| format!("Failed to register extension namespace '{}': {}", ns, e))?;

    reindex_namespace(conn, ns, &fields_owned)?;
    Ok(())
}

pub fn get_ext_namespace(
    conn: &Connection,
    namespace: &str,
) -> Result<Option<ExtNamespace>, String> {
    let row = conn
        .query_row(
            "SELECT namespace, indexed_fields_json, policy_json, registered_at
             FROM ext_namespaces WHERE namespace = ?1",
            params![namespace],
            |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, String>(2)?,
                    r.get::<_, String>(3)?,
                ))
            },
        )
        .optional()
        .map_err(|e| format!("Failed to query ext_namespaces '{}': {}", namespace, e))?;

    match row {
        None => Ok(None),
        Some((ns, fields_raw, policy_raw, registered_at)) => {
            let indexed_fields: Vec<String> = serde_json::from_str(&fields_raw)
                .map_err(|e| format!("Invalid indexed_fields_json for '{}': {}", ns, e))?;
            let policy: Value = serde_json::from_str(&policy_raw)
                .map_err(|e| format!("Invalid policy_json for '{}': {}", ns, e))?;
            Ok(Some(ExtNamespace {
                namespace: ns,
                indexed_fields,
                policy,
                registered_at,
            }))
        }
    }
}

/// Attach or replace a schemaless JSON payload for `(memory_id, namespace)` and update
/// `memory_ext_index` atomically.
pub fn set_memory_ext(
    conn: &mut Connection,
    memory_id: i64,
    namespace: &str,
    data: &Value,
) -> Result<(), String> {
    let tx = conn
        .transaction()
        .map_err(|e| format!("Failed to begin set_memory_ext transaction: {}", e))?;
    set_memory_ext_in(&tx, memory_id, namespace, data)?;
    tx.commit()
        .map_err(|e| format!("Failed to commit set_memory_ext: {}", e))
}

pub fn set_memory_ext_in(
    tx: &Connection,
    memory_id: i64,
    namespace: &str,
    data: &Value,
) -> Result<(), String> {
    if !data.is_object() {
        return Err("Extension payload must be a JSON object".to_string());
    }
    let ns_info = get_ext_namespace(tx, namespace)?.ok_or_else(|| {
        format!(
            "Extension namespace '{}' is not registered; register it first",
            namespace
        )
    })?;
    let data_str = serde_json::to_string(data)
        .map_err(|e| format!("Failed to serialize extension payload: {}", e))?;
    let ts = db::now_iso();

    tx.execute(
        "INSERT INTO memory_ext (memory_id, namespace, data, updated_at)
         VALUES (?1, ?2, ?3, ?4)
         ON CONFLICT(memory_id, namespace) DO UPDATE SET
           data = excluded.data,
           updated_at = excluded.updated_at",
        params![memory_id, namespace, data_str, ts],
    )
    .map_err(|e| {
        format!(
            "Failed to upsert memory_ext ({}, '{}'): {}",
            memory_id, namespace, e
        )
    })?;

    update_ext_index_in(tx, memory_id, namespace, &ns_info.indexed_fields, data)?;
    Ok(())
}

pub fn get_memory_ext(
    conn: &Connection,
    memory_id: i64,
    namespace: &str,
) -> Result<Option<Value>, String> {
    let raw: Option<String> = conn
        .query_row(
            "SELECT data FROM memory_ext WHERE memory_id = ?1 AND namespace = ?2",
            params![memory_id, namespace],
            |r| r.get(0),
        )
        .optional()
        .map_err(|e| {
            format!(
                "Failed to fetch memory_ext ({}, '{}'): {}",
                memory_id, namespace, e
            )
        })?;
    match raw {
        None => Ok(None),
        Some(s) => {
            let v: Value = serde_json::from_str(&s)
                .map_err(|e| format!("Invalid JSON in memory_ext: {}", e))?;
            Ok(Some(v))
        }
    }
}

/// Query memories attached to `namespace` matching all `(field, any_of_values)` filter groups.
/// Each filter group matches via `memory_ext_index` using `IN (...)` semantics; multiple
/// filter groups are ANDed together.
pub fn query_memories_by_ext(
    conn: &Connection,
    namespace: &str,
    filters: &[(&str, &[String])],
    status: Option<&str>,
) -> Result<Vec<(MemoryRecord, Value)>, String> {
    let mut sql = String::from(
        "SELECT m.id, me.data
         FROM memories m
         JOIN memory_ext me ON me.memory_id = m.id AND me.namespace = ?",
    );
    let mut bind: Vec<String> = vec![namespace.to_string()];
    sql.push_str(" WHERE 1 = 1");

    if let Some(st) = status {
        if st != "all" {
            sql.push_str(" AND m.status = ?");
            bind.push(st.to_string());
        }
    }

    for (field, values) in filters {
        if values.is_empty() {
            return Ok(Vec::new());
        }
        let placeholders = vec!["?"; values.len()].join(", ");
        sql.push_str(&format!(
            " AND EXISTS (
                SELECT 1 FROM memory_ext_index mei
                WHERE mei.memory_id = m.id
                  AND mei.namespace = ?
                  AND mei.field = ?
                  AND mei.value IN ({})
              )",
            placeholders
        ));
        bind.push(namespace.to_string());
        bind.push((*field).to_string());
        for v in *values {
            bind.push(v.clone());
        }
    }

    sql.push_str(" ORDER BY m.strength DESC, m.id ASC");

    let mut stmt = conn
        .prepare(&sql)
        .map_err(|e| format!("Failed to prepare query_memories_by_ext: {}", e))?;
    let rows: Vec<(i64, String)> = stmt
        .query_map(rusqlite::params_from_iter(bind.iter()), |r| {
            Ok((r.get(0)?, r.get(1)?))
        })
        .map_err(|e| format!("Failed to execute query_memories_by_ext: {}", e))?
        .collect::<Result<Vec<_>, _>>()
        .map_err(|e| format!("Failed to read extension query row: {}", e))?;

    let mut out = Vec::with_capacity(rows.len());
    for (id, data_raw) in rows {
        if let Some(rec) = db::get_memory(conn, id)? {
            let data: Value = serde_json::from_str(&data_raw).unwrap_or_else(|_| json!({}));
            out.push((rec, data));
        }
    }
    Ok(out)
}

/// Transition a memory's status with a mandatory `memory_versions` snapshot and audit event.
/// Merges `attrs_patch` (if an object) into existing `memories.attrs` (keys set to `null` are removed).
pub fn transition_memory_status(
    conn: &mut Connection,
    memory_id: i64,
    new_status: &str,
    attrs_patch: &Value,
    reason: &str,
    event_kind: &str,
) -> Result<MemoryRecord, String> {
    let current = db::get_memory(conn, memory_id)?
        .ok_or_else(|| format!("Memory #{} not found", memory_id))?;

    let mut merged_attrs = match current.attrs.clone() {
        Value::Object(map) => map,
        _ => serde_json::Map::new(),
    };
    if let Value::Object(patch) = attrs_patch {
        for (k, v) in patch {
            if v.is_null() {
                merged_attrs.remove(k);
            } else {
                merged_attrs.insert(k.clone(), v.clone());
            }
        }
    }
    let final_attrs = Value::Object(merged_attrs);

    let tx = conn
        .transaction()
        .map_err(|e| format!("Failed to begin status transition transaction: {}", e))?;
    db::update_memory_in(
        &tx,
        memory_id,
        &current.title,
        &current.body,
        new_status,
        current.strength,
        &final_attrs,
        reason,
    )?;
    db::insert_event(
        &tx,
        memory_id,
        event_kind,
        &json!({
            "previous_status": current.status,
            "new_status": new_status,
            "reason": reason,
        }),
    )?;
    tx.commit()
        .map_err(|e| format!("Failed to commit status transition: {}", e))?;

    db::get_memory(conn, memory_id)?
        .ok_or_else(|| format!("Memory #{} disappeared after transition", memory_id))
}

fn reindex_namespace(
    conn: &Connection,
    namespace: &str,
    indexed_fields: &[String],
) -> Result<(), String> {
    let mut stmt = conn
        .prepare("SELECT memory_id, data FROM memory_ext WHERE namespace = ?1")
        .map_err(|e| format!("Failed to prepare reindex query: {}", e))?;
    let rows: Vec<(i64, String)> = stmt
        .query_map(params![namespace], |r| Ok((r.get(0)?, r.get(1)?)))
        .map_err(|e| format!("Failed to query memory_ext for reindex: {}", e))?
        .collect::<Result<Vec<_>, _>>()
        .map_err(|e| format!("Failed to read memory_ext row: {}", e))?;

    for (memory_id, data_raw) in rows {
        let data: Value = serde_json::from_str(&data_raw).unwrap_or_else(|_| json!({}));
        update_ext_index_in(conn, memory_id, namespace, indexed_fields, &data)?;
    }
    Ok(())
}

fn update_ext_index_in(
    tx: &Connection,
    memory_id: i64,
    namespace: &str,
    indexed_fields: &[String],
    data: &Value,
) -> Result<(), String> {
    tx.execute(
        "DELETE FROM memory_ext_index WHERE memory_id = ?1 AND namespace = ?2",
        params![memory_id, namespace],
    )
    .map_err(|e| format!("Failed to clear memory_ext_index: {}", e))?;

    let Some(obj) = data.as_object() else {
        return Ok(());
    };
    for field in indexed_fields {
        let Some(val) = obj.get(field) else {
            continue;
        };
        match val {
            Value::String(s) => {
                tx.execute(
                    "INSERT OR IGNORE INTO memory_ext_index (memory_id, namespace, field, value)
                     VALUES (?1, ?2, ?3, ?4)",
                    params![memory_id, namespace, field, s],
                )
                .map_err(|e| format!("Failed to insert ext index row: {}", e))?;
            }
            Value::Number(n) => {
                tx.execute(
                    "INSERT OR IGNORE INTO memory_ext_index (memory_id, namespace, field, value)
                     VALUES (?1, ?2, ?3, ?4)",
                    params![memory_id, namespace, field, n.to_string()],
                )
                .map_err(|e| format!("Failed to insert ext index row: {}", e))?;
            }
            Value::Bool(b) => {
                tx.execute(
                    "INSERT OR IGNORE INTO memory_ext_index (memory_id, namespace, field, value)
                     VALUES (?1, ?2, ?3, ?4)",
                    params![memory_id, namespace, field, b.to_string()],
                )
                .map_err(|e| format!("Failed to insert ext index row: {}", e))?;
            }
            Value::Array(arr) => {
                for item in arr {
                    let s = match item {
                        Value::String(s) => s.clone(),
                        Value::Number(n) => n.to_string(),
                        Value::Bool(b) => b.to_string(),
                        _ => continue,
                    };
                    tx.execute(
                        "INSERT OR IGNORE INTO memory_ext_index (memory_id, namespace, field, value)
                         VALUES (?1, ?2, ?3, ?4)",
                        params![memory_id, namespace, field, s],
                    )
                    .map_err(|e| format!("Failed to insert ext array index row: {}", e))?;
                }
            }
            _ => {}
        }
    }
    Ok(())
}
