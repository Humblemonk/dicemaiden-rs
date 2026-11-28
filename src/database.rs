//! SQLite persistence layer for bot statistics.
//!
//! All database access goes through the [`Database`] struct, which wraps a
//! `sqlx::SqlitePool`.  Only prepared statements are used — never string
//! concatenation.
//!
//! # Schema
//!
//! ## `shard_stats` — single-process deployments
//!
//! | Column         | Type      | Description                                        |
//! |----------------|-----------|----------------------------------------------------|
//! | `shard_id`     | INT PK    | Discord shard ID (0-indexed)                       |
//! | `server_count` | INT       | Process guilds split evenly; shard 0 gets the rest |
//! | `mem`          | REAL      | Process memory in MB (shard 0 only)                |
//! | `timestamp`    | DATETIME  | Last update time                                   |
//!
//! ## `process_stats` — multi-process deployments
//!
//! | Column         | Type      | Description                                       |
//! |----------------|-----------|---------------------------------------------------|
//! | `process_id`   | TEXT PK   | `process_<shard_start>`                           |
//! | `shard_start`  | INT       | First shard owned by this process                 |
//! | `shard_count`  | INT       | `SHARD_COUNT`: one less than the shards it runs   |
//! | `total_shards` | INT       | Total shards across all processes                 |
//! | `server_count` | INT       | Guilds visible to this process                    |
//! | `memory_mb`    | REAL      | RSS memory for this process, in MB                |
//! | `timestamp`    | DATETIME  | Last update time                                  |
//!
//! Stats are written every 15 minutes by `main::collect_shard_stats_with_shutdown`.
//! Old `process_stats` rows (45 minutes unwritten) are pruned by
//! [`Database::cleanup_old_process_stats`].
//! The database file location is controlled by the `DATABASE_URL` environment
//! variable. Without it the file is `main.db` in the nearest directory, from the
//! working directory up, that holds a `Cargo.toml` (the checkout root under
//! `cargo run`), or in the working directory itself (`/app` in the container).

use anyhow::Result;
use sqlx::{Row, sqlite::SqliteConnectOptions, sqlite::SqlitePool};
use std::str::FromStr;
use tracing::info;

/// Walk up the directory tree from the current working directory until a
/// directory containing `Cargo.toml` is found. Falls back to `current_dir()`
/// when no `Cargo.toml` ancestor exists.
fn find_project_root() -> std::path::PathBuf {
    let cwd = std::env::current_dir().unwrap_or_else(|_| std::path::PathBuf::from("."));
    let mut dir = cwd.as_path();
    loop {
        if dir.join("Cargo.toml").exists() {
            return dir.to_path_buf();
        }
        match dir.parent() {
            Some(parent) => dir = parent,
            None => return cwd,
        }
    }
}

pub struct Database {
    pool: SqlitePool,
}

impl Database {
    pub async fn new() -> Result<Self> {
        let database_url = match std::env::var("DATABASE_URL") {
            Ok(url) => url,
            Err(_) => {
                let db_path = find_project_root().join("main.db");
                format!("sqlite:{}", db_path.display())
            }
        };

        info!("Using database at: {}", database_url);
        Self::connect(&database_url).await
    }

    /// Open (creating if missing) the database at `database_url`.
    pub async fn connect(database_url: &str) -> Result<Self> {
        let pool = SqlitePool::connect_with(
            SqliteConnectOptions::from_str(database_url)?.create_if_missing(true),
        )
        .await?;

        Ok(Database { pool })
    }

    pub async fn init(&self) -> Result<()> {
        // Create the shard_stats table if it doesn't exist
        sqlx::query(
            r#"
            CREATE TABLE IF NOT EXISTS shard_stats (
                shard_id INT PRIMARY KEY,
                server_count INT,
                timestamp DATETIME DEFAULT CURRENT_TIMESTAMP,
                mem REAL
            )
            "#,
        )
        .execute(&self.pool)
        .await?;

        // Create the process_stats table for multi-process tracking
        sqlx::query(
            r#"
            CREATE TABLE IF NOT EXISTS process_stats (
                process_id TEXT PRIMARY KEY,
                shard_start INT,
                shard_count INT,
                total_shards INT,
                server_count INT,
                memory_mb REAL,
                timestamp DATETIME DEFAULT CURRENT_TIMESTAMP
            )
            "#,
        )
        .execute(&self.pool)
        .await?;

        info!("Database initialized successfully");
        Ok(())
    }

    pub async fn update_shard_stats(
        &self,
        shard_id: i32,
        server_count: i32,
        memory_mb: f64,
    ) -> Result<()> {
        // Insert or replace the shard stats
        sqlx::query(
            r#"
            INSERT OR REPLACE INTO shard_stats (shard_id, server_count, timestamp, mem)
            VALUES (?, ?, CURRENT_TIMESTAMP, ?)
            "#,
        )
        .bind(shard_id)
        .bind(server_count)
        .bind(memory_mb)
        .execute(&self.pool)
        .await?;

        Ok(())
    }

