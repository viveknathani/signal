mod connectivity_sampler;
mod interface_reader;
mod storage;
mod throughput_sampler;
pub mod types;

use crate::connectivity_sampler::start_connectivity_sampler;
use crate::interface_reader::create_default_interface_reader;
use crate::interface_reader::InterfaceReader;
use crate::interface_reader::InterfaceReaderError;
use crate::storage::Store;
use crate::throughput_sampler::start_throughput_sampler;
use crate::types::AppEvent;
use crate::types::ConfigEvent;
use crate::types::ConnectivitySample;
use crate::types::InterfaceKind;
use crate::types::InterfaceStatus;
use crate::types::NetworkInterface;
use crate::types::NetworkInterfaceSnapshot;
use crate::types::ThroughputSample;
use crate::types::WifiSnapshot;
use serde::Serialize;
use std::sync::Arc;
use std::time::Duration;
use tauri::AppHandle;
use tauri::Emitter;
use tauri::Manager;
use tokio::sync::mpsc;
use tokio::sync::RwLock;

const CHANNEL_CAPACITY: usize = 256;
const IN_MEMORY_HISTORY_WINDOW_MS: i64 = 10 * 60 * 1_000;
const THROUGHPUT_SAMPLE_INTERVAL_MS: i64 = 1_000;
const CONNECTIVITY_SAMPLE_INTERVAL_MS: i64 = 5_000;
const SAMPLE_RETENTION_WINDOW_MS: i64 = 2 * 24 * 60 * 60 * 1_000;
const SAMPLE_RETENTION_CLEANUP_INTERVAL_SECS: u64 = 60 * 60;
pub const APP_STATE_UPDATED_EVENT: &str = "app://state-updated";
pub const THROUGHPUT_SAMPLE_EVENT: &str = "app://throughput-sample";

#[derive(Clone, Debug, Serialize)]
pub struct AppState {
    pub available_interfaces: Vec<NetworkInterface>,
    pub selected_interface: Option<String>,
    pub latest_interface_snapshot: Option<NetworkInterfaceSnapshot>,
    pub throughput_history: Vec<ThroughputSample>,
    pub connectivity_history: Vec<ConnectivitySample>,
}

impl AppState {
    pub fn bootstrap(available_interfaces: Vec<NetworkInterface>) -> Self {
        let mut state = Self {
            available_interfaces,
            selected_interface: None,
            latest_interface_snapshot: None,
            throughput_history: Vec::new(),
            connectivity_history: Vec::new(),
        };

        let default_interface_id = state
            .available_interfaces
            .iter()
            .find(|interface| matches!(interface.kind, InterfaceKind::Wifi))
            .or_else(|| state.available_interfaces.first())
            .map(|interface| interface.id.clone());

        if let Some(interface_id) = default_interface_id {
            state.select_interface(interface_id);
        }

        state
    }

    pub fn select_interface(&mut self, interface_id: String) {
        let next_snapshot = self
            .available_interfaces
            .iter()
            .find(|interface| interface.id == interface_id)
            .map(Self::snapshot_for_interface);

        if next_snapshot.is_some() {
            self.selected_interface = Some(interface_id);
            self.latest_interface_snapshot = next_snapshot;
        }
    }

    fn snapshot_for_interface(interface: &NetworkInterface) -> NetworkInterfaceSnapshot {
        NetworkInterfaceSnapshot {
            id: interface.id.clone(),
            kind: interface.kind.clone(),
            status: InterfaceStatus::Active,
            display_name: interface.display_name.clone(),
            is_up: true,
            is_running: true,
            ip_addresses: Vec::new(),
            mtu: Some(1500),
            mac_address: None,
            throughput: None,
            wifi: (matches!(interface.kind, InterfaceKind::Wifi)).then_some(WifiSnapshot {
                ssid: Some("Signal Lab".to_string()),
                tx_rate_mbps: Some(866.0),
                security: Some("WPA3".to_string()),
                standard: Some("802.11ax".to_string()),
            }),
            probes: Vec::new(),
        }
    }
}

#[derive(Clone)]
pub struct RuntimeHandle {
    sender: mpsc::Sender<AppEvent>,
    state: Arc<RwLock<AppState>>,
}

impl RuntimeHandle {
    pub async fn snapshot(&self) -> AppState {
        self.state.read().await.clone()
    }

    pub async fn set_selected_interface(&self, interface_id: String) -> Result<(), String> {
        self.sender
            .send(AppEvent::Config(ConfigEvent::SelectedInterfaceChanged(
                interface_id,
            )))
            .await
            .map_err(|err| format!("failed to send config event: {err}"))
    }
}

