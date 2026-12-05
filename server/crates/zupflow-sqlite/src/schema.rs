//! The schema test: every table is declared here with how it's scoped, and
//! the migrated database is held to the tenant-isolation rules. A new table
//! that isn't declared fails the test, so nobody adds one without deciding.

#![allow(clippy::unwrap_used)]

use std::collections::HashSet;
use std::path::PathBuf;

use sqlx::Row;

use crate::Database;

enum Scoping {
    /// The root every scoped row hangs from: `organizations`.
    Root,
    /// Starts `id UUID NOT NULL PRIMARY KEY, organization_id UUID NOT NULL`.
    Organization,
    /// Starts `id UUID NOT NULL PRIMARY KEY, organization_id UUID NOT NULL, workspace_id UUID NOT NULL`.
    #[allow(dead_code)]
    Workspace,
    /// Organization-scoped history (decision: keep history): starts like
    /// `Organization`, and its `workspace_id` names a workspace without
    /// referencing it, so a row outlives the workspace it happened in. The
    /// one exception to "a workspace column references workspaces"; the
    /// organization still always applies, and its rows go with it.
    History,
    /// Not tenant data, declared by name: users, who belong to many
    /// organizations, the identities they sign in with, and the installation's
    /// own settings. Holds no
    /// organization or workspace column and references no scoped table.
    Global,
}

const TABLES: &[(&str, Scoping)] = &[
    ("organizations", Scoping::Root),
    ("workspaces", Scoping::Organization),
    ("jobs", Scoping::Organization),
    ("users", Scoping::Global),
    ("user_identities", Scoping::Global),
    ("members", Scoping::Organization),
    ("api_keys", Scoping::Organization),
    ("instance_settings", Scoping::Global),
    ("idempotency_keys", Scoping::Organization),
    // A user's own keys for creating an organization, before there is one.
    ("user_idempotency_keys", Scoping::Global),
    ("apps", Scoping::Organization),
    ("workspace_apps", Scoping::Workspace),
    ("app_configurations", Scoping::Organization),
    ("workspace_app_configurations", Scoping::Workspace),
    // Every short ID issued in a workspace, kept after its installation goes.
    ("installation_short_ids", Scoping::Workspace),
    ("installations", Scoping::Workspace),
    ("installation_credentials", Scoping::Workspace),
    ("connect_settings", Scoping::Organization),
    ("connect_sessions", Scoping::Workspace),
    ("connect_authorizations", Scoping::Workspace),
    ("installation_tools", Scoping::Workspace),
    ("oauth_client_registrations", Scoping::Organization),
    ("workspace_oauth_client_registrations", Scoping::Workspace),
    ("agents", Scoping::Workspace),
    ("agent_grants", Scoping::Workspace),
    ("tool_policies", Scoping::Organization),
    ("app_tool_levels", Scoping::Organization),
    ("runs", Scoping::Workspace),
    ("run_events", Scoping::Workspace),
    ("run_tool_calls", Scoping::Workspace),
    ("run_transitions", Scoping::Workspace),
    ("run_turns", Scoping::Workspace),
    ("run_model_attempts", Scoping::Workspace),
    ("run_steered_turns", Scoping::Workspace),
    ("run_call_attempts", Scoping::Workspace),
    // An event names its workspace, except the test button's, which has none.
    ("webhook_endpoints", Scoping::Organization),
    ("webhook_events", Scoping::Organization),
    ("webhook_deliveries", Scoping::Organization),
    ("webhook_delivery_attempts", Scoping::Organization),
    // Model providers: an organization's connections, their sealed keys, the
    // models added from them and each environment's default.
    ("model_connections", Scoping::Organization),
    ("model_connection_credentials", Scoping::Organization),
    ("models", Scoping::Organization),
    ("default_models", Scoping::Organization),
    // Channels: the organization's tool levels and settings; everything
    // else is a workspace's. An app names its agent and manager without
    // referencing them, as history that outlives both.
    ("channel_tool_levels", Scoping::Organization),
    ("channel_settings", Scoping::Organization),
    ("channel_app_managers", Scoping::Workspace),
    ("channel_app_manager_credentials", Scoping::Workspace),
    ("channel_apps", Scoping::Workspace),
    ("channel_app_secrets", Scoping::Workspace),
    ("channel_inbound_events", Scoping::Workspace),
    ("channel_connections", Scoping::Workspace),
    ("channel_connection_credentials", Scoping::Workspace),
    ("channel_conversations", Scoping::Workspace),
    ("channel_people", Scoping::Workspace),
    ("channel_messages", Scoping::Workspace),
    ("channel_send_slots", Scoping::Workspace),
    ("agent_channels", Scoping::Workspace),
    ("channel_sessions", Scoping::Workspace),
    ("channel_dispatches", Scoping::Workspace),
    // Memory: the organization's types and default; each note is one
    // agent's, in one workspace and type.
    ("memory_types", Scoping::Organization),
    ("default_memory_types", Scoping::Organization),
    ("memory_notes", Scoping::Workspace),
    // Each run's memory call that changed a memory, or gave one the text it
    // held: one row per call, kept while its workspace is.
    ("memory_calls", Scoping::Workspace),
    // A deleted workspace's events stay in the log.
    ("audit_events", Scoping::History),
];

struct Column {
    name: String,
    declared_type: String,
    not_null: bool,
    primary_key: bool,
}

/// One foreign key: the parent table and its (child, parent) column pairs.
struct ForeignKey {
    parent: String,
    columns: Vec<(String, String)>,
    on_delete: String,
}

/// A database in a directory of its own, removed with everything in it
/// (the WAL and shared-memory files too) when the test is done.
/// Whether `table` is declared workspace-scoped; `None` for a name that
/// isn't a declared table.
pub(crate) fn workspace_scoped(table: &str) -> Option<bool> {
    TABLES
        .iter()
        .find(|(name, _)| *name == table)
        .map(|(_, scoping)| matches!(scoping, Scoping::Workspace))
}

pub(crate) struct Temporary {
    pub(crate) database: Database,
    pub(crate) directory: TemporaryDirectory,
}

pub(crate) struct TemporaryDirectory(pub(crate) PathBuf);

impl TemporaryDirectory {
    pub(crate) fn new() -> Self {
        let path = std::env::temp_dir().join(format!("zupflow-db-{}", uuid::Uuid::now_v7().simple()));
        std::fs::create_dir(&path).unwrap();
        Self(path)
    }

    pub(crate) fn file(&self) -> PathBuf {
        self.0.join("zupflow.sqlite")
    }
}

