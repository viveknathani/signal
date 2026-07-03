use crate::events::AppEvent;
use crate::events::ConfigEvent;
use crate::state::AppState;
use crate::types::ConnectivitySample;
use crate::types::InterfaceKind;
use crate::types::InterfaceStatus;
use crate::types::NetworkInterfaceSnapshot;
use crate::types::ProbeId;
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

pub fn build_runtime(app_handle: AppHandle) -> RuntimeHandle {
    let state = Arc::new(RwLock::new(AppState::bootstrap()));
    let (sender, receiver) = mpsc::channel(CHANNEL_CAPACITY);

    start_event_reducer(app_handle.clone(), state.clone(), receiver);
    seed_initial_snapshot(state.clone(), sender.clone());
    start_dummy_throughput_sampler(state.clone(), sender.clone());
    start_dummy_connectivity_sampler(state.clone(), sender.clone());

    RuntimeHandle { sender, state }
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
    mut receiver: mpsc::Receiver<AppEvent>,
) {
    tauri::async_runtime::spawn(async move {
        while let Some(event) = receiver.recv().await {
            let mut state_guard = state.write().await;

            match event {
                AppEvent::Config(ConfigEvent::SelectedInterfaceChanged(interface_id)) => {
                    state_guard.selected_interface = Some(interface_id.clone());
                    state_guard.latest_interface_snapshot = state_guard
                        .available_interfaces
                        .iter()
                        .find(|interface| interface.id == interface_id)
                        .map(|interface| NetworkInterfaceSnapshot {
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
                            wifi: (matches!(interface.kind, InterfaceKind::Wifi)).then_some(
                                crate::types::WifiSnapshot {
                                    ssid: Some("Signal Lab".to_string()),
                                    tx_rate_mbps: Some(866.0),
                                    security: Some("WPA3".to_string()),
                                    standard: Some("802.11ax".to_string()),
                                },
                            ),
                            probes: Vec::new(),
                        });
                }
                AppEvent::Throughput(sample) => {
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

fn start_dummy_throughput_sampler(state: Arc<RwLock<AppState>>, sender: mpsc::Sender<AppEvent>) {
    tauri::async_runtime::spawn(async move {
        let mut tick: u64 = 0;

        loop {
            tokio::time::sleep(Duration::from_secs(1)).await;

            let selected_interface = {
                let state = state.read().await;
                state.selected_interface.clone()
            };

            let Some(interface_id) = selected_interface else {
                continue;
            };

            tick += 1;
            let phase = tick as f64;
            let sample = ThroughputSample {
                interface_id,
                timestamp_ms: timestamp_ms(),
                rx_bytes_per_sec: 1_500_000.0 + phase.sin().abs() * 800_000.0,
                tx_bytes_per_sec: 320_000.0 + (phase / 2.0).cos().abs() * 220_000.0,
                rx_packets_per_sec: 900.0 + phase.sin().abs() * 120.0,
                tx_packets_per_sec: 340.0 + (phase / 3.0).cos().abs() * 60.0,
                rx_errors_per_sec: 0.0,
                tx_errors_per_sec: 0.0,
            };

            if sender.send(AppEvent::Throughput(sample)).await.is_err() {
                break;
            }
        }
    });
}

fn start_dummy_connectivity_sampler(state: Arc<RwLock<AppState>>, sender: mpsc::Sender<AppEvent>) {
    tauri::async_runtime::spawn(async move {
        loop {
            tokio::time::sleep(Duration::from_secs(5)).await;

            let selected_interface = {
                let state = state.read().await;
                state.selected_interface.clone()
            };

            if selected_interface.is_none() {
                continue;
            }

            let sample = ConnectivitySample {
                id: ProbeId::Internet,
                timestamp_ms: timestamp_ms(),
                status: ProbeStatus::Healthy,
                latency_ms: Some(18.0),
                error: None,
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
