use crate::interface_reader::create_default_interface_reader;
use crate::interface_reader::ConnectivityProbeRequest;
use crate::interface_reader::InterfaceCounters;
use crate::interface_reader::InterfaceReader;
use crate::interface_reader::InterfaceReaderError;
use crate::state::AppState;
use crate::storage::Store;
use crate::types::AppEvent;
use crate::types::ConfigEvent;
use crate::types::ConnectivitySample;
use crate::types::ProbeStatus;
use crate::types::ThroughputSample;
use std::sync::Arc;
use std::time::Duration;
use std::time::SystemTime;
use std::time::UNIX_EPOCH;
use tauri::AppHandle;
use tauri::Emitter;
use tokio::sync::mpsc;
use tokio::sync::RwLock;

const CHANNEL_CAPACITY: usize = 256;
const HISTORY_LIMIT: usize = 120;
pub const APP_STATE_UPDATED_EVENT: &str = "app://state-updated";
pub const THROUGHPUT_SAMPLE_EVENT: &str = "app://throughput-sample";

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
                    trim_history(&mut state_guard.throughput_history);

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
                    trim_history(&mut state_guard.connectivity_history);

                    if let Some(snapshot) = state_guard.latest_interface_snapshot.as_mut() {
                        snapshot.probes.push(sample);
                        trim_history(&mut snapshot.probes);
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
        store.load_recent_throughput_samples(interface_filter, HISTORY_LIMIT)?;
    state.connectivity_history =
        store.load_recent_connectivity_samples(interface_filter, HISTORY_LIMIT)?;

    if let Some(selected_interface) = state.selected_interface.clone() {
        let mut snapshot = interface_reader.read_interface(&selected_interface)?;
        snapshot.throughput = state.throughput_history.last().cloned();
        snapshot.probes = state.connectivity_history.clone();
        state.latest_interface_snapshot = Some(snapshot);
    }

    Ok(())
}

fn start_throughput_sampler(
    interface_reader: Arc<dyn InterfaceReader>,
    state: Arc<RwLock<AppState>>,
    sender: mpsc::Sender<AppEvent>,
) {
    tauri::async_runtime::spawn(async move {
        let mut previous_sample: Option<InterfaceCounters> = None;
        let mut previous_interface_id: Option<String> = None;

        loop {
            tokio::time::sleep(Duration::from_secs(1)).await;

            let selected_interface = {
                let state = state.read().await;
                state.selected_interface.clone()
            };

            let Some(interface_id) = selected_interface else {
                continue;
            };

            let current_sample = match interface_reader.read_interface_counters(&interface_id) {
                Ok(sample) => sample,
                Err(_) => {
                    previous_sample = None;
                    previous_interface_id = Some(interface_id);
                    continue;
                }
            };

            let sample = previous_sample
                .as_ref()
                .filter(|_| previous_interface_id.as_deref() == Some(interface_id.as_str()))
                .and_then(|previous| {
                    throughput_sample_from_counters(&interface_id, previous, &current_sample)
                });

            previous_interface_id = Some(interface_id.clone());
            previous_sample = Some(current_sample);

            let Some(sample) = sample else {
                continue;
            };

            if sender.send(AppEvent::Throughput(sample)).await.is_err() {
                break;
            }
        }
    });
}

fn throughput_sample_from_counters(
    interface_id: &str,
    previous: &InterfaceCounters,
    current: &InterfaceCounters,
) -> Option<ThroughputSample> {
    let elapsed_ms = current.timestamp_ms - previous.timestamp_ms;
    if elapsed_ms <= 0 {
        return None;
    }

    let elapsed_secs = elapsed_ms as f64 / 1_000.0;

    Some(ThroughputSample {
        interface_id: interface_id.to_string(),
        timestamp_ms: current.timestamp_ms,
        rx_bytes_per_sec: counter_rate(previous.rx_bytes, current.rx_bytes, elapsed_secs),
        tx_bytes_per_sec: counter_rate(previous.tx_bytes, current.tx_bytes, elapsed_secs),
        rx_packets_per_sec: counter_rate(previous.rx_packets, current.rx_packets, elapsed_secs),
        tx_packets_per_sec: counter_rate(previous.tx_packets, current.tx_packets, elapsed_secs),
        rx_errors_per_sec: counter_rate(previous.rx_errors, current.rx_errors, elapsed_secs),
        tx_errors_per_sec: counter_rate(previous.tx_errors, current.tx_errors, elapsed_secs),
    })
}

fn counter_rate(previous: u64, current: u64, elapsed_secs: f64) -> f64 {
    current.wrapping_sub(previous) as f64 / elapsed_secs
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

fn start_connectivity_sampler(
    interface_reader: Arc<dyn InterfaceReader>,
    state: Arc<RwLock<AppState>>,
    sender: mpsc::Sender<AppEvent>,
) {
    tauri::async_runtime::spawn(async move {
        let request = ConnectivityProbeRequest::internet();

        loop {
            tokio::time::sleep(Duration::from_secs(5)).await;

            let selected_interface = {
                let state = state.read().await;
                state.selected_interface.clone()
            };

            let Some(_interface_id) = selected_interface else {
                continue;
            };

            let sample = match interface_reader.probe_connectivity(&_interface_id, &request) {
                Ok(sample) => sample,
                Err(err) => ConnectivitySample {
                    id: request.id.clone(),
                    timestamp_ms: timestamp_ms(),
                    status: ProbeStatus::Failed,
                    latency_ms: None,
                    error: Some(err.to_string()),
                },
            };

            if sender.send(AppEvent::Connectivity(sample)).await.is_err() {
                break;
            }
        }
    });
}

fn trim_history<T>(items: &mut Vec<T>) {
    if items.len() > HISTORY_LIMIT {
        let overflow = items.len() - HISTORY_LIMIT;
        items.drain(0..overflow);
    }
}

fn timestamp_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as i64
}

#[cfg(test)]
mod tests {
    use super::counter_rate;
    use super::throughput_sample_from_counters;
    use crate::interface_reader::InterfaceCounters;

    #[test]
    fn throughput_sample_uses_counter_deltas() {
        let previous = InterfaceCounters {
            timestamp_ms: 1_000,
            rx_bytes: 1_000,
            tx_bytes: 500,
            rx_packets: 100,
            tx_packets: 80,
            rx_errors: 4,
            tx_errors: 2,
        };
        let current = InterfaceCounters {
            timestamp_ms: 3_000,
            rx_bytes: 3_000,
            tx_bytes: 2_500,
            rx_packets: 140,
            tx_packets: 120,
            rx_errors: 6,
            tx_errors: 4,
        };

        let sample = throughput_sample_from_counters("en0", &previous, &current).unwrap();

        assert_eq!(sample.interface_id, "en0");
        assert_eq!(sample.timestamp_ms, 3_000);
        assert_eq!(sample.rx_bytes_per_sec, 1_000.0);
        assert_eq!(sample.tx_bytes_per_sec, 1_000.0);
        assert_eq!(sample.rx_packets_per_sec, 20.0);
        assert_eq!(sample.tx_packets_per_sec, 20.0);
        assert_eq!(sample.rx_errors_per_sec, 1.0);
        assert_eq!(sample.tx_errors_per_sec, 1.0);
    }

    #[test]
    fn counter_rate_handles_wraparound() {
        let rate = counter_rate(u64::MAX - 4, 7, 1.0);
        assert_eq!(rate, 12.0);
    }
}