    /// Insert or replace this process's `process_stats` row (multi-process mode).
    pub async fn update_process_stats(
        &self,
        process_id: &str,
        shard_start: i32,
        shard_count: i32,
        total_shards: i32,
        server_count: i32,
        memory_mb: f64,
    ) -> Result<()> {
        sqlx::query(
            r#"
            INSERT OR REPLACE INTO process_stats 
            (process_id, shard_start, shard_count, total_shards, server_count, memory_mb, timestamp)
            VALUES (?, ?, ?, ?, ?, ?, CURRENT_TIMESTAMP)
            "#,
        )
        .bind(process_id)
        .bind(shard_start)
        .bind(shard_count)
        .bind(total_shards)
        .bind(server_count)
        .bind(memory_mb)
        .execute(&self.pool)
        .await?;

        Ok(())
    }

    pub async fn get_shard_stats(&self, shard_id: i32) -> Result<Option<ShardStats>> {
        let row = sqlx::query(
            "SELECT shard_id, server_count, timestamp, mem FROM shard_stats WHERE shard_id = ?",
        )
        .bind(shard_id)
        .fetch_optional(&self.pool)
        .await?;

        if let Some(row) = row {
            Ok(Some(ShardStats {
                shard_id: row.try_get("shard_id")?,
                server_count: row.try_get("server_count")?,
                timestamp: row.try_get("timestamp")?,
                memory_mb: row.try_get("mem")?,
            }))
        } else {
            Ok(None)
        }
    }

    pub async fn get_all_shard_stats(&self) -> Result<Vec<ShardStats>> {
        let rows = sqlx::query(
            "SELECT shard_id, server_count, timestamp, mem FROM shard_stats ORDER BY timestamp DESC",
        )
        .fetch_all(&self.pool)
        .await?;

        let mut stats = Vec::new();
        for row in rows {
            stats.push(ShardStats {
                shard_id: row.try_get("shard_id")?,
                server_count: row.try_get("server_count")?,
                timestamp: row.try_get("timestamp")?,
                memory_mb: row.try_get("mem")?,
            });
        }

        Ok(stats)
    }

    /// Every `process_stats` row, most recently written first.
    pub async fn get_all_process_stats(&self) -> Result<Vec<ProcessStats>> {
        let rows = sqlx::query(
            r#"
            SELECT process_id, shard_start, shard_count, total_shards, server_count, memory_mb, timestamp 
            FROM process_stats 
            ORDER BY timestamp DESC
            "#,
        )
        .fetch_all(&self.pool)
        .await?;

        let mut stats = Vec::new();
        for row in rows {
            stats.push(ProcessStats {
                process_id: row.try_get("process_id")?,
                shard_start: row.try_get("shard_start")?,
                shard_count: row.try_get("shard_count")?,
                total_shards: row.try_get("total_shards")?,
                server_count: row.try_get("server_count")?,
                memory_mb: row.try_get("memory_mb")?,
                timestamp: row.try_get("timestamp")?,
            });
        }

        Ok(stats)
    }

    /// Delete rows for `shard_start` written under any other process ID: the
    /// PID-keyed rows from before process IDs were stable across restarts.
    pub async fn remove_stale_process_rows(
        &self,
        process_id: &str,
        shard_start: i32,
    ) -> Result<()> {
        sqlx::query("DELETE FROM process_stats WHERE shard_start = ? AND process_id != ?")
            .bind(shard_start)
            .bind(process_id)
            .execute(&self.pool)
            .await?;

        Ok(())
    }

    /// Delete `shard_stats` rows for shards outside `0..shard_end`: shards a
    /// single-process deployment ran before its shard count went down. They
    /// are never written again, and bot-info summed their last counts forever.
    pub async fn remove_shard_stats_outside(&self, shard_end: i32) -> Result<()> {
        sqlx::query("DELETE FROM shard_stats WHERE shard_id < 0 OR shard_id >= ?")
            .bind(shard_end)
            .execute(&self.pool)
            .await?;

        Ok(())
    }

    /// Remove rows not written for 45 minutes: three missed 15-minute writes.
    /// A restarted process skips its first tick, so its row can be up to 30
    /// minutes old plus downtime before it writes again; at 30 minutes another
    /// process's cleanup could delete it first.
    pub async fn cleanup_old_process_stats(&self) -> Result<()> {
        sqlx::query("DELETE FROM process_stats WHERE timestamp < datetime('now', '-45 minutes')")
            .execute(&self.pool)
            .await?;

        Ok(())
    }
}

#[derive(Debug, Clone)]
pub struct ShardStats {
    pub shard_id: i32,
    pub server_count: i32,
    pub timestamp: String,
    pub memory_mb: f64,
}

#[derive(Debug, Clone)]
pub struct ProcessStats {
    pub process_id: String,
    pub shard_start: i32,
    pub shard_count: i32,
    pub total_shards: i32,
    pub server_count: i32,
    pub memory_mb: f64,
    pub timestamp: String,
}