impl Drop for TemporaryDirectory {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

pub(crate) async fn temporary() -> Temporary {
    let directory = TemporaryDirectory::new();
    let database = Database::open(&directory.file()).await.unwrap();
    Temporary { database, directory }
}

async fn tables(database: &Database) -> Vec<String> {
    sqlx::query_scalar(
        "SELECT name FROM sqlite_schema WHERE type = 'table' AND name NOT LIKE 'sqlite_%' \
         AND name != '_sqlx_migrations' ORDER BY name",
    )
    .fetch_all(database.pool())
    .await
    .unwrap()
}

async fn columns(database: &Database, table: &str) -> Vec<Column> {
    sqlx::query("SELECT name, type, \"notnull\", pk FROM pragma_table_info(?) ORDER BY cid")
        .bind(table)
        .fetch_all(database.pool())
        .await
        .unwrap()
        .iter()
        .map(|row| Column {
            name: row.get("name"),
            declared_type: row.get("type"),
            not_null: row.get::<i64, _>("notnull") == 1,
            primary_key: row.get::<i64, _>("pk") > 0,
        })
        .collect()
}

async fn foreign_keys(database: &Database, table: &str) -> Vec<ForeignKey> {
    let rows = sqlx::query(
        "SELECT id, \"table\", \"from\", \"to\", on_delete FROM pragma_foreign_key_list(?) ORDER BY id, seq",
    )
    .bind(table)
    .fetch_all(database.pool())
    .await
    .unwrap();
    let mut keys: Vec<(i64, ForeignKey)> = Vec::new();
    for row in rows {
        let id: i64 = row.get("id");
        let pair = (row.get("from"), row.get("to"));
        match keys.last_mut() {
            Some((last, key)) if *last == id => key.columns.push(pair),
            _ => keys.push((
                id,
                ForeignKey {
                    parent: row.get("table"),
                    columns: vec![pair],
                    on_delete: row.get("on_delete"),
                },
            )),
        }
    }
    keys.into_iter().map(|(_, key)| key).collect()
}

fn starts_with(table: &str, columns: &[Column], expected: &[&str]) {
    let names: Vec<&str> = columns.iter().map(|column| column.name.as_str()).collect();
    assert!(
        names.starts_with(expected),
        "{table} must start with exactly {expected:?}, starts {names:?}"
    );
    for column in &columns[..expected.len()] {
        assert_eq!(column.declared_type, "UUID", "{table}.{} is UUID", column.name);
        // Declared, not implied: SQLite lets a PRIMARY KEY column hold NULL.
        assert!(column.not_null, "{table}.{} is declared NOT NULL", column.name);
    }
    assert!(columns[0].primary_key, "{table}.id is the primary key");
    assert_eq!(
        columns.iter().filter(|column| column.primary_key).count(),
        1,
        "{table} has `id` alone as its primary key"
    );
}

fn has_key(keys: &[ForeignKey], parent: &str, pairs: &[(&str, &str)]) -> bool {
    keys.iter().any(|key| {
        key.parent == parent
            && key.columns.len() == pairs.len()
            && pairs
                .iter()
                .all(|(from, to)| key.columns.iter().any(|(f, t)| f == from && t == to))
    })
}

#[tokio::test]
async fn holds_every_table_to_the_isolation_rules() {
    let Temporary {
        database,
        directory: _directory,
    } = temporary().await;
    let declared: HashSet<&str> = TABLES.iter().map(|(name, _)| *name).collect();
    let actual = tables(&database).await;
    for table in &actual {
        assert!(declared.contains(table.as_str()), "{table} isn't declared in schema.rs");
    }
    assert_eq!(actual.len(), TABLES.len(), "every declared table exists");

    let global: HashSet<&str> = TABLES
        .iter()
        .filter(|(_, scoping)| matches!(scoping, Scoping::Global))
        .map(|(name, _)| *name)
        .collect();
    // Keeping history is a decision, not a convenience: one table does.
    let history: HashSet<&str> = TABLES
        .iter()
        .filter(|(_, scoping)| matches!(scoping, Scoping::History))
        .map(|(name, _)| *name)
        .collect();
    assert_eq!(
        history,
        HashSet::from(["audit_events"]),
        "only the audit log keeps history"
    );
    let workspace_scoped: HashSet<&str> = TABLES
        .iter()
        .filter(|(_, scoping)| matches!(scoping, Scoping::Workspace))
        .map(|(name, _)| *name)
        .collect();

    for (table, scoping) in TABLES {
        let columns = columns(&database, table).await;
        let keys = foreign_keys(&database, table).await;
        match scoping {
            Scoping::Root => starts_with(table, &columns, &["id"]),
            Scoping::Global => {
                for column in &columns {
                    assert!(
                        column.name != "organization_id" && column.name != "workspace_id",
                        "{table} is global, so it holds no {}",
                        column.name
                    );
                }
                for key in &keys {
                    assert!(
                        global.contains(key.parent.as_str()),
                        "{table} is global, so it references only global tables, not {}",
                        key.parent
                    );
                }
            }
            Scoping::Organization | Scoping::History => {
                starts_with(table, &columns, &["id", "organization_id"]);
                assert!(
                    has_key(&keys, "organizations", &[("organization_id", "id")]),
                    "{table}.organization_id references organizations"
                );
            }
            Scoping::Workspace => starts_with(table, &columns, &["id", "organization_id", "workspace_id"]),
        }

        // History names a workspace and never references it, so nothing
        // it holds goes when the workspace does.
        if matches!(scoping, Scoping::History) {
            let workspace = columns.iter().find(|column| column.name == "workspace_id");
            assert_eq!(
                workspace.map(|column| column.declared_type.as_str()),
                Some("UUID"),
                "{table} keeps history of workspaces, so it names one by UUID"
            );
            assert!(
                keys.iter().all(|key| key.parent == "organizations"),
                "{table} keeps history: it references its organization only"
            );
            assert!(
                keys.iter().all(|key| key.on_delete == "CASCADE"),
                "{table}'s rows go with their organization"
            );
        }
        // Otherwise a workspace column, required or not, always references
        // the workspace together with its organization.
        else if columns.iter().any(|column| column.name == "workspace_id") {
            assert!(
                has_key(
                    &keys,
                    "workspaces",
                    &[("organization_id", "organization_id"), ("workspace_id", "id")]
                ),
                "{table} references workspaces by (organization_id, workspace_id)"
            );
        }

        // No reference crosses a boundary: every key to a scoped table other
        // than the root carries the organization, and the workspace too when
        // the parent is workspace-scoped.
        for key in &keys {
            if key.parent == "organizations" || global.contains(key.parent.as_str()) {
                continue;
            }
            assert!(
                key.columns
                    .iter()
                    .any(|(from, to)| from == "organization_id" && to == "organization_id"),
                "{table} → {} carries organization_id",
                key.parent
            );
            if workspace_scoped.contains(key.parent.as_str()) {
                assert!(
                    key.columns
                        .iter()
                        .any(|(from, to)| from == "workspace_id" && to == "workspace_id"),
                    "{table} → {} carries workspace_id",
                    key.parent
                );
            }
        }
    }
}

#[tokio::test]
async fn enforces_foreign_keys() {
    let Temporary {
        database,
        directory: _directory,
    } = temporary().await;
    let enabled: i64 = sqlx::query_scalar("PRAGMA foreign_keys")
        .fetch_one(database.pool())
        .await
        .unwrap();
    assert_eq!(enabled, 1);
}

#[cfg(unix)]
#[tokio::test]
async fn creates_the_file_for_its_owner_only() {
    use std::os::unix::fs::PermissionsExt;
    let Temporary {
        database: _database,
        directory,
    } = temporary().await;
    let mode = std::fs::metadata(directory.file()).unwrap().permissions().mode();
    assert_eq!(mode & 0o777, 0o600);
}

/// A migration already applied is never edited: the migrator refuses a
/// database whose record of one doesn't match the file.
#[tokio::test]
async fn refuses_a_migration_changed_after_it_was_applied() {
    let Temporary { database, directory } = temporary().await;
    sqlx::query("UPDATE _sqlx_migrations SET checksum = x'00' WHERE version = 1")
        .execute(database.pool())
        .await
        .unwrap();
    database.pool().close().await;
    assert!(matches!(
        Database::open(&directory.file()).await,
        Err(crate::DatabaseError::Migrate(_))
    ));
}

/// Migration 0027 rebuilds `apps`, `workspace_apps` and `installations` with
/// foreign keys off: what other tables hold for them stays, every slug
/// becomes a key, and every installation gets a short ID, recorded in its
/// workspace. Foreign keys are on again once it's done.
#[tokio::test]
async fn keeps_what_references_apps_and_installations_through_migration_0027() {
    use std::str::FromStr;

    use sqlx::sqlite::SqliteConnectOptions;

    let directory = TemporaryDirectory::new();
    let earlier = directory.0.join("migrations");
    std::fs::create_dir(&earlier).unwrap();
    let source = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("migrations");
    for entry in std::fs::read_dir(&source).unwrap() {
        let path = entry.unwrap().path();
        let name = path.file_name().unwrap().to_string_lossy().into_owned();
        if name.as_str() < "0027" {
            std::fs::copy(&path, earlier.join(&name)).unwrap();
        }
    }
    let options = SqliteConnectOptions::from_str("sqlite:")
        .unwrap()
        .filename(directory.file())
        .create_if_missing(true)
        .foreign_keys(true);
    let pool = sqlx::SqlitePool::connect_with(options).await.unwrap();
    sqlx::migrate::Migrator::new(earlier.as_path())
        .await
        .unwrap()
        .run(&pool)
        .await
        .unwrap();
    let hex = |bytes: &[u8]| bytes.iter().map(|byte| format!("{byte:02x}")).collect::<String>();
    let blob = |n: u8| {
        let mut id = [0u8; 16];
        id[15] = n;
        id.to_vec()
    };
    for statement in [
        "INSERT INTO organizations (id, name, slug, created_at) VALUES (?1, 'Org', 'org', 0)",
        "INSERT INTO workspaces (id, organization_id, environment, name, slug, created_at) \
         VALUES (?2, ?1, 'sandbox', 'W', 'w', 0)",
        "INSERT INTO apps (id, organization_id, kind, name, slug, description, icon_glyph, icon_color, auth, tools, \
         version, created_at, updated_at) \
         VALUES (?3, ?1, 'mcp', 'G', 'google-workspace', '', 'G', '#0E7490', '{}', '[]', 1, 0, 0)",
        "INSERT INTO apps (id, organization_id, kind, name, slug, description, icon_glyph, icon_color, auth, tools, \
         version, created_at, updated_at) \
         VALUES (?4, ?1, 'mcp', 'N', '9-lives', '', 'N', '#0E7490', '{}', '[]', 1, 0, 0)",
        "INSERT INTO workspace_apps (id, organization_id, workspace_id, kind, name, slug, description, icon_glyph, \
         icon_color, auth, tools, version, created_at, updated_at) \
         VALUES (?5, ?1, ?2, 'mcp', 'G', 'google-workspace', '', 'G', '#0E7490', '{}', '[]', 1, 0, 0)",
        "INSERT INTO installations (id, organization_id, workspace_id, catalog_app_id, label, status, \
         configuration_version, granted_scopes, created_at, updated_at) \
         VALUES (?6, ?1, ?2, ?3, 'Main', 'disconnected', 1, '[]', 0, 0)",
        "INSERT INTO installations (id, organization_id, workspace_id, workspace_app_id, label, status, \
         configuration_version, granted_scopes, created_at, updated_at) \
         VALUES (?7, ?1, ?2, ?5, 'Own', 'disconnected', 1, '[]', 0, 0)",
        "INSERT INTO installation_credentials (id, organization_id, workspace_id, installation_id, version, key_id, \
         wrapped_key, nonce, ciphertext, created_at) \
         VALUES (?8, ?1, ?2, ?6, 1, 'k', x'00', x'000000000000000000000000', x'00', 0)",
        "INSERT INTO app_tool_levels (id, organization_id, app_id, name, level, confirmed, destructive, updated_at) \
         VALUES (?9, ?1, ?3, 'search', 'allow', 1, 0, 0)",
        // Two workspaces held the same slug; the older keeps it as a key.
        "INSERT INTO workspaces (id, organization_id, environment, name, slug, created_at) \
         VALUES (?10, ?1, 'sandbox', 'V', 'v', 0)",
        "INSERT INTO workspace_apps (id, organization_id, workspace_id, kind, name, slug, description, icon_glyph, \
         icon_color, auth, tools, version, created_at, updated_at) \
         VALUES (?11, ?1, ?2, 'mcp', 'T', 'tools', '', 'T', '#0E7490', '{}', '[]', 1, 1, 1)",
        "INSERT INTO workspace_apps (id, organization_id, workspace_id, kind, name, slug, description, icon_glyph, \
         icon_color, auth, tools, version, created_at, updated_at) \
         VALUES (?12, ?1, ?10, 'mcp', 'T', 'tools', '', 'T', '#0E7490', '{}', '[]', 1, 2, 2)",
        "INSERT INTO installations (id, organization_id, workspace_id, workspace_app_id, label, status, \
         configuration_version, granted_scopes, created_at, updated_at) \
         VALUES (?13, ?1, ?10, ?12, 'Other', 'disconnected', 1, '[]', 0, 0)",
    ] {
        sqlx::query(statement)
            .bind(blob(1))
            .bind(blob(2))
            .bind(blob(3))
            .bind(blob(4))
            .bind(blob(5))
            .bind(blob(6))
            .bind(blob(7))
            .bind(blob(8))
            .bind(blob(9))
            .bind(blob(10))
            .bind(blob(11))
            .bind(blob(12))
            .bind(blob(13))
            .execute(&pool)
            .await
            .unwrap_or_else(|error| panic!("{statement}: {error}"));
    }
    pool.close().await;

    let database = Database::open(&directory.file()).await.unwrap();
    let pool = database.pool();
    let catalog: Vec<String> = sqlx::query_scalar("SELECT key FROM apps ORDER BY id")
        .fetch_all(pool)
        .await
        .unwrap();
    assert_eq!(catalog[0], "google_workspace", "hyphens become underscores");
    assert!(
        catalog[1].starts_with("app_") && zupflow_core::apps::is_app_key(&catalog[1]),
        "a slug that makes no key gets one: {}",
        catalog[1]
    );
    let own: Vec<String> = sqlx::query_scalar("SELECT key FROM workspace_apps ORDER BY id")
        .fetch_all(pool)
        .await
        .unwrap();
    assert_eq!(
        own[0],
        format!("app_{}", &hex(&blob(5))[12..]),
        "a workspace app never repeats a catalog key"
    );
    assert_eq!(own[1], "tools", "the oldest of a slug two workspaces held keeps it");
    assert_eq!(
        own[2],
        format!("app_{}", &hex(&blob(12))[12..]),
        "a younger one gets its own"
    );
    for key in &own {
        assert!(zupflow_core::apps::is_app_key(key), "{key}");
    }
    // Short IDs follow each workspace's order, through a bijection, so none collide.
    let short_ids: Vec<String> = sqlx::query_scalar("SELECT short_id FROM installations ORDER BY id")
        .fetch_all(pool)
        .await
        .unwrap();
    let spelled = |n: u32| zupflow_core::installations::ShortId::from_bits(n.wrapping_mul(625_341_585) & 0x3FFF_FFFF);
    assert_eq!(
        short_ids,
        [spelled(0).as_str(), spelled(1).as_str(), spelled(0).as_str()],
        "first and second in one workspace, first in the other"
    );
    let recorded: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM installation_short_ids s JOIN installations i \
         ON i.organization_id = s.organization_id AND i.workspace_id = s.workspace_id AND i.short_id = s.short_id",
    )
    .fetch_one(pool)
    .await
    .unwrap();
    assert_eq!(recorded, 3, "each short ID recorded in its workspace");
    for (table, expected) in [("installation_credentials", 1), ("app_tool_levels", 1)] {
        let count: i64 = sqlx::query_scalar(sqlx::AssertSqlSafe(format!("SELECT count(*) FROM {table}")))
            .fetch_one(pool)
            .await
            .unwrap();
        assert_eq!(count, expected, "{table} keeps its rows");
    }
    let violations: i64 = sqlx::query_scalar("SELECT count(*) FROM pragma_foreign_key_check")
        .fetch_one(pool)
        .await
        .unwrap();
    assert_eq!(violations, 0);
    // Every connection enforces foreign keys again, the migrating one
    // included: holding as many as the pool opens reaches each.
    let mut held = Vec::new();
    for _ in 0..8 {
        let mut connection = pool.acquire().await.unwrap();
        let enabled: i64 = sqlx::query_scalar("PRAGMA foreign_keys")
            .fetch_one(&mut *connection)
            .await
            .unwrap();
        assert_eq!(enabled, 1);
        held.push(connection);
    }
    drop(held);
    let removed = sqlx::query("DELETE FROM apps WHERE key = 'google_workspace'")
        .execute(pool)
        .await;
    assert!(removed.is_err(), "an installation still references the app");
}