#[derive(Debug)]
pub enum RuntimeError {
    Storage(crate::storage::StorageError),
    InterfaceReader(InterfaceReaderError),
}

impl std::fmt::Display for RuntimeError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Storage(err) => write!(formatter, "{err}"),
            Self::InterfaceReader(err) => write!(formatter, "{err}"),
        }
    }
}

impl std::error::Error for RuntimeError {}

impl From<crate::storage::StorageError> for RuntimeError {
    fn from(value: crate::storage::StorageError) -> Self {
        Self::Storage(value)
    }
}

impl From<InterfaceReaderError> for RuntimeError {
    fn from(value: InterfaceReaderError) -> Self {
        Self::InterfaceReader(value)
    }
}

pub fn build_runtime(app_handle: AppHandle) -> Result<RuntimeHandle, RuntimeError> {
    let store = Store::new(&app_handle)?;
    store.initialize()?;

    let interface_reader = create_default_interface_reader();
    let available_interfaces = interface_reader.list_interfaces()?;
    let mut initial_state = AppState::bootstrap(available_interfaces);
    hydrate_state_from_store(&store, interface_reader.as_ref(), &mut initial_state)?;

    let state = Arc::new(RwLock::new(initial_state));
    let (sender, receiver) = mpsc::channel(CHANNEL_CAPACITY);

    start_event_reducer(
        app_handle.clone(),
        state.clone(),
        store.clone(),
        interface_reader.clone(),
        receiver,
    );
    start_sample_retention_task(store.clone());
    seed_initial_snapshot(state.clone(), sender.clone());
    start_throughput_sampler(interface_reader.clone(), state.clone(), sender.clone());
    start_interface_sampler(interface_reader.clone(), state.clone(), sender.clone());
    start_connectivity_sampler(interface_reader, state.clone(), sender.clone());

    Ok(RuntimeHandle { sender, state })
}

fn seed_initial_snapshot(state: Arc<RwLock<AppState>>, sender: mpsc::Sender<AppEvent>) {
    tauri::async_runtime::spawn(async move {
        let snapshot = {
            let state = state.read().await;
            state.latest_interface_snapshot.clone()
        };

        if let Some(snapshot) = snapshot {
            let _ = sender.send(AppEvent::InterfaceSnapshot(snapshot)).await;
        }
    });
}

fn start_sample_retention_task(store: Store) {
    tauri::async_runtime::spawn(async move {
        loop {
            let cutoff_timestamp_ms = now_ms() - SAMPLE_RETENTION_WINDOW_MS;
            if let Err(err) = store.delete_samples_older_than(cutoff_timestamp_ms) {
                eprintln!("signal sample retention cleanup failed: {err}");
            }

            tokio::time::sleep(Duration::from_secs(SAMPLE_RETENTION_CLEANUP_INTERVAL_SECS)).await;
        }
    });
}

fn start_event_reducer(
    app_handle: AppHandle,
    state: Arc<RwLock<AppState>>,
    store: Store,
    interface_reader: Arc<dyn InterfaceReader>,
    mut receiver: mpsc::Receiver<AppEvent>,
) {
    tauri::async_runtime::spawn(async move {
        while let Some(event) = receiver.recv().await {
            let mut state_guard = state.write().await;

            match event {
                AppEvent::Config(ConfigEvent::SelectedInterfaceChanged(interface_id)) => {
                    state_guard.select_interface(interface_id.clone());

                    if state_guard.selected_interface.as_deref() == Some(interface_id.as_str()) {
                        let _ = store.save_selected_interface(Some(&interface_id));

                        if let Ok(snapshot) = interface_reader.read_interface(&interface_id) {
                            state_guard.latest_interface_snapshot = Some(snapshot);
                        }
                    }
                }
                AppEvent::Throughput(sample) => {
                    let _ = store.insert_throughput_sample(&sample);
                    state_guard.throughput_history.push(sample.clone());
                    trim_throughput_history(&mut state_guard.throughput_history);

                    if state_guard
                        .selected_interface
                        .as_ref()
                        .is_some_and(|selected| selected == &sample.interface_id)
                    {
                        if let Some(snapshot) = state_guard.latest_interface_snapshot.as_mut() {
                            snapshot.throughput = Some(sample.clone());
                        }
                    }

                    let _ = app_handle.emit(THROUGHPUT_SAMPLE_EVENT, &sample);
                }
                AppEvent::Connectivity(sample) => {
                    let selected_interface = state_guard.selected_interface.as_deref();
                    let _ = store.insert_connectivity_sample(selected_interface, &sample);
                    state_guard.connectivity_history.push(sample.clone());
                    trim_connectivity_history(&mut state_guard.connectivity_history);

                    if let Some(snapshot) = state_guard.latest_interface_snapshot.as_mut() {
                        snapshot.probes.push(sample);
                        trim_connectivity_history(&mut snapshot.probes);
                    }
                }
                AppEvent::InterfaceSnapshot(snapshot) => {
                    state_guard.latest_interface_snapshot = Some(snapshot);
                }
            }

            let snapshot = state_guard.clone();
            drop(state_guard);

            let _ = app_handle.emit(APP_STATE_UPDATED_EVENT, &snapshot);
        }
    });
}

