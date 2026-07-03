pub struct Migration {
    pub version: i64,
    pub name: &'static str,
    pub sql: &'static str,
}

pub const MIGRATIONS: &[Migration] = &[
    Migration {
        version: 1,
        name: "create_signal_state",
        sql: r#"
            CREATE TABLE signal_state (
                singleton_key INTEGER PRIMARY KEY CHECK (singleton_key = 1),
                selected_interface_id TEXT
            );
        "#,
    },
    Migration {
        version: 2,
        name: "create_signal_samples",
        sql: r#"
            CREATE TABLE signal_samples (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                sample_kind TEXT NOT NULL,
                interface_id TEXT,
                timestamp_ms INTEGER NOT NULL,
                payload_json TEXT NOT NULL
            );

            CREATE INDEX idx_signal_samples_kind_timestamp
                ON signal_samples(sample_kind, timestamp_ms DESC);

            CREATE INDEX idx_signal_samples_interface_kind_timestamp
                ON signal_samples(interface_id, sample_kind, timestamp_ms DESC);
        "#,
    },
];
