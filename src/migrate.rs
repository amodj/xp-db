use crate::db::now_iso;
use rusqlite::{params, Connection, OptionalExtension};
use std::fs;
use std::path::Path;

pub const CORE_SCHEMA_VERSION: i64 = 4;

const MIGRATION_001_CORE: &str = include_str!("../migrations/001_core.sql");
const MIGRATION_002_LEGACY_EXT: &str = include_str!("../migrations/002_extensions.sql");
const MIGRATION_003_SEPARATION: &str = include_str!("../migrations/003_core_separation.sql");
const MIGRATION_004_TELEMETRY: &str = include_str!("../migrations/004_telemetry.sql");

fn configure_and_migrate(conn: &mut Connection) -> Result<(), String> {
    conn.execute_batch(
        "PRAGMA foreign_keys = ON;
         PRAGMA journal_mode = WAL;
         PRAGMA busy_timeout = 5000;",
    )
    .map_err(|e| format!("Failed to configure SQLite pragmas: {}", e))?;
    run_core_migrations(conn)
}

/// Open (or create) an `xp-db` SQLite database at `db_path`, applying core migrations atomically.
pub fn open(db_path: &Path) -> Result<Connection, String> {
    if let Some(parent) = db_path.parent() {
        fs::create_dir_all(parent)
            .map_err(|e| format!("Failed to create {}: {}", parent.display(), e))?;
    }
    let mut conn = Connection::open(db_path)
        .map_err(|e| format!("Failed to open SQLite DB {}: {}", db_path.display(), e))?;
    configure_and_migrate(&mut conn)?;
    Ok(conn)
}

/// Open a fresh in-memory `xp-db` SQLite database (primarily for tests).
pub fn open_in_memory() -> Result<Connection, String> {
    let mut conn = Connection::open_in_memory()
        .map_err(|e| format!("Failed to open in-memory SQLite DB: {}", e))?;
    configure_and_migrate(&mut conn)?;
    Ok(conn)
}