#[tokio::test]
async fn keeps_agents_and_their_grants_through_migration_0031() {
    use std::str::FromStr;

    use sqlx::sqlite::SqliteConnectOptions;

    let directory = TemporaryDirectory::new();
    let earlier = directory.0.join("migrations");
    std::fs::create_dir(&earlier).unwrap();
    let source = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("migrations");
    for entry in std::fs::read_dir(&source).unwrap() {
        let path = entry.unwrap().path();
        let name = path.file_name().unwrap().to_string_lossy().into_owned();
        if name.as_str() < "0031" {
            std::fs::copy(&path, earlier.join(&name)).unwrap();
        }
    }
    let options = SqliteConnectOptions::from_str("sqlite:")
        .unwrap()
        .filename(directory.file())
        .create_if_missing(true)
        .foreign_keys(true);
    let pool = sqlx::SqlitePool::connect_with(options).await.unwrap();
    sqlx::migrate::Migrator::new(earlier.as_path())
        .await
        .unwrap()
        .run(&pool)
        .await
        .unwrap();
    let blob = |n: u8| {
        let mut id = [0u8; 16];
        id[15] = n;
        id.to_vec()
    };
    for statement in [
        "INSERT INTO organizations (id, name, slug, created_at) VALUES (?1, 'Org', 'org', 0)",
        "INSERT INTO workspaces (id, organization_id, environment, name, slug, created_at) \
         VALUES (?2, ?1, 'sandbox', 'W', 'w', 0)",
        "INSERT INTO apps (id, organization_id, kind, name, key, description, icon_glyph, icon_color, auth, tools, \
         version, created_at, updated_at) \
         VALUES (?3, ?1, 'mcp', 'T', 'tools', '', 'T', '#0E7490', '{}', '[]', 1, 0, 0)",
        "INSERT INTO installation_short_ids (id, organization_id, workspace_id, short_id, created_at) \
         VALUES (?4, ?1, ?2, 'abcdef', 0)",
        "INSERT INTO installations (id, organization_id, workspace_id, catalog_app_id, short_id, label, status, \
         configuration_version, granted_scopes, created_at, updated_at) \
         VALUES (?5, ?1, ?2, ?3, 'abcdef', 'Main', 'disconnected', 1, '[]', 0, 0)",
        // An agent on a deployment's model, by the ID it was listed under.
        "INSERT INTO agents (id, organization_id, workspace_id, name, description, model, instructions, status, \
         created_at, updated_at) \
         VALUES (?6, ?1, ?2, 'Helper', 'Helps.', 'model-balanced', 'Be brief.', 'paused', 1, 2)",
        "INSERT INTO agent_grants (id, organization_id, workspace_id, agent_id, installation_id, tools, \
         approval_required, created_at, updated_at) \
         VALUES (?7, ?1, ?2, ?6, ?5, '[\"lookup\"]', '[]', 0, 0)",
    ] {
        sqlx::query(statement)
            .bind(blob(1))
            .bind(blob(2))
            .bind(blob(3))
            .bind(blob(4))
            .bind(blob(5))
            .bind(blob(6))
            .bind(blob(7))
            .execute(&pool)
            .await
            .unwrap_or_else(|error| panic!("{statement}: {error}"));
    }
    pool.close().await;

    let database = Database::open(&directory.file()).await.unwrap();
    let pool = database.pool();
    type AgentRow = (Vec<u8>, String, String, Option<Vec<u8>>, String, String, i64, i64);
    let agent: AgentRow = sqlx::query_as(
        "SELECT id, name, description, model_id, instructions, status, created_at, updated_at FROM agents",
    )
    .fetch_one(pool)
    .await
    .unwrap();
    assert_eq!(
        agent,
        (
            blob(6),
            "Helper".to_owned(),
            "Helps.".to_owned(),
            None,
            "Be brief.".to_owned(),
            "paused".to_owned(),
            1,
            2
        ),
        "kept as it was, on its environment's default"
    );
    let grants: i64 = sqlx::query_scalar("SELECT count(*) FROM agent_grants")
        .fetch_one(pool)
        .await
        .unwrap();
    assert_eq!(grants, 1, "the grant survives the rebuilt table");
    let violations: i64 = sqlx::query_scalar("SELECT count(*) FROM pragma_foreign_key_check")
        .fetch_one(pool)
        .await
        .unwrap();
    assert_eq!(violations, 0);
    let indexes: Vec<String> = sqlx::query_scalar("SELECT name FROM pragma_index_list('agents') WHERE origin = 'c'")
        .fetch_all(pool)
        .await
        .unwrap();
    // Made again; a later rebuild may add more.
    for index in ["agents_by_model", "agents_by_name"] {
        assert!(indexes.iter().any(|name| name == index), "{index}");
    }
    let mut held = Vec::new();
    for _ in 0..8 {
        let mut connection = pool.acquire().await.unwrap();
        let enabled: i64 = sqlx::query_scalar("PRAGMA foreign_keys")
            .fetch_one(&mut *connection)
            .await
            .unwrap();
        assert_eq!(enabled, 1);
        held.push(connection);
    }
    drop(held);
    // The agent's grants still go with it, and the agent with its workspace.
    sqlx::query("DELETE FROM agents WHERE organization_id = ? AND id = ?")
        .bind(blob(1))
        .bind(blob(6))
        .execute(pool)
        .await
        .unwrap();
    let grants: i64 = sqlx::query_scalar("SELECT count(*) FROM agent_grants")
        .fetch_one(pool)
        .await
        .unwrap();
    assert_eq!(grants, 0, "a grant goes with its agent");
}

