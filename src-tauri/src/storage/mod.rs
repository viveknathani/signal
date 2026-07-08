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

    pub fn delete_samples_older_than(&self, cutoff_timestamp_ms: i64) -> StorageResult<usize> {
        let connection = self.open()?;
        let deleted_rows = connection.execute(
            "DELETE FROM signal_samples WHERE timestamp_ms < ?1",
            params![cutoff_timestamp_ms],
        )?;
        Ok(deleted_rows)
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

#[cfg(test)]
mod tests {
    use super::Store;
    use crate::types::ConnectivitySample;
    use crate::types::ProbeId;
    use crate::types::ProbeStatus;
    use crate::types::ThroughputSample;
    use rusqlite::Connection;
    use std::fs;
    use std::path::PathBuf;
    use std::sync::atomic::AtomicU64;
    use std::sync::atomic::Ordering;
    use std::time::SystemTime;
    use std::time::UNIX_EPOCH;

    static NEXT_TEST_ID: AtomicU64 = AtomicU64::new(0);

    impl Store {
        fn for_test(db_path: PathBuf) -> Self {
            Self { db_path }
        }
    }

    struct TestStore {
        store: Store,
        db_path: PathBuf,
    }

    impl TestStore {
        fn new() -> Self {
            let test_id = NEXT_TEST_ID.fetch_add(1, Ordering::Relaxed);
            let unique = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos();
            let db_path =
                std::env::temp_dir().join(format!("signal-storage-{unique}-{test_id}.db"));

            Self {
                store: Store::for_test(db_path.clone()),
                db_path,
            }
        }
    }

    impl Drop for TestStore {
        fn drop(&mut self) {
            let _ = fs::remove_file(&self.db_path);
        }
    }

    #[test]
    fn initialize_creates_schema_and_tracks_migrations() {
        let test_store = TestStore::new();

        test_store.store.initialize().unwrap();
        test_store.store.initialize().unwrap();

        let connection = Connection::open(&test_store.db_path).unwrap();
        let migration_count: i64 = connection
            .query_row("SELECT COUNT(*) FROM signal_migrations", [], |row| {
                row.get(0)
            })
            .unwrap();
        let state_table_exists: i64 = connection
            .query_row(
                "SELECT COUNT(*) FROM sqlite_master WHERE type = 'table' AND name = 'signal_state'",
                [],
                |row| row.get(0),
            )
            .unwrap();
        let samples_table_exists: i64 = connection
            .query_row(
                "SELECT COUNT(*) FROM sqlite_master WHERE type = 'table' AND name = 'signal_samples'",
                [],
                |row| row.get(0),
            )
            .unwrap();

        assert_eq!(migration_count, 2);
        assert_eq!(state_table_exists, 1);
        assert_eq!(samples_table_exists, 1);
    }

    #[test]
    fn save_and_load_selected_interface_round_trip() {
        let test_store = TestStore::new();
        test_store.store.initialize().unwrap();

        assert_eq!(test_store.store.load_selected_interface().unwrap(), None);

        test_store
            .store
            .save_selected_interface(Some("en0"))
            .unwrap();
        assert_eq!(
            test_store.store.load_selected_interface().unwrap(),
            Some("en0".to_string())
        );

        test_store
            .store
            .save_selected_interface(Some("en7"))
            .unwrap();
        assert_eq!(
            test_store.store.load_selected_interface().unwrap(),
            Some("en7".to_string())
        );

        test_store.store.save_selected_interface(None).unwrap();
        assert_eq!(test_store.store.load_selected_interface().unwrap(), None);
    }

    #[test]
    fn throughput_samples_respect_interface_filter_and_limit() {
        let test_store = TestStore::new();
        test_store.store.initialize().unwrap();

        let samples = [
            ThroughputSample {
                interface_id: "en0".to_string(),
                timestamp_ms: 1_000,
                rx_bytes_per_sec: 100.0,
                tx_bytes_per_sec: 10.0,
                rx_packets_per_sec: 5.0,
                tx_packets_per_sec: 2.0,
                rx_errors_per_sec: 0.0,
                tx_errors_per_sec: 0.0,
            },
            ThroughputSample {
                interface_id: "en1".to_string(),
                timestamp_ms: 2_000,
                rx_bytes_per_sec: 200.0,
                tx_bytes_per_sec: 20.0,
                rx_packets_per_sec: 10.0,
                tx_packets_per_sec: 4.0,
                rx_errors_per_sec: 1.0,
                tx_errors_per_sec: 0.0,
            },
            ThroughputSample {
                interface_id: "en0".to_string(),
                timestamp_ms: 3_000,
                rx_bytes_per_sec: 300.0,
                tx_bytes_per_sec: 30.0,
                rx_packets_per_sec: 15.0,
                tx_packets_per_sec: 6.0,
                rx_errors_per_sec: 0.0,
                tx_errors_per_sec: 1.0,
            },
        ];

        for sample in &samples {
            test_store.store.insert_throughput_sample(sample).unwrap();
        }

        let all = test_store
            .store
            .load_recent_throughput_samples(None, 10)
            .unwrap();
        let en0_only = test_store
            .store
            .load_recent_throughput_samples(Some("en0"), 10)
            .unwrap();
        let limited = test_store
            .store
            .load_recent_throughput_samples(None, 2)
            .unwrap();

        assert_eq!(all.len(), 3);
        assert_eq!(all[0].timestamp_ms, 1_000);
        assert_eq!(all[2].timestamp_ms, 3_000);

        assert_eq!(en0_only.len(), 2);
        assert!(en0_only.iter().all(|sample| sample.interface_id == "en0"));
        assert_eq!(en0_only[0].timestamp_ms, 1_000);
        assert_eq!(en0_only[1].timestamp_ms, 3_000);

        assert_eq!(limited.len(), 2);
        assert_eq!(limited[0].timestamp_ms, 2_000);
        assert_eq!(limited[1].timestamp_ms, 3_000);
    }

    #[test]
    fn connectivity_samples_round_trip_with_optional_interface() {
        let test_store = TestStore::new();
        test_store.store.initialize().unwrap();

        let internet_sample = ConnectivitySample {
            id: ProbeId::Internet,
            timestamp_ms: 1_000,
            status: ProbeStatus::Healthy,
            latency_ms: Some(12.0),
            error: None,
            detail: Some("captive.apple.com:80".to_string()),
        };
        let dns_sample = ConnectivitySample {
            id: ProbeId::Dns,
            timestamp_ms: 2_000,
            status: ProbeStatus::Failed,
            latency_ms: None,
            error: Some("timed out".to_string()),
            detail: Some("1.1.1.1:53".to_string()),
        };

        test_store
            .store
            .insert_connectivity_sample(Some("en0"), &internet_sample)
            .unwrap();
        test_store
            .store
            .insert_connectivity_sample(None, &dns_sample)
            .unwrap();

        let all = test_store
            .store
            .load_recent_connectivity_samples(None, 10)
            .unwrap();
        let en0_only = test_store
            .store
            .load_recent_connectivity_samples(Some("en0"), 10)
            .unwrap();

        assert_eq!(all.len(), 2);
        assert!(matches!(all[0].id, ProbeId::Internet));
        assert!(matches!(all[1].id, ProbeId::Dns));

        assert_eq!(en0_only.len(), 1);
        assert!(matches!(en0_only[0].id, ProbeId::Internet));
        assert_eq!(en0_only[0].latency_ms, Some(12.0));
    }

    #[test]
    fn delete_samples_older_than_removes_only_expired_rows() {
        let test_store = TestStore::new();
        test_store.store.initialize().unwrap();

        let throughput_sample = ThroughputSample {
            interface_id: "en0".to_string(),
            timestamp_ms: 1_000,
            rx_bytes_per_sec: 100.0,
            tx_bytes_per_sec: 10.0,
            rx_packets_per_sec: 5.0,
            tx_packets_per_sec: 2.0,
            rx_errors_per_sec: 0.0,
            tx_errors_per_sec: 0.0,
        };
        let connectivity_sample = ConnectivitySample {
            id: ProbeId::Internet,
            timestamp_ms: 2_000,
            status: ProbeStatus::Healthy,
            latency_ms: Some(12.0),
            error: None,
            detail: Some("captive.apple.com:80".to_string()),
        };
        let recent_sample = ThroughputSample {
            interface_id: "en0".to_string(),
            timestamp_ms: 3_000,
            rx_bytes_per_sec: 300.0,
            tx_bytes_per_sec: 30.0,
            rx_packets_per_sec: 15.0,
            tx_packets_per_sec: 6.0,
            rx_errors_per_sec: 0.0,
            tx_errors_per_sec: 0.0,
        };

        test_store
            .store
            .insert_throughput_sample(&throughput_sample)
            .unwrap();
        test_store
            .store
            .insert_connectivity_sample(Some("en0"), &connectivity_sample)
            .unwrap();
        test_store
            .store
            .insert_throughput_sample(&recent_sample)
            .unwrap();

        let deleted_rows = test_store.store.delete_samples_older_than(2_500).unwrap();
        let throughput_samples = test_store
            .store
            .load_recent_throughput_samples(None, 10)
            .unwrap();
        let connectivity_samples = test_store
            .store
            .load_recent_connectivity_samples(None, 10)
            .unwrap();

        assert_eq!(deleted_rows, 2);
        assert_eq!(throughput_samples.len(), 1);
        assert_eq!(throughput_samples[0].timestamp_ms, 3_000);
        assert!(connectivity_samples.is_empty());
    }
}
