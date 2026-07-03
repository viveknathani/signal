mod migrations;

use crate::types::ConnectivitySample;
use crate::types::ThroughputSample;
use migrations::MIGRATIONS;
use rusqlite::params;
use rusqlite::Connection;
use rusqlite::OptionalExtension;
use std::fmt;
use std::fs;
use std::path::PathBuf;
use std::time::SystemTime;
use std::time::UNIX_EPOCH;
use tauri::AppHandle;

const DB_FILENAME: &str = "signal.db";
const SAMPLE_KIND_THROUGHPUT: &str = "throughput";
const SAMPLE_KIND_CONNECTIVITY: &str = "connectivity";

#[derive(Clone)]
pub struct Store {
    db_path: PathBuf,
}

impl Store {
    pub fn new(_app_handle: &AppHandle) -> StorageResult<Self> {
        let project_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .ok_or_else(|| {
                StorageError::ProjectDir("failed to resolve project directory".to_string())
            })?
            .to_path_buf();

        Ok(Self {
            db_path: project_dir.join(DB_FILENAME),
        })
    }

    pub fn initialize(&self) -> StorageResult<()> {
        if let Some(parent_dir) = self.db_path.parent() {
            fs::create_dir_all(parent_dir)?;
        }

        let mut connection = self.open()?;
        self.ensure_migrations_table(&connection)?;
        self.run_migrations(&mut connection)?;
        Ok(())
    }

    pub fn load_selected_interface(&self) -> StorageResult<Option<String>> {
        let connection = self.open()?;
        let selected_interface = connection
            .query_row(
                "SELECT selected_interface_id FROM signal_state WHERE singleton_key = 1",
                [],
                |row| row.get::<_, Option<String>>(0),
            )
            .optional()?
            .flatten();

        Ok(selected_interface)
    }

    pub fn save_selected_interface(&self, interface_id: Option<&str>) -> StorageResult<()> {
        let connection = self.open()?;
        connection.execute(
            r#"
                INSERT INTO signal_state (singleton_key, selected_interface_id)
                VALUES (1, ?1)
                ON CONFLICT(singleton_key)
                DO UPDATE SET selected_interface_id = excluded.selected_interface_id
            "#,
            params![interface_id],
        )?;
        Ok(())
    }

    pub fn insert_throughput_sample(&self, sample: &ThroughputSample) -> StorageResult<()> {
        self.insert_sample(
            SAMPLE_KIND_THROUGHPUT,
            Some(sample.interface_id.as_str()),
            sample.timestamp_ms,
            sample,
        )
    }

    pub fn insert_connectivity_sample(
        &self,
        interface_id: Option<&str>,
        sample: &ConnectivitySample,
    ) -> StorageResult<()> {
        self.insert_sample(
            SAMPLE_KIND_CONNECTIVITY,
            interface_id,
            sample.timestamp_ms,
            sample,
        )
    }

    pub fn load_recent_throughput_samples(
        &self,
        interface_id: Option<&str>,
        limit: usize,
    ) -> StorageResult<Vec<ThroughputSample>> {
        self.load_samples(SAMPLE_KIND_THROUGHPUT, interface_id, limit)
    }

    pub fn load_recent_connectivity_samples(
        &self,
        interface_id: Option<&str>,
        limit: usize,
    ) -> StorageResult<Vec<ConnectivitySample>> {
        self.load_samples(SAMPLE_KIND_CONNECTIVITY, interface_id, limit)
    }

    fn open(&self) -> StorageResult<Connection> {
        Ok(Connection::open(&self.db_path)?)
    }

    fn ensure_migrations_table(&self, connection: &Connection) -> StorageResult<()> {
        connection.execute_batch(
            r#"
                CREATE TABLE IF NOT EXISTS signal_migrations (
                    version INTEGER PRIMARY KEY,
                    name TEXT NOT NULL,
                    applied_at_ms INTEGER NOT NULL
                );
            "#,
        )?;

        Ok(())
    }