#[tokio::test]
async fn keeps_tools_through_migration_0033_and_holds_definitions_to_the_ceiling() {
    use std::str::FromStr;

    use sqlx::sqlite::SqliteConnectOptions;
    use zupflow_core::tools::MAX_DEFINITION_BYTES_CEILING;

    let directory = TemporaryDirectory::new();
    let earlier = directory.0.join("migrations");
    std::fs::create_dir(&earlier).unwrap();
    let source = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("migrations");
    for entry in std::fs::read_dir(&source).unwrap() {
        let path = entry.unwrap().path();
        let name = path.file_name().unwrap().to_string_lossy().into_owned();
        if name.as_str() < "0033" {
            std::fs::copy(&path, earlier.join(&name)).unwrap();
        }
    }
    let options = SqliteConnectOptions::from_str("sqlite:")
        .unwrap()
        .filename(directory.file())
        .create_if_missing(true)
        .foreign_keys(true);
    let pool = sqlx::SqlitePool::connect_with(options).await.unwrap();
    sqlx::migrate::Migrator::new(earlier.as_path())
        .await
        .unwrap()
        .run(&pool)
        .await
        .unwrap();
    let blob = |n: u8| {
        let mut id = [0u8; 16];
        id[15] = n;
        id.to_vec()
    };
    let hash = |n: u8| vec![n; 32];
    for statement in [
        "INSERT INTO organizations (id, name, slug, created_at) VALUES (?1, 'Org', 'org', 0)",
        "INSERT INTO workspaces (id, organization_id, environment, name, slug, created_at) \
         VALUES (?2, ?1, 'sandbox', 'W', 'w', 0)",
        "INSERT INTO apps (id, organization_id, kind, name, key, description, icon_glyph, icon_color, auth, tools, \
         version, created_at, updated_at) \
         VALUES (?3, ?1, 'mcp', 'T', 'tools', '', 'T', '#0E7490', '{}', '[]', 1, 0, 0)",
        "INSERT INTO installation_short_ids (id, organization_id, workspace_id, short_id, created_at) \
         VALUES (?4, ?1, ?2, 'abcdef', 0)",
        "INSERT INTO installations (id, organization_id, workspace_id, catalog_app_id, short_id, label, status, \
         configuration_version, granted_scopes, created_at, updated_at) \
         VALUES (?5, ?1, ?2, ?3, 'abcdef', 'Main', 'connected', 1, '[]', 0, 0)",
        "INSERT INTO installation_tools (id, organization_id, workspace_id, installation_id, name, effect, \
         pinned_definition, pinned_hash, latest_definition, latest_hash, first_seen_at, seen_at, changed_at, gone_at) \
         VALUES (?6, ?1, ?2, ?5, 'lookup', 'read', '{\"name\":\"lookup\"}', ?7, \
         '{\"description\":\"v2\",\"name\":\"lookup\"}', ?8, 1, 2, 3, NULL)",
    ] {
        sqlx::query(statement)
            .bind(blob(1))
            .bind(blob(2))
            .bind(blob(3))
            .bind(blob(4))
            .bind(blob(5))
            .bind(blob(6))
            .bind(hash(7))
            .bind(hash(8))
            .execute(&pool)
            .await
            .unwrap_or_else(|error| panic!("{statement}: {error}"));
    }
    pool.close().await;

    let database = Database::open(&directory.file()).await.unwrap();
    let pool = database.pool();
    type ToolRow = (
        Vec<u8>,
        String,
        String,
        String,
        Vec<u8>,
        Option<String>,
        Option<Vec<u8>>,
        i64,
        i64,
        Option<i64>,
    );
    let tool: ToolRow = sqlx::query_as(
        "SELECT id, name, effect, pinned_definition, pinned_hash, latest_definition, latest_hash, first_seen_at, \
         seen_at, changed_at FROM installation_tools",
    )
    .fetch_one(pool)
    .await
    .unwrap();
    assert_eq!(
        tool,
        (
            blob(6),
            "lookup".to_owned(),
            "read".to_owned(),
            r#"{"name":"lookup"}"#.to_owned(),
            hash(7),
            Some(r#"{"description":"v2","name":"lookup"}"#.to_owned()),
            Some(hash(8)),
            1,
            2,
            Some(3),
        ),
        "a tool is kept as it was"
    );
    assert!(foreign_keys(&database, "installation_tools").await.len() >= 2);

    // The store holds definitions to `MAX_DEFINITION_BYTES`; the table only
    // to the ceiling, counted in bytes, so the limit can rise without a
    // migration.
    let definition = |bytes: usize| {
        let wrapper = r#"{"description":""}"#.len();
        // A two-byte character, so a check counting characters would let this past.
        format!(r#"{{"description":"{}"}}"#, "é".repeat((bytes - wrapper) / 2))
    };
    let insert = |name: &'static str, definition: String| {
        sqlx::query(
            "INSERT INTO installation_tools (id, organization_id, workspace_id, installation_id, name, effect, \
             pinned_definition, pinned_hash, first_seen_at, seen_at) VALUES (?1, ?2, ?3, ?4, ?5, 'read', ?6, ?7, 0, 0)",
        )
        .bind(uuid::Uuid::now_v7().as_bytes().to_vec())
        .bind(blob(1))
        .bind(blob(2))
        .bind(blob(5))
        .bind(name)
        .bind(definition)
        .bind(hash(9))
        .execute(pool)
    };
    let at_ceiling = definition(MAX_DEFINITION_BYTES_CEILING);
    assert_eq!(at_ceiling.len(), MAX_DEFINITION_BYTES_CEILING);
    insert("at_ceiling", at_ceiling)
        .await
        .expect("a definition at the ceiling is kept");
    let over = definition(MAX_DEFINITION_BYTES_CEILING + 2);
    assert!(over.len() > MAX_DEFINITION_BYTES_CEILING);
    assert!(over.chars().count() < MAX_DEFINITION_BYTES_CEILING);
    assert!(
        insert("over", over).await.is_err(),
        "a definition over the ceiling is refused"
    );
}

/// Migration 0035 rebuilds `connect_sessions` with foreign keys off: every
/// session keeps what it held, its authorization in progress stays with it,
/// the indexes are back, and foreign keys are on again once it's done.
#[tokio::test]
async fn keeps_connect_sessions_and_their_authorizations_through_migration_0035() {
    use std::str::FromStr;

    use sqlx::sqlite::SqliteConnectOptions;

    let directory = TemporaryDirectory::new();
    let earlier = directory.0.join("migrations");
    std::fs::create_dir(&earlier).unwrap();
    let source = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("migrations");
    for entry in std::fs::read_dir(&source).unwrap() {
        let path = entry.unwrap().path();
        let name = path.file_name().unwrap().to_string_lossy().into_owned();
        if name.as_str() < "0035" {
            std::fs::copy(&path, earlier.join(&name)).unwrap();
        }
    }
    let options = SqliteConnectOptions::from_str("sqlite:")
        .unwrap()
        .filename(directory.file())
        .create_if_missing(true)
        .foreign_keys(true);
    let pool = sqlx::SqlitePool::connect_with(options).await.unwrap();
    sqlx::migrate::Migrator::new(earlier.as_path())
        .await
        .unwrap()
        .run(&pool)
        .await
        .unwrap();
    let blob = |n: u8| {
        let mut id = [0u8; 16];
        id[15] = n;
        id.to_vec()
    };
    let hash = |n: u8| vec![n; 32];
    for statement in [
        "INSERT INTO organizations (id, name, slug, created_at) VALUES (?1, 'Org', 'org', 0)",
        "INSERT INTO workspaces (id, organization_id, environment, name, slug, created_at) \
         VALUES (?2, ?1, 'sandbox', 'W', 'w', 0)",
        "INSERT INTO apps (id, organization_id, kind, name, key, description, icon_glyph, icon_color, auth, tools, \
         version, created_at, updated_at) \
         VALUES (?3, ?1, 'mcp', 'T', 'tools', '', 'T', '#0E7490', '{}', '[]', 1, 0, 0)",
        "INSERT INTO workspace_apps (id, organization_id, workspace_id, kind, name, key, description, icon_glyph, \
         icon_color, auth, tools, version, created_at, updated_at) \
         VALUES (?4, ?1, ?2, 'mcp', 'O', 'own', '', 'O', '#0E7490', '{}', '[]', 1, 0, 0)",
        "INSERT INTO installation_short_ids (id, organization_id, workspace_id, short_id, created_at) \
         VALUES (?5, ?1, ?2, 'abcdef', 0)",
        "INSERT INTO installations (id, organization_id, workspace_id, catalog_app_id, short_id, label, status, \
         configuration_version, granted_scopes, created_at, updated_at) \
         VALUES (?6, ?1, ?2, ?3, 'abcdef', 'Main', 'connected', 1, '[]', 0, 0)",
        // A pending session of a catalog app, with its authorization in progress.
        "INSERT INTO connect_sessions (id, organization_id, workspace_id, environment, catalog_app_id, \
         configuration_version, intent, label, status, return_url, requested_scopes, reference_hash, created_at, \
         expires_at, authorization_attempt) \
         VALUES (?7, ?1, ?2, 'sandbox', ?3, 1, 'create', 'Main', 'pending', 'https://back.example/done', \
         '[\"read\"]', ?9, 10, 20, 1)",
        "INSERT INTO connect_authorizations (id, organization_id, workspace_id, session_id, attempt, state_hash, \
         key_id, wrapped_key, nonce, ciphertext, created_at) \
         VALUES (?11, ?1, ?2, ?7, 1, ?12, 'k', x'00', x'000000000000000000000000', x'00', 11)",
        // A completed reconnect of a workspace app's installation, and a failed one.
        "INSERT INTO connect_sessions (id, organization_id, workspace_id, environment, workspace_app_id, \
         configuration_version, intent, installation_id, label, status, requested_scopes, reference_hash, \
         created_at, expires_at, completed_at, failure_code) \
         VALUES (?8, ?1, ?2, 'sandbox', ?4, 2, 'reconnect', ?6, 'Main', 'completed', '[]', ?10, 30, 40, 35, NULL)",
        "INSERT INTO connect_sessions (id, organization_id, workspace_id, environment, catalog_app_id, \
         configuration_version, intent, label, status, requested_scopes, reference_hash, created_at, expires_at, \
         failure_code) \
         VALUES (?13, ?1, ?2, 'sandbox', ?3, 1, 'create', 'Late', 'failed', '[]', ?14, 50, 60, 'access_denied')",
    ] {
        sqlx::query(statement)
            .bind(blob(1))
            .bind(blob(2))
            .bind(blob(3))
            .bind(blob(4))
            .bind(blob(5))
            .bind(blob(6))
            .bind(blob(7))
            .bind(blob(8))
            .bind(hash(9))
            .bind(hash(10))
            .bind(blob(11))
            .bind(hash(12))
            .bind(blob(13))
            .bind(hash(14))
            .execute(&pool)
            .await
            .unwrap_or_else(|error| panic!("{statement}: {error}"));
    }
    let before: Vec<SessionRow> = sqlx::query_as(SESSIONS).fetch_all(&pool).await.unwrap();
    assert_eq!(before.len(), 3);
    pool.close().await;

    let database = Database::open(&directory.file()).await.unwrap();
    let pool = database.pool();
    let after: Vec<SessionRow> = sqlx::query_as(SESSIONS).fetch_all(pool).await.unwrap();
    assert_eq!(after, before, "every session kept as it was");
    let targets: Vec<(Option<String>, Option<Vec<u8>>)> =
        sqlx::query_as("SELECT target_kind, target_app_id FROM connect_sessions ORDER BY id")
            .fetch_all(pool)
            .await
            .unwrap();
    assert!(
        targets.iter().all(|target| *target == (None, None)),
        "an app's session has no target"
    );
    let authorization: (Vec<u8>, Vec<u8>, i64, Vec<u8>) =
        sqlx::query_as("SELECT id, session_id, attempt, state_hash FROM connect_authorizations")
            .fetch_one(pool)
            .await
            .unwrap();
    assert_eq!(
        authorization,
        (blob(11), blob(7), 1, hash(12)),
        "the authorization in progress stays with its session"
    );
    let violations: i64 = sqlx::query_scalar("SELECT count(*) FROM pragma_foreign_key_check")
        .fetch_one(pool)
        .await
        .unwrap();
    assert_eq!(violations, 0);
    let mut indexes: Vec<String> =
        sqlx::query_scalar("SELECT name FROM pragma_index_list('connect_sessions') WHERE origin = 'c'")
            .fetch_all(pool)
            .await
            .unwrap();
    indexes.sort();
    assert_eq!(
        indexes,
        ["connect_sessions_by_workspace", "connect_sessions_pending_expiry"]
    );
    // Every connection enforces foreign keys again: holding as many as the
    // pool opens reaches each.
    let mut held = Vec::new();
    for _ in 0..8 {
        let mut connection = pool.acquire().await.unwrap();
        let enabled: i64 = sqlx::query_scalar("PRAGMA foreign_keys")
            .fetch_one(&mut *connection)
            .await
            .unwrap();
        assert_eq!(enabled, 1);
        held.push(connection);
    }
    drop(held);
    // The rebuilt table is still the authorization's parent: its session's
    // authorization goes with it.
    sqlx::query("DELETE FROM connect_sessions WHERE organization_id = ? AND workspace_id = ? AND id = ?")
        .bind(blob(1))
        .bind(blob(2))
        .bind(blob(7))
        .execute(pool)
        .await
        .unwrap();
    let authorizations: i64 = sqlx::query_scalar("SELECT count(*) FROM connect_authorizations")
        .fetch_one(pool)
        .await
        .unwrap();
    assert_eq!(authorizations, 0, "an authorization goes with its session");
}

#[tokio::test]
async fn keeps_agents_and_their_grants_through_migration_0039() {
    use std::str::FromStr;

    use sqlx::sqlite::SqliteConnectOptions;

    let directory = TemporaryDirectory::new();
    let earlier = directory.0.join("migrations");
    std::fs::create_dir(&earlier).unwrap();
    let source = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("migrations");
    for entry in std::fs::read_dir(&source).unwrap() {
        let path = entry.unwrap().path();
        let name = path.file_name().unwrap().to_string_lossy().into_owned();
        if name.as_str() < "0039" {
            std::fs::copy(&path, earlier.join(&name)).unwrap();
        }
    }
    let options = SqliteConnectOptions::from_str("sqlite:")
        .unwrap()
        .filename(directory.file())
        .create_if_missing(true)
        .foreign_keys(true);
    let pool = sqlx::SqlitePool::connect_with(options).await.unwrap();
    sqlx::migrate::Migrator::new(earlier.as_path())
        .await
        .unwrap()
        .run(&pool)
        .await
        .unwrap();
    let blob = |n: u8| {
        let mut id = [0u8; 16];
        id[15] = n;
        id.to_vec()
    };
    for statement in [
        "INSERT INTO organizations (id, name, slug, created_at) VALUES (?1, 'Org', 'org', 0)",
        "INSERT INTO workspaces (id, organization_id, environment, name, slug, created_at) \
         VALUES (?2, ?1, 'sandbox', 'W', 'w', 0)",
        "INSERT INTO model_connections (id, organization_id, environment, kind, label, key_version, key_last4, \
         key_updated_at, status, created_at, updated_at) \
         VALUES (?3, ?1, 'sandbox', 'openai', 'O', 1, 'abcd', 0, 'active', 0, 0)",
        "INSERT INTO models (id, organization_id, environment, connection_id, provider_model_id, name, author, \
         context_window, supports_tools, status, created_at, updated_at) \
         VALUES (?4, ?1, 'sandbox', ?3, 'gpt-5', 'GPT-5', 'openai', NULL, 1, 'available', 0, 0)",
        "INSERT INTO apps (id, organization_id, kind, name, key, description, icon_glyph, icon_color, auth, tools, \
         version, created_at, updated_at) \
         VALUES (?5, ?1, 'mcp', 'T', 'tools', '', 'T', '#0E7490', '{}', '[]', 1, 0, 0)",
        "INSERT INTO installation_short_ids (id, organization_id, workspace_id, short_id, created_at) \
         VALUES (?6, ?1, ?2, 'abcdef', 0)",
        "INSERT INTO installations (id, organization_id, workspace_id, catalog_app_id, short_id, label, status, \
         configuration_version, granted_scopes, created_at, updated_at) \
         VALUES (?7, ?1, ?2, ?5, 'abcdef', 'Main', 'disconnected', 1, '[]', 0, 0)",
        // An agent on a model of its own, and one on the default.
        "INSERT INTO agents (id, organization_id, workspace_id, name, description, model_id, instructions, status, \
         created_at, updated_at) \
         VALUES (?8, ?1, ?2, 'Helper', 'Helps.', ?4, 'Be brief.', 'paused', 1, 2)",
        "INSERT INTO agents (id, organization_id, workspace_id, name, description, model_id, instructions, status, \
         created_at, updated_at) \
         VALUES (?9, ?1, ?2, 'Writer', '', NULL, 'Write.', 'active', 3, 4)",
        "INSERT INTO agent_grants (id, organization_id, workspace_id, agent_id, installation_id, tools, \
         approval_required, created_at, updated_at) \
         VALUES (?10, ?1, ?2, ?8, ?7, '[\"lookup\"]', '[]', 0, 0)",
        // The first agent's channel, on an app's connection, and a session
        // of it in one conversation.
        "INSERT INTO channel_apps (id, organization_id, workspace_id, manager_id, agent_id, provider, \
         external_app_id, client_id, inbound_ref, status, provision_job_id, created_at, updated_at) \
         VALUES (?12, ?1, ?2, randomblob(16), ?8, 'slack', 'A1', 'C1', 'abcdefghijklmnopqrstuvwxyz234567', \
         'installed', randomblob(16), 0, 0)",
        "INSERT INTO installation_short_ids (id, organization_id, workspace_id, short_id, created_at) \
         VALUES (?13, ?1, ?2, 'bcdefg', 0)",
        "INSERT INTO channel_connections (id, organization_id, workspace_id, provider, app_id, short_id, label, \
         handler, status, team_id, identity_external_id, handle, granted_scopes, created_at, updated_at) \
         VALUES (?14, ?1, ?2, 'slack', ?12, 'bcdefg', 'Team', 'mention', 'connected', 'T1', 'U1', 'helper', '[]', \
         0, 0)",
        "INSERT INTO agent_channels (id, organization_id, workspace_id, agent_id, connection_id, tools, \
         approval_required, audience, audience_conversations, answers_dms, answers_mentions, thread_follow_up, \
         agent_messages, max_agent_hops, mid_run, senders, sender_list, allow_automated, allow_external, \
         reply_with_output, created_at, updated_at) \
         VALUES (?15, ?1, ?2, ?8, ?14, '[]', '[]', 'origin', '[]', 1, 1, 'off', 'ignore', 1, 'steer', 'anyone', \
         '[]', 0, 0, 0, 0, 0)",
        "INSERT INTO channel_conversations (id, organization_id, workspace_id, connection_id, external_id, kind, \
         is_external, identity_is_member, created_at, updated_at) \
         VALUES (?16, ?1, ?2, ?14, 'C1', 'channel', 0, 1, 0, 0)",
        "INSERT INTO channel_sessions (id, organization_id, workspace_id, agent_channel_id, conversation_id, \
         thread_key, session_id, created_at, updated_at) \
         VALUES (?17, ?1, ?2, ?15, ?16, '', ?18, 0, 0)",
    ] {
        let mut query = sqlx::query(statement);
        for n in 1..=18 {
            query = query.bind(blob(n));
        }
        query
            .execute(&pool)
            .await
            .unwrap_or_else(|error| panic!("{statement}: {error}"));
    }
    pool.close().await;

    let database = Database::open(&directory.file()).await.unwrap();
    let pool = database.pool();
    type AgentRow = (
        Vec<u8>,
        String,
        String,
        Option<Vec<u8>>,
        String,
        Option<Vec<u8>>,
        String,
        String,
        i64,
        i64,
    );
    let agents: Vec<AgentRow> = sqlx::query_as(
        "SELECT id, name, description, model_id, memory, memory_type_id, instructions, status, created_at, \
         updated_at FROM agents ORDER BY id",
    )
    .fetch_all(pool)
    .await
    .unwrap();
    assert_eq!(
        agents,
        [
            (
                blob(8),
                "Helper".to_owned(),
                "Helps.".to_owned(),
                Some(blob(4)),
                "default".to_owned(),
                None,
                "Be brief.".to_owned(),
                "paused".to_owned(),
                1,
                2
            ),
            (
                blob(9),
                "Writer".to_owned(),
                String::new(),
                None,
                "default".to_owned(),
                None,
                "Write.".to_owned(),
                "active".to_owned(),
                3,
                4
            ),
        ],
        "kept as they were, on the organization's default memory"
    );
    let count =
        |statement: &'static str| async move { sqlx::query_scalar::<_, i64>(statement).fetch_one(pool).await.unwrap() };
    assert_eq!(
        count("SELECT count(*) FROM agent_grants").await,
        1,
        "the grant survives the rebuilt table"
    );
    let channel: (Vec<u8>, Vec<u8>, Vec<u8>) = sqlx::query_as("SELECT id, agent_id, connection_id FROM agent_channels")
        .fetch_one(pool)
        .await
        .unwrap();
    assert_eq!(channel, (blob(15), blob(8), blob(14)), "and so does the channel");
    let session: (Vec<u8>, Vec<u8>, Vec<u8>) =
        sqlx::query_as("SELECT id, agent_channel_id, session_id FROM channel_sessions")
            .fetch_one(pool)
            .await
            .unwrap();
    assert_eq!(session, (blob(17), blob(15), blob(18)), "and its session");
    let violations: i64 = sqlx::query_scalar("SELECT count(*) FROM pragma_foreign_key_check")
        .fetch_one(pool)
        .await
        .unwrap();
    assert_eq!(violations, 0);
    let mut indexes: Vec<String> =
        sqlx::query_scalar("SELECT name FROM pragma_index_list('agents') WHERE origin = 'c'")
            .fetch_all(pool)
            .await
            .unwrap();
    indexes.sort();
    assert_eq!(indexes, ["agents_by_memory_type", "agents_by_model", "agents_by_name"]);
    // Every connection enforces foreign keys again: holding as many as the
    // pool opens reaches each.
    let mut held = Vec::new();
    for _ in 0..8 {
        let mut connection = pool.acquire().await.unwrap();
        let enabled: i64 = sqlx::query_scalar("PRAGMA foreign_keys")
            .fetch_one(&mut *connection)
            .await
            .unwrap();
        assert_eq!(enabled, 1);
        held.push(connection);
    }
    drop(held);
    // The rebuilt table still references its model, and now its memory type.
    let removed = sqlx::query("DELETE FROM models WHERE organization_id = ? AND id = ?")
        .bind(blob(1))
        .bind(blob(4))
        .execute(pool)
        .await;
    assert!(removed.is_err(), "an agent still names the model");
    sqlx::query(
        "INSERT INTO memory_types (id, organization_id, name, kind, settings, writes, created_at, updated_at) \
         VALUES (?, ?, 'Notes', 'notes', '{}', 'allow', 0, 0)",
    )
    .bind(blob(11))
    .bind(blob(1))
    .execute(pool)
    .await
    .unwrap();
    sqlx::query("UPDATE agents SET memory = 'type', memory_type_id = ? WHERE organization_id = ? AND id = ?")
        .bind(blob(11))
        .bind(blob(1))
        .bind(blob(9))
        .execute(pool)
        .await
        .unwrap();
    let removed = sqlx::query("DELETE FROM memory_types WHERE organization_id = ? AND id = ?")
        .bind(blob(1))
        .bind(blob(11))
        .execute(pool)
        .await;
    assert!(removed.is_err(), "an agent names the type");
    // The agent's grants and channels still go with it.
    sqlx::query("DELETE FROM agents WHERE organization_id = ? AND id = ?")
        .bind(blob(1))
        .bind(blob(8))
        .execute(pool)
        .await
        .unwrap();
    assert_eq!(
        count("SELECT count(*) FROM agent_grants").await,
        0,
        "a grant goes with its agent"
    );
    assert_eq!(count("SELECT count(*) FROM agent_channels").await, 0, "a channel too");
    assert_eq!(
        count("SELECT count(*) FROM channel_sessions").await,
        0,
        "and its sessions"
    );
    assert_eq!(
        count("SELECT count(*) FROM channel_conversations").await,
        1,
        "never the conversation"
    );
}

/// Every row of `table`, each value of `columns` quoted, in order: what a
/// rebuilt table must hold again.
async fn rows_of(pool: &sqlx::SqlitePool, table: &str, columns: &[String]) -> Vec<String> {
    let quoted = columns
        .iter()
        .map(|column| format!("quote({column})"))
        .collect::<Vec<_>>()
        .join(" || ',' || ");
    // The suite's own table and column names.
    sqlx::query_scalar(sqlx::AssertSqlSafe(format!("SELECT {quoted} FROM {table} ORDER BY id")))
        .fetch_all(pool)
        .await
        .unwrap()
}

async fn column_names(pool: &sqlx::SqlitePool, table: &str) -> Vec<String> {
    sqlx::query_scalar("SELECT name FROM pragma_table_info(?) ORDER BY cid")
        .bind(table)
        .fetch_all(pool)
        .await
        .unwrap()
}

#[tokio::test]
async fn keeps_runs_their_calls_and_attempts_through_migration_0040() {
    use std::str::FromStr;

    use serde_json::Map;
    use sqlx::sqlite::SqliteConnectOptions;
    use uuid::Uuid;
    use zupflow_core::ids::{OrganizationId, RunId, ToolCallId, WorkspaceId};
    use zupflow_core::runs::store::RunStore;
    use zupflow_core::runs::transition::SendOutcome;
    use zupflow_core::runs::{CallState, MemoryMode, state::Continuation};

    let directory = TemporaryDirectory::new();
    let earlier = directory.0.join("migrations");
    std::fs::create_dir(&earlier).unwrap();
    let source = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("migrations");
    for entry in std::fs::read_dir(&source).unwrap() {
        let path = entry.unwrap().path();
        let name = path.file_name().unwrap().to_string_lossy().into_owned();
        if name.as_str() < "0040" {
            std::fs::copy(&path, earlier.join(&name)).unwrap();
        }
    }
    let options = SqliteConnectOptions::from_str("sqlite:")
        .unwrap()
        .filename(directory.file())
        .create_if_missing(true)
        .foreign_keys(true);
    let pool = sqlx::SqlitePool::connect_with(options).await.unwrap();
    sqlx::migrate::Migrator::new(earlier.as_path())
        .await
        .unwrap()
        .run(&pool)
        .await
        .unwrap();
    let blob = |n: u8| {
        let mut id = [0u8; 16];
        id[15] = n;
        id.to_vec()
    };
    let uuid = |n: u8| Uuid::from_slice(&blob(n)).unwrap();
    let digest = |c: char| format!("sha256:{}", c.to_string().repeat(64));
    let waiting = Continuation::AwaitApproval {
        call_id: ToolCallId::from_uuid(uuid(9)),
    }
    .to_json();
    let mut result = Map::new();
    result.insert("result".to_owned(), "Found.".into());
    let sent = serde_json::to_string(&SendOutcome::Completed { result }).unwrap();
    // A run waiting for approval of its second call, its first sent and
    // answered, with the turn and the model attempt that asked for both.
    for statement in [
        "INSERT INTO organizations (id, name, slug, created_at) VALUES (?1, 'Org', 'org', 0)",
        "INSERT INTO workspaces (id, organization_id, environment, name, slug, created_at) \
         VALUES (?2, ?1, 'sandbox', 'W', 'w', 0)",
        "INSERT INTO runs (id, organization_id, workspace_id, agent_id, session_id, trigger, job_id, status, input, \
         model, instructions, input_tokens, output_tokens, tool_calls, created_at, started_at, execution_version, \
         revision, continuation, cache_read_input_tokens) \
         VALUES (?3, ?1, ?2, ?4, ?5, 'api', ?6, 'waiting_for_approval', 'Look it up.', 'gpt-5', 'Be brief.', 40, \
         7, 2, 1, 2, 1, 9, ?13, 10)",
        "INSERT INTO run_model_attempts (id, organization_id, workspace_id, run_id, turn, attempt, state, \
         request_digest, offer, input_tokens, output_tokens, created_at, updated_at) \
         VALUES (?12, ?1, ?2, ?3, 0, 1, 'answered', ?15, '[]', 40, 7, 2, 3)",
        "INSERT INTO run_turns (id, organization_id, workspace_id, run_id, turn, model_attempt, text, input_tokens, \
         output_tokens, created_at) \
         VALUES (?11, ?1, ?2, ?3, 0, 1, 'Looking.', 40, 7, 3)",
        "INSERT INTO run_tool_calls (id, organization_id, workspace_id, run_id, turn, position, model_call_id, name, \
         installation_id, installation_label, app_name, tool, arguments, state, verdict, policy, mode, rule, \
         outcome, outcome_is_error, started_at, finished_at, installation_short_id, app_key, definition_sha256, \
         call_digest) \
         VALUES (?7, ?1, ?2, ?3, 0, 0, 'm1', 'tools_abcdef_lookup', ?8, 'Main', 'Tools', 'lookup', '{\"n\":1}', \
         'completed', 'allow', 'org', 'default', 'allowed', 'Found.', 0, 3, 4, 'abcdef', 'tools', ?16, ?17)",
        "INSERT INTO run_tool_calls (id, organization_id, workspace_id, run_id, turn, position, model_call_id, name, \
         installation_id, installation_label, app_name, tool, arguments, state, verdict, policy, mode, rule, reason, \
         installation_short_id, app_key, definition_sha256, call_digest) \
         VALUES (?9, ?1, ?2, ?3, 0, 1, 'm2', 'tools_abcdef_send', ?8, 'Main', 'Tools', 'send', '{}', \
         'awaiting_approval', 'require_approval', 'org', 'default', 'organization_requires_approval', \
         'Approve it.', 'abcdef', 'tools', ?18, ?19)",
        "INSERT INTO run_call_attempts (id, organization_id, workspace_id, run_id, call_id, attempt, dispatch_epoch, \
         invocation_id, authorized_at, send_lease_until, outcome, outcome_recorded_at, late) \
         VALUES (?10, ?1, ?2, ?3, ?7, 1, 1, ?14, 3, 63, ?20, 4, 0)",
    ] {
        let mut query = sqlx::query(statement);
        for n in 1..=12 {
            query = query.bind(blob(n));
        }
        query = query.bind(waiting.as_str()).bind(blob(14)).bind(digest('a'));
        for c in ['b', 'c', 'd', 'e'] {
            query = query.bind(digest(c));
        }
        query
            .bind(sent.as_str())
            .execute(&pool)
            .await
            .unwrap_or_else(|error| panic!("{statement}: {error}"));
    }
    let tables = [
        "runs",
        "run_tool_calls",
        "run_call_attempts",
        "run_model_attempts",
        "run_turns",
    ];
    let mut before = Vec::new();
    for table in tables {
        let columns = column_names(&pool, table).await;
        let rows = rows_of(&pool, table, &columns).await;
        before.push((columns, rows));
    }
    pool.close().await;

    let database = Database::open(&directory.file()).await.unwrap();
    let pool = database.pool();
    for (table, (columns, rows)) in tables.into_iter().zip(&before) {
        assert_eq!(
            &rows_of(pool, table, columns).await,
            rows,
            "{table}: every row as it was"
        );
        let added: Vec<String> = column_names(pool, table)
            .await
            .into_iter()
            .filter(|column| !columns.contains(column))
            .collect();
        let expected: &[&str] = match table {
            // 0040's, then the limits 0044 gives a run, and what 0046
            // keeps of a run that wraps up at one.
            "runs" => &[
                "memory",
                "memory_type_id",
                "recall_digest",
                "recall",
                "max_turns",
                "max_output_tokens",
                "max_uncached_input_tokens",
                "max_cache_read_input_tokens",
                "on_limit",
                "wrap_up_turn",
            ],
            "run_tool_calls" => &["memory_type_id"],
            _ => &[],
        };
        assert_eq!(
            added, expected,
            "{table}: the columns 0040 and the migrations after it add"
        );
    }
    let memory: (String, Option<Vec<u8>>, Option<String>, Option<String>) =
        sqlx::query_as("SELECT memory, memory_type_id, recall, recall_digest FROM runs")
            .fetch_one(pool)
            .await
            .unwrap();
    assert_eq!(
        memory,
        ("agent".to_owned(), None, None, None),
        "a run under way keeps the prompt it started with, without memory"
    );
    let typed: i64 = sqlx::query_scalar("SELECT count(*) FROM run_tool_calls WHERE memory_type_id IS NOT NULL")
        .fetch_one(pool)
        .await
        .unwrap();
    assert_eq!(typed, 0, "no call targets a memory type");
    let violations: i64 = sqlx::query_scalar("SELECT count(*) FROM pragma_foreign_key_check")
        .fetch_one(pool)
        .await
        .unwrap();
    assert_eq!(violations, 0);
    let mut indexes: Vec<String> =
        sqlx::query_scalar("SELECT name FROM pragma_index_list('run_tool_calls') WHERE origin = 'c'")
            .fetch_all(pool)
            .await
            .unwrap();
    indexes.sort();
    assert_eq!(
        indexes,
        [
            "run_tool_calls_awaiting_approval",
            "run_tool_calls_awaiting_approval_in_type",
            "run_tool_calls_in_run"
        ]
    );
    // Every connection enforces foreign keys again: holding as many as the
    // pool opens reaches each.
    let mut held = Vec::new();
    for _ in 0..8 {
        let mut connection = pool.acquire().await.unwrap();
        let enabled: i64 = sqlx::query_scalar("PRAGMA foreign_keys")
            .fetch_one(&mut *connection)
            .await
            .unwrap();
        assert_eq!(enabled, 1);
        held.push(connection);
    }
    drop(held);

    // The store reads the run as it was, on the agent's memory, recalling
    // nothing.
    let (organization_id, workspace_id, run_id) = (
        OrganizationId::from_uuid(uuid(1)),
        WorkspaceId::from_uuid(uuid(2)),
        RunId::from_uuid(uuid(3)),
    );
    let snapshot = crate::SqliteRunStore::new(database.clone())
        .find_snapshot(organization_id, workspace_id, run_id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!((snapshot.memory, snapshot.frozen_memory), (MemoryMode::Agent, None));
    assert_eq!(
        snapshot.control.continuation,
        Continuation::AwaitApproval {
            call_id: ToolCallId::from_uuid(uuid(9))
        }
    );
    let states: Vec<(CallState, usize)> = snapshot
        .calls
        .iter()
        .map(|call| (call.state, call.attempts.len()))
        .collect();
    assert_eq!(states, [(CallState::Completed, 1), (CallState::AwaitingApproval, 0)]);

    // The rebuilt table still references its run, and its attempts it.
    let orphan = sqlx::query(
        "INSERT INTO run_call_attempts (id, organization_id, workspace_id, run_id, call_id, attempt, \
         dispatch_epoch, invocation_id, authorized_at, send_lease_until, late) \
         VALUES (?, ?, ?, ?, ?, 1, 1, ?, 0, 0, 0)",
    )
    .bind(blob(30))
    .bind(blob(1))
    .bind(blob(2))
    .bind(blob(3))
    .bind(blob(31))
    .bind(blob(32))
    .execute(pool)
    .await;
    assert!(
        orphan.is_err_and(|error| error.to_string().contains("FOREIGN KEY")),
        "an attempt of no call"
    );
    sqlx::query("DELETE FROM runs WHERE organization_id = ? AND id = ?")
        .bind(blob(1))
        .bind(blob(3))
        .execute(pool)
        .await
        .unwrap();
    for table in ["run_tool_calls", "run_call_attempts"] {
        let left: i64 = sqlx::query_scalar(sqlx::AssertSqlSafe(format!("SELECT count(*) FROM {table}")))
            .fetch_one(pool)
            .await
            .unwrap();
        assert_eq!(left, 0, "{table} go with their run");
    }
}

#[tokio::test]
async fn keeps_channel_sessions_through_migration_0041_without_memory() {
    use std::str::FromStr;

    use sqlx::sqlite::SqliteConnectOptions;
    use uuid::Uuid;
    use zupflow_core::ids::{OrganizationId, RunId, WorkspaceId};
    use zupflow_core::runs::state::SessionRecall;
    use zupflow_core::runs::store::RunStore;

    let directory = TemporaryDirectory::new();
    let earlier = directory.0.join("migrations");
    std::fs::create_dir(&earlier).unwrap();
    let source = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("migrations");
    for entry in std::fs::read_dir(&source).unwrap() {
        let path = entry.unwrap().path();
        let name = path.file_name().unwrap().to_string_lossy().into_owned();
        if name.as_str() < "0041" {
            std::fs::copy(&path, earlier.join(&name)).unwrap();
        }
    }
    let options = SqliteConnectOptions::from_str("sqlite:")
        .unwrap()
        .filename(directory.file())
        .create_if_missing(true)
        .foreign_keys(true);
    let pool = sqlx::SqlitePool::connect_with(options).await.unwrap();
    sqlx::migrate::Migrator::new(earlier.as_path())
        .await
        .unwrap()
        .run(&pool)
        .await
        .unwrap();
    let blob = |n: u8| {
        let mut id = [0u8; 16];
        id[15] = n;
        id.to_vec()
    };
    let uuid = |n: u8| Uuid::from_slice(&blob(n)).unwrap();
    // An agent's channel in a conversation, with a session that never ran
    // and one whose run ended, fixed with its model, tools and budget.
    for statement in [
        "INSERT INTO organizations (id, name, slug, created_at) VALUES (?1, 'Org', 'org', 0)",
        "INSERT INTO workspaces (id, organization_id, environment, name, slug, created_at) \
         VALUES (?2, ?1, 'sandbox', 'W', 'w', 0)",
        "INSERT INTO model_connections (id, organization_id, environment, kind, label, key_version, key_last4, \
         key_updated_at, status, created_at, updated_at) \
         VALUES (?3, ?1, 'sandbox', 'openai', 'O', 1, 'abcd', 0, 'active', 0, 0)",
        "INSERT INTO models (id, organization_id, environment, connection_id, provider_model_id, name, author, \
         context_window, supports_tools, status, created_at, updated_at) \
         VALUES (?4, ?1, 'sandbox', ?3, 'gpt-5', 'GPT-5', 'openai', NULL, 1, 'available', 0, 0)",
        "INSERT INTO agents (id, organization_id, workspace_id, name, description, model_id, instructions, status, \
         created_at, updated_at) \
         VALUES (?5, ?1, ?2, 'Helper', 'Helps.', ?4, 'Be brief.', 'active', 0, 0)",
        "INSERT INTO channel_apps (id, organization_id, workspace_id, manager_id, agent_id, provider, \
         external_app_id, client_id, inbound_ref, status, provision_job_id, created_at, updated_at) \
         VALUES (?6, ?1, ?2, randomblob(16), ?5, 'slack', 'A1', 'C1', 'abcdefghijklmnopqrstuvwxyz234567', \
         'installed', randomblob(16), 0, 0)",
        "INSERT INTO installation_short_ids (id, organization_id, workspace_id, short_id, created_at) \
         VALUES (?7, ?1, ?2, 'bcdefg', 0)",
        "INSERT INTO channel_connections (id, organization_id, workspace_id, provider, app_id, short_id, label, \
         handler, status, team_id, identity_external_id, handle, granted_scopes, created_at, updated_at) \
         VALUES (?8, ?1, ?2, 'slack', ?6, 'bcdefg', 'Team', 'mention', 'connected', 'T1', 'U1', 'helper', '[]', \
         0, 0)",
        "INSERT INTO agent_channels (id, organization_id, workspace_id, agent_id, connection_id, tools, \
         approval_required, audience, audience_conversations, answers_dms, answers_mentions, thread_follow_up, \
         agent_messages, max_agent_hops, mid_run, senders, sender_list, allow_automated, allow_external, \
         reply_with_output, created_at, updated_at) \
         VALUES (?9, ?1, ?2, ?5, ?8, '[]', '[]', 'origin', '[]', 1, 1, 'off', 'ignore', 1, 'steer', 'anyone', \
         '[]', 0, 0, 0, 0, 0)",
        "INSERT INTO channel_conversations (id, organization_id, workspace_id, connection_id, external_id, kind, \
         is_external, identity_is_member, created_at, updated_at) \
         VALUES (?10, ?1, ?2, ?8, 'C1', 'channel', 0, 1, 0, 0)",
        "INSERT INTO runs (id, organization_id, workspace_id, agent_id, session_id, trigger, job_id, status, input, \
         output, model, instructions, input_tokens, output_tokens, tool_calls, created_at, started_at, \
         finished_at, execution_version, revision, continuation, model_id, model_connection_id, \
         channel_session_id, channel_connection_id, channel_conversation_id, channel_thread_key, channel_reason, \
         origin_message_id, session_sequence, history_start_run_id, offer, transcript, transcript_weight) \
         VALUES (?11, ?1, ?2, ?5, ?12, 'channel', ?13, 'completed', '[U1] hi', 'Hello.', 'gpt-5', 'Be brief.', \
         40, 7, 0, 1, 2, 3, 1, 4, '{\"v\":1,\"step\":\"done\"}', ?4, ?3, ?14, ?8, ?10, '1.0', 'mentioned', ?15, \
         1, ?11, '[]', '[]', 0)",
        "INSERT INTO channel_sessions (id, organization_id, workspace_id, agent_channel_id, conversation_id, \
         thread_key, session_id, created_at, updated_at) \
         VALUES (?16, ?1, ?2, ?9, ?10, '', ?17, 0, 0)",
        "INSERT INTO channel_sessions (id, organization_id, workspace_id, agent_channel_id, conversation_id, \
         thread_key, session_id, last_run_id, created_at, updated_at, model, model_id, model_connection_id, \
         instructions, offer, history_budget, seen_message_id, seen_at, run_count) \
         VALUES (?14, ?1, ?2, ?9, ?10, '1.0', ?12, ?11, 0, 3, 'gpt-5', ?4, ?3, 'Be brief.', '[]', 1000, ?15, 1, 1)",
    ] {
        let mut query = sqlx::query(statement);
        for n in 1..=17 {
            query = query.bind(blob(n));
        }
        query
            .execute(&pool)
            .await
            .unwrap_or_else(|error| panic!("{statement}: {error}"));
    }
    let columns = column_names(&pool, "channel_sessions").await;
    let before = rows_of(&pool, "channel_sessions", &columns).await;
    pool.close().await;

    let database = Database::open(&directory.file()).await.unwrap();
    let pool = database.pool();
    assert_eq!(
        rows_of(pool, "channel_sessions", &columns).await,
        before,
        "every session as it was"
    );
    let added: Vec<String> = column_names(pool, "channel_sessions")
        .await
        .into_iter()
        .filter(|column| !columns.contains(column))
        .collect();
    assert_eq!(
        added,
        [
            "memory_type_id",
            "memory_audience",
            "recall_start_run_id",
            "recall",
            "recall_weight",
            "refresh_recall",
            "app_content_read"
        ],
        "the columns 0041 adds"
    );
    type Memory = (
        Option<Vec<u8>>,
        Option<String>,
        Option<Vec<u8>>,
        Option<String>,
        i64,
        i64,
        i64,
    );
    let memory: Vec<Memory> = sqlx::query_as(
        "SELECT memory_type_id, memory_audience, recall_start_run_id, recall, recall_weight, refresh_recall, \
         app_content_read FROM channel_sessions ORDER BY id",
    )
    .fetch_all(pool)
    .await
    .unwrap();
    assert_eq!(
        memory,
        [(None, None, None, None, 0, 0, 0), (None, None, None, None, 0, 0, 0)],
        "without memory, a recall or a mark"
    );
    let violations: i64 = sqlx::query_scalar("SELECT count(*) FROM pragma_foreign_key_check")
        .fetch_one(pool)
        .await
        .unwrap();
    assert_eq!(violations, 0);

    // The run that ended reads its session as one without memory.
    let snapshot = crate::SqliteRunStore::new(database.clone())
        .find_snapshot(
            OrganizationId::from_uuid(uuid(1)),
            WorkspaceId::from_uuid(uuid(2)),
            RunId::from_uuid(uuid(11)),
        )
        .await
        .unwrap()
        .unwrap();
    let session = snapshot.session.expect("a channel run's session");
    assert_eq!(
        (
            session.memory,
            session.recall,
            session.app_content_read,
            session.history_budget
        ),
        (None, SessionRecall::Read(None), false, 1000)
    );

    // What the header says holds: a session's memory needs its model and
    // its audience, a recall its start and the session's memory, a recall
    // its weight, and a weight or a mark the memory.
    let change = |statement: &'static str, session: u8| async move {
        sqlx::query(statement)
            .bind(blob(18))
            .bind(blob(11))
            .bind(blob(session))
            .execute(pool)
            .await
    };
    for (refused, session) in [
        (
            "UPDATE channel_sessions SET memory_type_id = ?1, memory_audience = 'workspace' WHERE id = ?3",
            16,
        ),
        ("UPDATE channel_sessions SET memory_type_id = ?1 WHERE id = ?3", 14),
        ("UPDATE channel_sessions SET recall_start_run_id = ?2 WHERE id = ?3", 14),
        ("UPDATE channel_sessions SET recall_weight = 1 WHERE id = ?3", 14),
        ("UPDATE channel_sessions SET refresh_recall = 1 WHERE id = ?3", 14),
        (
            "UPDATE channel_sessions SET memory_type_id = ?1, memory_audience = 'workspace', \
             recall = '<memory>\n[k7m2qd] Ships on Fridays.\n</memory>', recall_weight = 11 WHERE id = ?3",
            14,
        ),
        (
            "UPDATE channel_sessions SET memory_type_id = ?1, memory_audience = 'workspace', recall_start_run_id = ?2, \
             recall = '<memory>\n[k7m2qd] Ships on Fridays.\n</memory>' WHERE id = ?3",
            14,
        ),
        (
            "UPDATE channel_sessions SET memory_type_id = ?1, memory_audience = 'workspace', recall_start_run_id = ?2, \
             recall = '', recall_weight = 1 WHERE id = ?3",
            14,
        ),
    ] {
        assert!(change(refused, session).await.is_err(), "{refused}");
    }
    change(
        "UPDATE channel_sessions SET memory_type_id = ?1, memory_audience = 'workspace', recall_start_run_id = ?2, \
         recall = '<memory>\n[k7m2qd] Ships on Fridays.\n</memory>', recall_weight = 11, refresh_recall = 1, \
         app_content_read = 1 WHERE id = ?3",
        14,
    )
    .await
    .unwrap();
}

/// Every column a session held before 0035, in order.
const SESSIONS: &str = "SELECT id, organization_id, workspace_id, environment, catalog_app_id, workspace_app_id, \
     configuration_version, intent, installation_id, label, status, return_url, requested_scopes, reference_hash, \
     created_at, expires_at, completed_at, failure_code, authorization_attempt FROM connect_sessions ORDER BY id";

#[derive(Debug, PartialEq, sqlx::FromRow)]
struct SessionRow {
    id: Vec<u8>,
    organization_id: Vec<u8>,
    workspace_id: Vec<u8>,
    environment: String,
    catalog_app_id: Option<Vec<u8>>,
    workspace_app_id: Option<Vec<u8>>,
    configuration_version: i64,
    intent: String,
    installation_id: Option<Vec<u8>>,
    label: String,
    status: String,
    return_url: Option<String>,
    requested_scopes: String,
    reference_hash: Vec<u8>,
    created_at: i64,
    expires_at: i64,
    completed_at: Option<i64>,
    failure_code: Option<String>,
    authorization_attempt: i64,
}

/// Migration 0042 rebuilds `channel_connections` and `channel_tool_levels`
/// with foreign keys off: every connection keeps what it held, with no agent
/// or delivery URL of its own; what hangs from it (its credential,
/// conversations, messages and agent channel) stays and still goes with it;
/// the levels stay; the indexes are back; and the new checks hold.
#[tokio::test]
async fn keeps_channel_connections_and_levels_through_migration_0042() {
    use std::str::FromStr;

    use sqlx::sqlite::SqliteConnectOptions;

    let directory = TemporaryDirectory::new();
    let earlier = directory.0.join("migrations");
    std::fs::create_dir(&earlier).unwrap();
    let source = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("migrations");
    for entry in std::fs::read_dir(&source).unwrap() {
        let path = entry.unwrap().path();
        let name = path.file_name().unwrap().to_string_lossy().into_owned();
        if name.as_str() < "0042" {
            std::fs::copy(&path, earlier.join(&name)).unwrap();
        }
    }
    let options = SqliteConnectOptions::from_str("sqlite:")
        .unwrap()
        .filename(directory.file())
        .create_if_missing(true)
        .foreign_keys(true);
    let pool = sqlx::SqlitePool::connect_with(options).await.unwrap();
    sqlx::migrate::Migrator::new(earlier.as_path())
        .await
        .unwrap()
        .run(&pool)
        .await
        .unwrap();
    let blob = |n: u8| {
        let mut id = [0u8; 16];
        id[15] = n;
        id.to_vec()
    };
    for statement in [
        "INSERT INTO organizations (id, name, slug, created_at) VALUES (?1, 'Org', 'org', 0)",
        "INSERT INTO workspaces (id, organization_id, environment, name, slug, created_at) \
         VALUES (?2, ?1, 'sandbox', 'W', 'w', 0)",
        "INSERT INTO agents (id, organization_id, workspace_id, name, description, instructions, status, created_at, \
         updated_at) VALUES (?3, ?1, ?2, 'Helper', '', '', 'active', 0, 0)",
        "INSERT INTO channel_app_managers (id, organization_id, workspace_id, provider, method, team_id, status, \
         token_last4, token_updated_at, credential_version, created_at, updated_at) \
         VALUES (?4, ?1, ?2, 'slack', 'configuration_token', 'T1', 'active', 'abcd', 0, 1, 0, 0)",
        "INSERT INTO channel_apps (id, organization_id, workspace_id, manager_id, agent_id, provider, external_app_id, \
         client_id, inbound_ref, status, provision_job_id, created_at, updated_at) \
         VALUES (?5, ?1, ?2, ?4, ?3, 'slack', 'A1', 'C1', 'abcdefghijklmnopqrstuvwxyz234567', 'installed', ?6, 0, 0)",
        "INSERT INTO installation_short_ids (id, organization_id, workspace_id, short_id, created_at) \
         VALUES (?7, ?1, ?2, 'abcdef', 0)",
        "INSERT INTO channel_connections (id, organization_id, workspace_id, provider, app_id, short_id, label, \
         handler, status, team_id, team_name, identity_external_id, handle, granted_scopes, credential_version, \
         connected_at, last_event_at, created_at, updated_at, identity_bot_id) \
         VALUES (?8, ?1, ?2, 'slack', ?5, 'abcdef', 'Support', 'mention', 'connected', 'T1', 'Team', 'U1', 'helper', \
         '[\"chat:write\"]', 1, 10, 20, 5, 6, 'B1')",
        "INSERT INTO channel_connection_credentials (id, organization_id, workspace_id, connection_id, version, \
         key_id, wrapped_key, nonce, ciphertext, created_at) \
         VALUES (?9, ?1, ?2, ?8, 1, 'k', x'00', x'000000000000000000000000', x'00', 0)",
        "INSERT INTO channel_conversations (id, organization_id, workspace_id, connection_id, external_id, kind, name, \
         is_external, identity_is_member, created_at, updated_at) \
         VALUES (?10, ?1, ?2, ?8, 'C9', 'channel', 'general', 0, 1, 0, 0)",
        "INSERT INTO channel_messages (id, organization_id, workspace_id, connection_id, conversation_id, external_id, \
         thread_key, direction, text, mentions, sent_at, created_at, expires_at) \
         VALUES (?11, ?1, ?2, ?8, ?10, '1.0', '1.0', 'outbound', 'hi', '[]', 0, 0, 99)",
        "INSERT INTO agent_channels (id, organization_id, workspace_id, agent_id, connection_id, tools, \
         approval_required, audience, audience_conversations, answers_dms, answers_mentions, thread_follow_up, \
         agent_messages, max_agent_hops, mid_run, senders, sender_list, allow_automated, allow_external, \
         reply_with_output, created_at, updated_at) \
         VALUES (?12, ?1, ?2, ?3, ?8, '[]', '[]', 'origin', '[]', 1, 1, 'off', 'ignore', 3, 'steer', 'anyone', '[]', \
         0, 0, 1, 0, 0)",
        "INSERT INTO channel_tool_levels (id, organization_id, provider, tool, level, updated_at) \
         VALUES (?13, ?1, 'slack', 'react', 'deny', 7)",
    ] {
        sqlx::query(statement)
            .bind(blob(1))
            .bind(blob(2))
            .bind(blob(3))
            .bind(blob(4))
            .bind(blob(5))
            .bind(blob(6))
            .bind(blob(7))
            .bind(blob(8))
            .bind(blob(9))
            .bind(blob(10))
            .bind(blob(11))
            .bind(blob(12))
            .bind(blob(13))
            .execute(&pool)
            .await
            .unwrap_or_else(|error| panic!("{statement}: {error}"));
    }
    let before: Vec<ConnectionRow> = sqlx::query_as(CONNECTIONS).fetch_all(&pool).await.unwrap();
    assert_eq!(before.len(), 1);
    let levels_before: Vec<(Vec<u8>, String, String, String, i64)> =
        sqlx::query_as("SELECT id, provider, tool, level, updated_at FROM channel_tool_levels")
            .fetch_all(&pool)
            .await
            .unwrap();
    pool.close().await;

    let database = Database::open(&directory.file()).await.unwrap();
    let pool = database.pool();
    let after: Vec<ConnectionRow> = sqlx::query_as(CONNECTIONS).fetch_all(pool).await.unwrap();
    assert_eq!(after, before, "every connection kept as it was");
    let added: (Option<Vec<u8>>, Option<String>) =
        sqlx::query_as("SELECT agent_id, delivery_url FROM channel_connections")
            .fetch_one(pool)
            .await
            .unwrap();
    assert_eq!(added, (None, None), "a Slack connection's agent is its app's");
    let levels_after: Vec<(Vec<u8>, String, String, String, i64)> =
        sqlx::query_as("SELECT id, provider, tool, level, updated_at FROM channel_tool_levels")
            .fetch_all(pool)
            .await
            .unwrap();
    assert_eq!(levels_after, levels_before);
    let violations: i64 = sqlx::query_scalar("SELECT count(*) FROM pragma_foreign_key_check")
        .fetch_one(pool)
        .await
        .unwrap();
    assert_eq!(violations, 0);
    let mut indexes: Vec<String> =
        sqlx::query_scalar("SELECT name FROM pragma_index_list('channel_connections') WHERE origin = 'c'")
            .fetch_all(pool)
            .await
            .unwrap();
    indexes.sort();
    assert_eq!(
        indexes,
        [
            "channel_connections_by_workspace",
            "channel_connections_one_live_custom",
            "channel_connections_one_live_per_app",
        ]
    );
    let mut held = Vec::new();
    for _ in 0..8 {
        let mut connection = pool.acquire().await.unwrap();
        let enabled: i64 = sqlx::query_scalar("PRAGMA foreign_keys")
            .fetch_one(&mut *connection)
            .await
            .unwrap();
        assert_eq!(enabled, 1);
        held.push(connection);
    }
    drop(held);

    // A custom connection names its agent and delivery URL and has no app; a
    // Slack one has an app and neither. One live custom connection per agent
    // and team.
    sqlx::query(
        "INSERT INTO installation_short_ids (id, organization_id, workspace_id, short_id, created_at) \
         VALUES (?, ?, ?, 'ghijkl', 0), (?, ?, ?, 'mnopqr', 0)",
    )
    .bind(blob(20))
    .bind(blob(1))
    .bind(blob(2))
    .bind(blob(21))
    .bind(blob(1))
    .bind(blob(2))
    .execute(pool)
    .await
    .unwrap();
    let custom = |id: u8, short_id: &'static str, agent: Option<Vec<u8>>, url: Option<&'static str>| {
        sqlx::query(
            "INSERT INTO channel_connections (id, organization_id, workspace_id, provider, agent_id, short_id, label, \
             handler, status, team_id, identity_external_id, handle, granted_scopes, delivery_url, created_at, \
             updated_at) VALUES (?, ?, ?, 'custom', ?, ?, 'Chat', 'mention', 'connected', 'nw-chat', 'u-helper', \
             'helper', '[]', ?, 0, 0)",
        )
        .bind(blob(id))
        .bind(blob(1))
        .bind(blob(2))
        .bind(agent)
        .bind(short_id)
        .bind(url)
        .execute(pool)
    };
    assert!(
        custom(22, "ghijkl", None, Some("https://chat.example/in"))
            .await
            .is_err()
    );
    assert!(custom(22, "ghijkl", Some(blob(3)), None).await.is_err());
    custom(22, "ghijkl", Some(blob(3)), Some("https://chat.example/in"))
        .await
        .unwrap();
    assert!(
        custom(23, "mnopqr", Some(blob(3)), Some("https://chat.example/in"))
            .await
            .is_err(),
        "one live custom connection per agent and team"
    );
    assert!(
        sqlx::query("UPDATE channel_connections SET agent_id = ? WHERE id = ?")
            .bind(blob(3))
            .bind(blob(8))
            .execute(pool)
            .await
            .is_err(),
        "a Slack connection's agent is its app's"
    );
    assert!(
        sqlx::query("UPDATE channel_tool_levels SET provider = 'custom' WHERE id = ?")
            .bind(blob(13))
            .execute(pool)
            .await
            .is_ok(),
        "levels take custom"
    );

    // The rebuilt table is still its children's parent: they go with it.
    sqlx::query("DELETE FROM channel_connections WHERE organization_id = ? AND workspace_id = ? AND id = ?")
        .bind(blob(1))
        .bind(blob(2))
        .bind(blob(8))
        .execute(pool)
        .await
        .unwrap();
    for count in [
        "SELECT count(*) FROM channel_connection_credentials",
        "SELECT count(*) FROM channel_conversations",
        "SELECT count(*) FROM channel_messages",
        "SELECT count(*) FROM agent_channels",
    ] {
        let left: i64 = sqlx::query_scalar(count).fetch_one(pool).await.unwrap();
        assert_eq!(left, 0, "{count}: it goes with its connection");
    }
}

/// Every column a connection held before 0042, in order.
const CONNECTIONS: &str = "SELECT id, organization_id, workspace_id, provider, app_id, short_id, label, handler, \
     status, team_id, team_name, enterprise_id, identity_external_id, handle, granted_scopes, credential_version, \
     connected_at, last_event_at, created_at, updated_at, identity_bot_id FROM channel_connections ORDER BY id";

#[derive(Debug, PartialEq, sqlx::FromRow)]
struct ConnectionRow {
    id: Vec<u8>,
    organization_id: Vec<u8>,
    workspace_id: Vec<u8>,
    provider: String,
    app_id: Option<Vec<u8>>,
    short_id: String,
    label: String,
    handler: String,
    status: String,
    team_id: String,
    team_name: Option<String>,
    enterprise_id: Option<String>,
    identity_external_id: String,
    handle: String,
    granted_scopes: String,
    credential_version: Option<i64>,
    connected_at: Option<i64>,
    last_event_at: Option<i64>,
    created_at: i64,
    updated_at: i64,
    identity_bot_id: Option<String>,
}
