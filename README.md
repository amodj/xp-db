# xp-db

Minimal SQLite memory storage engine with generic namespaced extensions and app-owned migrations.

`xp-db` is the shared persistence layer underneath peer memory applications such as [Patina (`xp`)](https://github.com/amodj/patina) (modeling *"me"*: working preferences, habits, corrections) and [Graft](https://github.com/amodj/graft) (modeling *"the code"*: symbol-anchored invariants and project facts).

## Design Principle

Keep the core schema bare-minimum and push app-specific concepts into extensions and app-owned tables. Slight duplication across apps is intentional early on; promote a primitive into `xp-db` core only once multiple applications prove it is genuinely shared.

## Core Schema

- **`memories`** — universal lifecycle (`candidate | active | stale | faded | retired`), open `kind` and `origin`, `strength`, optional `embedding` blob, `expires_at`, and JSON `attrs`.
- **`memory_scopes` & `scope_activity`** — open `(dim, value)` scope tagging (e.g. `global`, `project`, `language`, `task_type`) with query-time dormancy tracking separate from `strength`.
- **`memory_versions`** — immutable snapshots recorded before every mutation.
- **`events` & `links`** — append-only telemetry and typed directed edges between memories.
- **`ext_namespaces`, `memory_ext`, `memory_ext_index`** — schemaless per-namespace JSON payloads with an auto-maintained inverted index over scalar and string-array fields plus namespace-level policy JSON.
- **`app_migrations`** — versioned DDL registry (`xp_db::run_app_migration`) so each application can safely maintain its own auxiliary relational tables inside the shared SQLite file without colliding with `PRAGMA user_version`.

## Development

```bash
cargo test
cargo clippy --all-targets -- -D warnings
```

## License

Dual-licensed under either of [Apache License, Version 2.0](LICENSE-APACHE) or [MIT License](LICENSE-MIT), at your option.
