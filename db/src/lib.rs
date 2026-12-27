use color_eyre::Result;
use jiff::Timestamp;
use serde::{Deserialize, Serialize};
use sqlx::postgres::PgPoolOptions;

pub mod agentic_threads;
pub mod cooking;
pub mod discord_threads;
pub mod linear_threads;
pub mod models;
pub mod tool_suggestions;
pub mod twitch_chatters;
pub mod users;

pub use sqlx;
pub use sqlx::PgPool;
use uuid::Uuid;

#[tracing::instrument(err)]
pub async fn setup_db_pool() -> Result<PgPool> {
    const MIGRATION_LOCK_ID: i64 = 0xDB_DB_DB_DB_DB_DB_DB;

    let database_url = std::env::var("DATABASE_URL").expect("DATABASE_URL must be set");
    let pool = PgPoolOptions::new()
        .max_connections(5)
        .connect(&database_url)
        .await?;

    sqlx::query!("SELECT pg_advisory_lock($1)", MIGRATION_LOCK_ID)
        .execute(&pool)
        .await?;

    sqlx::migrate!().run(&pool).await?;

    let unlock_result = sqlx::query!("SELECT pg_advisory_unlock($1)", MIGRATION_LOCK_ID)
        .fetch_one(&pool)
        .await?
        .pg_advisory_unlock;

    match unlock_result {
        Some(b) => {
            if b {
                tracing::info!("Migration lock unlocked");
            } else {
                tracing::info!("Failed to unlock migration lock");
            }
        }
        None => panic!("Failed to unlock migration lock"),
    }

    Ok(pool)
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DiscordChannel {
    pub discord_channel_id: Uuid,
    pub channel_name: Option<String>,
    pub channel_topic: Option<String>,
    pub channel_id: String,
    pub purpose: String,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,
}

#[cfg(test)]
mod migration_parity {
    use std::{path::PathBuf, process::Command};

    /// The migration files this app vendors from cja. They must stay
    /// byte-identical to cja's copies: the `_sqlx_migrations` table records
    /// their checksums, and an edited copy breaks boot with `VersionMismatch`
    /// (or, worse, applies different DDL than cja's code expects).
    const VENDORED_FROM_CJA: &[&str] = &[
        "20261107120000_AddJobsLockPairCheck.sql",
        "20261107120001_ValidateJobsLockPairCheck.sql",
        "20261110120000_AddCronPauses.up.sql",
        "20261110120000_AddCronPauses.down.sql",
    ];

    fn cja_migrations_dir() -> PathBuf {
        let workspace_root = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .expect("the db crate lives inside the workspace root")
            .to_path_buf();

        let cargo = std::env::var("CARGO").unwrap_or_else(|_| "cargo".to_string());
        let output = Command::new(cargo)
            .current_dir(&workspace_root)
            .args(["metadata", "--locked", "--format-version", "1"])
            .output()
            .expect("cargo metadata should run");
        assert!(
            output.status.success(),
            "cargo metadata failed: {}",
            String::from_utf8_lossy(&output.stderr)
        );

        let metadata: serde_json::Value =
            serde_json::from_slice(&output.stdout).expect("valid cargo metadata JSON");
        let manifest_path = metadata["packages"]
            .as_array()
            .expect("packages array")
            .iter()
            .find(|p| p["name"] == "cja")
            .expect("cja is in this workspace's dependency graph")["manifest_path"]
            .as_str()
            .expect("cja manifest_path is a string");

        // The crate's own migrations dir is the source of truth (embedded via
        // sqlx::migrate!); the repo-root migrations/ is a best-effort copy.
        PathBuf::from(manifest_path)
            .parent()
            .expect("cja manifest has a parent dir")
            .join("migrations")
    }

    #[test]
    fn vendored_cja_migrations_match_cja_bytes() {
        let cja_dir = cja_migrations_dir();

        // Guard against a vacuous pass: a mis-resolved path would yield an
        // empty comparison set. The dir must exist and hold all four files.
        assert!(
            cja_dir.is_dir(),
            "cja migrations dir not found at {}",
            cja_dir.display()
        );
        for name in VENDORED_FROM_CJA {
            assert!(
                cja_dir.join(name).is_file(),
                "{name} is missing from {}",
                cja_dir.display()
            );
        }

        for name in VENDORED_FROM_CJA {
            let ours = std::fs::read(format!("migrations/{name}"))
                .unwrap_or_else(|e| panic!("db copy of {name} should exist: {e}"));
            let theirs = std::fs::read(cja_dir.join(name))
                .unwrap_or_else(|e| panic!("cja copy of {name} should exist: {e}"));
            assert_eq!(
                ours, theirs,
                "{name} differs from cja's copy — copy files from cja \
                 unmodified; never edit a copy (sqlx checksums are recorded \
                 in `_sqlx_migrations`)"
            );
        }
    }
}