fn run_core_migrations(conn: &mut Connection) -> Result<(), String> {
    let version: i64 = conn
        .query_row("PRAGMA user_version", [], |row| row.get(0))
        .map_err(|e| format!("Failed to read user_version: {}", e))?;

    if version == 0 {
        let tx = conn
            .transaction()
            .map_err(|e| format!("Failed to start core init transaction: {}", e))?;
        tx.execute_batch(MIGRATION_001_CORE)
            .map_err(|e| format!("Failed running 001_core.sql: {}", e))?;
        tx.commit()
            .map_err(|e| format!("Failed committing 001_core.sql: {}", e))?;
        return Ok(());
    }

    if version == 1 {
        let tx = conn
            .transaction()
            .map_err(|e| format!("Failed to start v1->v2 transaction: {}", e))?;
        tx.execute_batch(MIGRATION_002_LEGACY_EXT)
            .map_err(|e| format!("Failed running 002_extensions.sql: {}", e))?;
        tx.commit()
            .map_err(|e| format!("Failed committing 002_extensions.sql: {}", e))?;
    }

    let current: i64 = conn
        .query_row("PRAGMA user_version", [], |row| row.get(0))
        .map_err(|e| format!("Failed to re-read user_version: {}", e))?;

    if current < 3 {
        // SQLite requires disabling foreign_keys outside the transaction before rebuilding parent tables.
        conn.execute_batch("PRAGMA foreign_keys = OFF;")
            .map_err(|e| format!("Failed disabling foreign_keys for v3 upgrade: {}", e))?;
        let upgrade_res = (|| -> Result<(), String> {
            let tx = conn
                .transaction()
                .map_err(|e| format!("Failed starting v2->v3 upgrade transaction: {}", e))?;

            // Snapshot and temporarily drop any existing app views (e.g. `memory_stats`) so
            // SQLite's `ALTER TABLE ... RENAME TO` view validator does not fail while parent
            // tables are being rebuilt atomically inside this transaction.
            let saved_views: Vec<(String, String)> = {
                let mut stmt = tx
                    .prepare(
                        "SELECT name, sql FROM sqlite_master
                         WHERE type = 'view' AND sql IS NOT NULL",
                    )
                    .map_err(|e| format!("Failed listing views before v3 upgrade: {}", e))?;
                let rows = stmt
                    .query_map([], |row| {
                        Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
                    })
                    .map_err(|e| format!("Failed reading views before v3 upgrade: {}", e))?;
                let mut out = Vec::new();
                for r in rows {
                    out.push(r.map_err(|e| format!("Failed decoding view row: {}", e))?);
                }
                out
            };
            for (name, _) in &saved_views {
                let escaped = name.replace('"', "\"\"");
                tx.execute_batch(&format!("DROP VIEW IF EXISTS \"{}\";", escaped))
                    .map_err(|e| {
                        format!("Failed dropping view '{}' before v3 upgrade: {}", name, e)
                    })?;
            }

            tx.execute_batch(MIGRATION_003_SEPARATION)
                .map_err(|e| format!("Failed running 003_core_separation.sql: {}", e))?;

            for (name, create_sql) in &saved_views {
                tx.execute_batch(create_sql).map_err(|e| {
                    format!("Failed restoring view '{}' after v3 upgrade: {}", name, e)
                })?;
            }

            // Drop legacy `statuses` enum table only if no legacy `categories` table still references it.
            let has_categories: i64 = tx
                .query_row(
                    "SELECT COUNT(*) FROM sqlite_master WHERE type = 'table' AND name = 'categories'",
                    [],
                    |row| row.get(0),
                )
                .map_err(|e| format!("Failed checking sqlite_master for categories: {}", e))?;
            if has_categories == 0 {
                tx.execute_batch("DROP TABLE IF EXISTS statuses;")
                    .map_err(|e| format!("Failed dropping legacy statuses table: {}", e))?;
            }

            tx.commit()
                .map_err(|e| format!("Failed committing v2->v3 upgrade: {}", e))?;
            Ok(())
        })();

        let fk_on = conn.execute_batch("PRAGMA foreign_keys = ON;");
        upgrade_res?;
        fk_on.map_err(|e| format!("Failed re-enabling foreign_keys after v3 upgrade: {}", e))?;

        let fk_violation: Option<String> = conn
            .query_row("PRAGMA foreign_key_check", [], |row| {
                row.get::<_, String>(0)
            })
            .optional()
            .map_err(|e| format!("Failed running foreign_key_check after v3 upgrade: {}", e))?;
        if let Some(table) = fk_violation {
            return Err(format!(
                "Foreign key integrity violation in table '{}' after v3 upgrade",
                table
            ));
        }
    }

    let current: i64 = conn
        .query_row("PRAGMA user_version", [], |row| row.get(0))
        .map_err(|e| format!("Failed to re-read user_version before v4: {}", e))?;

    if current < 4 {
        let tx = conn
            .transaction()
            .map_err(|e| format!("Failed starting v3->v4 upgrade transaction: {}", e))?;
        tx.execute_batch(MIGRATION_004_TELEMETRY)
            .map_err(|e| format!("Failed running 004_telemetry.sql: {}", e))?;
        tx.commit()
            .map_err(|e| format!("Failed committing v3->v4 upgrade: {}", e))?;
    }

    Ok(())
}

/// Apply an idempotent, versioned DDL migration owned by an application (`app_name`) inside
/// the shared `xp-db` SQLite file without modifying core `PRAGMA user_version`.
///
/// Returns `Ok(true)` if the migration was executed, or `Ok(false)` if already applied.
pub fn run_app_migration(
    conn: &mut Connection,
    app_name: &str,
    version: i64,
    sql: &str,
) -> Result<bool, String> {
    let app = app_name.trim();
    if app.is_empty() {
        return Err("app_name cannot be empty".to_string());
    }
    if version <= 0 {
        return Err(format!(
            "app migration version must be > 0, got {}",
            version
        ));
    }

    let already: i64 = conn
        .query_row(
            "SELECT COUNT(*) FROM app_migrations WHERE app_name = ?1 AND version = ?2",
            params![app, version],
            |row| row.get(0),
        )
        .map_err(|e| {
            format!(
                "Failed checking app_migrations for {} v{}: {}",
                app, version, e
            )
        })?;
    if already > 0 {
        return Ok(false);
    }

    let tx = conn.transaction().map_err(|e| {
        format!(
            "Failed starting app migration tx ({} v{}): {}",
            app, version, e
        )
    })?;
    tx.execute_batch(sql).map_err(|e| {
        format!(
            "Failed executing app migration ({} v{}): {}",
            app, version, e
        )
    })?;
    tx.execute(
        "INSERT INTO app_migrations (app_name, version, applied_at) VALUES (?1, ?2, ?3)",
        params![app, version, now_iso()],
    )
    .map_err(|e| {
        format!(
            "Failed recording app migration ({} v{}): {}",
            app, version, e
        )
    })?;
    tx.commit().map_err(|e| {
        format!(
            "Failed committing app migration ({} v{}): {}",
            app, version, e
        )
    })?;
    Ok(true)
}