fn hydrate_state_from_store(
    store: &Store,
    interface_reader: &dyn InterfaceReader,
    state: &mut AppState,
) -> Result<(), RuntimeError> {
    if let Some(selected_interface) = store.load_selected_interface()? {
        state.select_interface(selected_interface);
    }

    let interface_filter = state.selected_interface.as_deref();
    state.throughput_history =
        store.load_recent_throughput_samples(interface_filter, throughput_history_limit())?;
    state.connectivity_history =
        store.load_recent_connectivity_samples(interface_filter, connectivity_history_limit())?;

    if let Some(selected_interface) = state.selected_interface.clone() {
        let mut snapshot = interface_reader.read_interface(&selected_interface)?;
        snapshot.throughput = state.throughput_history.last().cloned();
        snapshot.probes = state.connectivity_history.clone();
        trim_connectivity_history(&mut snapshot.probes);
        state.latest_interface_snapshot = Some(snapshot);
    }

    Ok(())
}

fn start_interface_sampler(
    interface_reader: Arc<dyn InterfaceReader>,
    state: Arc<RwLock<AppState>>,
    sender: mpsc::Sender<AppEvent>,
) {
    tauri::async_runtime::spawn(async move {
        loop {
            tokio::time::sleep(Duration::from_secs(10)).await;

            let selected_interface = {
                let state = state.read().await;
                state.selected_interface.clone()
            };

            let Some(interface_id) = selected_interface else {
                continue;
            };

            let Ok(snapshot) = interface_reader.read_interface(&interface_id) else {
                continue;
            };

            if sender
                .send(AppEvent::InterfaceSnapshot(snapshot))
                .await
                .is_err()
            {
                break;
            }
        }
    });
}

fn throughput_history_limit() -> usize {
    (IN_MEMORY_HISTORY_WINDOW_MS / THROUGHPUT_SAMPLE_INTERVAL_MS) as usize
}

fn connectivity_history_limit() -> usize {
    (IN_MEMORY_HISTORY_WINDOW_MS / CONNECTIVITY_SAMPLE_INTERVAL_MS) as usize
}

fn trim_throughput_history(items: &mut Vec<ThroughputSample>) {
    trim_history_by_time(items, |sample| sample.timestamp_ms);
}

fn trim_connectivity_history(items: &mut Vec<ConnectivitySample>) {
    trim_history_by_time(items, |sample| sample.timestamp_ms);
}

fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as i64
}

fn trim_history_by_time<T>(items: &mut Vec<T>, timestamp_ms: impl Fn(&T) -> i64) {
    let Some(latest_timestamp_ms) = items.last().map(&timestamp_ms) else {
        return;
    };
    let cutoff_ms = latest_timestamp_ms - IN_MEMORY_HISTORY_WINDOW_MS;
    let retain_from = items.partition_point(|item| timestamp_ms(item) < cutoff_ms);
    if retain_from > 0 {
        items.drain(0..retain_from);
    }
}

#[tauri::command]
async fn get_initial_state(runtime: tauri::State<'_, RuntimeHandle>) -> Result<AppState, String> {
    Ok(runtime.snapshot().await)
}

#[tauri::command]
async fn set_selected_interface(
    interface_id: String,
    runtime: tauri::State<'_, RuntimeHandle>,
) -> Result<(), String> {
    runtime.set_selected_interface(interface_id).await
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        .plugin(tauri_plugin_opener::init())
        .setup(|app| {
            let runtime = match build_runtime(app.handle().clone()) {
                Ok(runtime) => runtime,
                Err(err) => {
                    eprintln!("signal startup failed: {err}");
                    return Err(Box::new(err));
                }
            };
            app.manage(runtime);
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            get_initial_state,
            set_selected_interface
        ])
        .run(tauri::generate_context!())
        .expect("error while running tauri application");
}