    fn run_migrations(&self, connection: &mut Connection) -> StorageResult<()> {
        for migration in MIGRATIONS {
            let already_applied = connection
                .query_row(
                    "SELECT 1 FROM signal_migrations WHERE version = ?1",
                    params![migration.version],
                    |_| Ok(()),
                )
                .optional()?
                .is_some();

            if already_applied {
                continue;
            }

            let transaction = connection.unchecked_transaction()?;
            transaction.execute_batch(migration.sql)?;
            transaction.execute(
                r#"
                    INSERT INTO signal_migrations (version, name, applied_at_ms)
                    VALUES (?1, ?2, ?3)
                "#,
                params![migration.version, migration.name, now_ms()],
            )?;
            transaction.commit()?;
        }

        Ok(())
    }

    fn insert_sample<T: serde::Serialize>(
        &self,
        sample_kind: &str,
        interface_id: Option<&str>,
        timestamp_ms: i64,
        sample: &T,
    ) -> StorageResult<()> {
        let connection = self.open()?;
        let payload_json = serde_json::to_string(sample)?;

        connection.execute(
            r#"
                INSERT INTO signal_samples (sample_kind, interface_id, timestamp_ms, payload_json)
                VALUES (?1, ?2, ?3, ?4)
            "#,
            params![sample_kind, interface_id, timestamp_ms, payload_json],
        )?;

        Ok(())
    }

    fn load_samples<T: serde::de::DeserializeOwned>(
        &self,
        sample_kind: &str,
        interface_id: Option<&str>,
        limit: usize,
    ) -> StorageResult<Vec<T>> {
        let connection = self.open()?;
        let mut items = Vec::new();

        if let Some(interface_id) = interface_id {
            let mut statement = connection.prepare(
                r#"
                    SELECT payload_json
                    FROM signal_samples
                    WHERE sample_kind = ?1 AND interface_id = ?2
                    ORDER BY timestamp_ms DESC
                    LIMIT ?3
                "#,
            )?;
            let mut rows = statement.query(params![sample_kind, interface_id, limit as i64])?;

            while let Some(row) = rows.next()? {
                let payload_json: String = row.get(0)?;
                items.push(serde_json::from_str(&payload_json)?);
            }
        } else {
            let mut statement = connection.prepare(
                r#"
                    SELECT payload_json
                    FROM signal_samples
                    WHERE sample_kind = ?1
                    ORDER BY timestamp_ms DESC
                    LIMIT ?2
                "#,
            )?;
            let mut rows = statement.query(params![sample_kind, limit as i64])?;

            while let Some(row) = rows.next()? {
                let payload_json: String = row.get(0)?;
                items.push(serde_json::from_str(&payload_json)?);
            }
        }

        items.reverse();
        Ok(items)
    }
}

#[derive(Debug)]
pub enum StorageError {
    Io(std::io::Error),
    Sqlite(rusqlite::Error),
    Json(serde_json::Error),
    ProjectDir(String),
}

impl fmt::Display for StorageError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io(err) => write!(formatter, "storage io error: {err}"),
            Self::Sqlite(err) => write!(formatter, "sqlite error: {err}"),
            Self::Json(err) => write!(formatter, "json error: {err}"),
            Self::ProjectDir(err) => write!(formatter, "project directory error: {err}"),
        }
    }
}

impl std::error::Error for StorageError {}

impl From<std::io::Error> for StorageError {
    fn from(value: std::io::Error) -> Self {
        Self::Io(value)
    }
}

impl From<rusqlite::Error> for StorageError {
    fn from(value: rusqlite::Error) -> Self {
        Self::Sqlite(value)
    }
}

impl From<serde_json::Error> for StorageError {
    fn from(value: serde_json::Error) -> Self {
        Self::Json(value)
    }
}

pub type StorageResult<T> = Result<T, StorageError>;

fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as i64
}
