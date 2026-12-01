mod connectivity_sampler;
mod interface_reader;
#[cfg(target_os = "macos")]
mod menu_bar;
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
use serde::Deserialize;
use serde::Serialize;
use std::sync::Arc;
use std::time::Duration;
use tauri::tray::TrayIconBuilder;
use tauri::AppHandle;
use tauri::Emitter;
use tauri::Manager;
use tauri::WindowEvent;
use tokio::sync::mpsc;
use tokio::sync::RwLock;

const CHANNEL_CAPACITY: usize = 256;
const IN_MEMORY_HISTORY_WINDOW_MS: i64 = 10 * 60 * 1_000;
const THROUGHPUT_SAMPLE_INTERVAL_MS: i64 = 1_000;
const CONNECTIVITY_SAMPLE_INTERVAL_MS: i64 = 5_000;
const SAMPLE_RETENTION_WINDOW_MS: i64 = 2 * 24 * 60 * 60 * 1_000;
const SAMPLE_RETENTION_CLEANUP_INTERVAL_SECS: u64 = 60 * 60;
const TRAY_ID: &str = "throughput-status";
const DASHBOARD_LABEL: &str = "main";
const HIDDEN_LAUNCH_ARG: &str = "--hidden";
const TRAY_IDLE_THRESHOLD_BYTES_PER_SEC: f64 = 2_000.0;
const TRAY_NEUTRAL_RATIO_THRESHOLD: f64 = 0.15;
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
                    let previous_interface = state_guard.selected_interface.clone();
                    state_guard.select_interface(interface_id.clone());

                    if state_guard.selected_interface.as_deref() == Some(interface_id.as_str()) {
                        let _ = store.save_selected_interface(Some(&interface_id));

                        if state_guard.selected_interface != previous_interface {
                            state_guard.connectivity_history = store
                                .load_recent_connectivity_samples(
                                    Some(&interface_id),
                                    connectivity_history_limit(),
                                )
                                .unwrap_or_default();
                        }

                        if let Ok(snapshot) = interface_reader.read_interface(&interface_id) {
                            state_guard.latest_interface_snapshot = Some(snapshot);
                        }
                    }
                }
                AppEvent::Throughput(sample) => {
                    if !is_valid_throughput_sample(&sample) {
                        continue;
                    }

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
                AppEvent::Connectivity {
                    interface_id,
                    sample,
                } => {
                    if state_guard.selected_interface.as_deref() != Some(interface_id.as_str()) {
                        continue;
                    }

                    let _ = store.insert_connectivity_sample(Some(&interface_id), &sample);
                    state_guard.connectivity_history.push(sample.clone());
                    trim_connectivity_history(&mut state_guard.connectivity_history);

                    if let Some(snapshot) = state_guard.latest_interface_snapshot.as_mut() {
                        snapshot.probes.push(sample);
                        trim_connectivity_history(&mut snapshot.probes);
                    }
                }
                AppEvent::InterfaceSnapshot(snapshot) => {
                    if state_guard.selected_interface.as_deref() == Some(snapshot.id.as_str()) {
                        state_guard.latest_interface_snapshot = Some(snapshot);
                    }
                }
            }

            sync_tray_status(&app_handle, &state_guard);
            emit_state_if_visible(&app_handle, DASHBOARD_LABEL, &state_guard);
            #[cfg(target_os = "macos")]
            emit_state_if_visible(&app_handle, menu_bar::LABEL, &state_guard);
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
    state.throughput_history.retain(is_valid_throughput_sample);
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

fn is_valid_throughput_sample(sample: &ThroughputSample) -> bool {
    sample.rx_bytes_per_sec.is_finite()
        && sample.tx_bytes_per_sec.is_finite()
        && sample.rx_bytes_per_sec >= 0.0
        && sample.tx_bytes_per_sec >= 0.0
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

fn build_tray(app: &tauri::App) -> tauri::Result<()> {
    let tray = TrayIconBuilder::with_id(TRAY_ID)
        .tooltip("Signal")
        .title(tray_title(None, None));

    #[cfg(target_os = "macos")]
    let tray = tray.on_tray_icon_event(menu_bar::handle_tray_event);

    #[cfg(not(target_os = "macos"))]
    let tray = with_tray_menu(app, tray)?;

    tray.build(app)?;
    Ok(())
}

#[cfg(not(target_os = "macos"))]
fn with_tray_menu(
    app: &tauri::App,
    tray: TrayIconBuilder<tauri::Wry>,
) -> tauri::Result<TrayIconBuilder<tauri::Wry>> {
    use tauri::menu::MenuBuilder;
    use tauri::menu::MenuItemBuilder;
    use tauri::menu::PredefinedMenuItem;
    use tauri::tray::MouseButton;
    use tauri::tray::MouseButtonState;
    use tauri::tray::TrayIconEvent;

    const TRAY_MENU_OPEN_ID: &str = "open-dashboard";
    const TRAY_MENU_QUIT_ID: &str = "quit-signal";

    let open_item = MenuItemBuilder::with_id(TRAY_MENU_OPEN_ID, "Open Signal").build(app)?;
    let quit_item = MenuItemBuilder::with_id(TRAY_MENU_QUIT_ID, "Quit Signal").build(app)?;
    let menu = MenuBuilder::new(app)
        .item(&open_item)
        .separator()
        .item(&quit_item)
        .separator()
        .item(&PredefinedMenuItem::hide(app, Some("Hide Signal"))?)
        .build()?;

    Ok(tray
        .menu(&menu)
        .show_menu_on_left_click(false)
        .on_menu_event(move |app, event| match event.id().as_ref() {
            TRAY_MENU_OPEN_ID => open_main_window(app),
            TRAY_MENU_QUIT_ID => app.exit(0),
            _ => {}
        })
        .on_tray_icon_event(|tray, event| {
            if let TrayIconEvent::Click {
                button: MouseButton::Left,
                button_state: MouseButtonState::Up,
                ..
            } = event
            {
                open_main_window(tray.app_handle());
            }
        }))
}

fn open_main_window(app: &AppHandle) {
    let Some(window) = app.get_webview_window(DASHBOARD_LABEL) else {
        eprintln!("signal tray: failed to find main window");
        return;
    };

    if let Err(err) = window.unminimize() {
        eprintln!("signal tray: failed to unminimize main window: {err}");
    }
    if let Err(err) = window.show() {
        eprintln!("signal tray: failed to show main window: {err}");
    }
    sync_window_state(app, DASHBOARD_LABEL);
    if let Err(err) = window.set_focus() {
        eprintln!("signal tray: failed to focus main window: {err}");
    }
}

fn sync_window_state(app: &AppHandle, label: &'static str) {
    let Some(runtime) = app.try_state::<RuntimeHandle>() else {
        return;
    };
    let runtime = runtime.inner().clone();
    let app_handle = app.clone();

    tauri::async_runtime::spawn(async move {
        let state = runtime.state.read().await;
        emit_state_if_visible(&app_handle, label, &state);
    });
}

fn emit_state_if_visible(app: &AppHandle, label: &str, state: &AppState) {
    let Some(window) = app.get_webview_window(label) else {
        return;
    };

    if window.is_visible().unwrap_or(false) {
        let _ = app.emit_to(label, APP_STATE_UPDATED_EVENT, state);
    }
}

fn sync_tray_status(app: &AppHandle, state: &AppState) {
    let Some(tray) = app.tray_by_id(TRAY_ID) else {
        return;
    };

    let last_sample = state
        .latest_interface_snapshot
        .as_ref()
        .and_then(|snapshot| snapshot.throughput.as_ref())
        .or_else(|| {
            let selected_interface = state.selected_interface.as_deref()?;
            state
                .throughput_history
                .iter()
                .rev()
                .find(|sample| sample.interface_id == selected_interface)
        });
    let _ = tray.set_title(Some(&tray_title(
        state.latest_interface_snapshot.as_ref(),
        last_sample,
    )));
}

fn tray_title(
    snapshot: Option<&NetworkInterfaceSnapshot>,
    sample: Option<&ThroughputSample>,
) -> String {
    let status = sample
        .or_else(|| snapshot.and_then(|snapshot| snapshot.throughput.as_ref()))
        .map(tray_signal_state)
        .unwrap_or(TrafficLightState::Neutral);

    let sample = sample.or_else(|| snapshot.and_then(|snapshot| snapshot.throughput.as_ref()));
    let download = sample.map(|sample| sample.rx_bytes_per_sec).unwrap_or(0.0);
    let upload = sample.map(|sample| sample.tx_bytes_per_sec).unwrap_or(0.0);

    format!(
        "{}↓{} ↑{}",
        status.icon(),
        format_tray_rate(download),
        format_tray_rate(upload)
    )
}

fn tray_signal_state(sample: &ThroughputSample) -> TrafficLightState {
    let download = sample.rx_bytes_per_sec.max(0.0);
    let upload = sample.tx_bytes_per_sec.max(0.0);
    let peak = download.max(upload);

    if peak < TRAY_IDLE_THRESHOLD_BYTES_PER_SEC {
        return TrafficLightState::Neutral;
    }

    let delta_ratio = (download - upload).abs() / peak;
    if delta_ratio <= TRAY_NEUTRAL_RATIO_THRESHOLD {
        TrafficLightState::Neutral
    } else if download > upload {
        TrafficLightState::DownloadHeavy
    } else {
        TrafficLightState::UploadHeavy
    }
}

fn format_tray_rate(bytes_per_second: f64) -> String {
    let kilobytes_per_second = (bytes_per_second.max(0.0)) / 1_000.0;
    if kilobytes_per_second >= 1_000.0 {
        format!("{:>4.1}MB/s", kilobytes_per_second / 1_000.0)
    } else {
        format!("{:>4.1}KB/s", kilobytes_per_second)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum TrafficLightState {
    DownloadHeavy,
    UploadHeavy,
    Neutral,
}

impl TrafficLightState {
    fn icon(self) -> &'static str {
        match self {
            Self::DownloadHeavy => "🟢",
            Self::UploadHeavy => "🔵",
            Self::Neutral => "🟡",
        }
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

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
enum MenuBarAction {
    Open,
    Hide,
    Dismiss,
    Quit,
}

#[tauri::command]
fn menu_bar_action(app: AppHandle, action: MenuBarAction) -> Result<(), String> {
    #[cfg(target_os = "macos")]
    if let Some(window) = app.get_webview_window(menu_bar::LABEL) {
        window.hide().map_err(|err| err.to_string())?;
    }

    match action {
        MenuBarAction::Open => open_main_window(&app),
        MenuBarAction::Hide => {
            if let Some(window) = app.get_webview_window(DASHBOARD_LABEL) {
                window.hide().map_err(|err| err.to_string())?;
            }
        }
        MenuBarAction::Dismiss => {}
        MenuBarAction::Quit => app.exit(0),
    }
    Ok(())
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    let builder = tauri::Builder::default();

    #[cfg(target_os = "macos")]
    let builder = builder.plugin(tauri_plugin_autostart::init(
        tauri_plugin_autostart::MacosLauncher::LaunchAgent,
        Some(vec![HIDDEN_LAUNCH_ARG]),
    ));

    builder
        .plugin(tauri_plugin_opener::init())
        .setup(|app| {
            #[cfg(target_os = "macos")]
            {
                app.set_activation_policy(tauri::ActivationPolicy::Accessory);

                #[cfg(not(debug_assertions))]
                {
                    use tauri_plugin_autostart::ManagerExt;

                    if let Err(err) = app.autolaunch().enable() {
                        eprintln!("signal startup: failed to enable launch at login: {err}");
                    }
                }
            }

            build_tray(app)?;

            let runtime = match build_runtime(app.handle().clone()) {
                Ok(runtime) => runtime,
                Err(err) => {
                    eprintln!("signal startup failed: {err}");
                    return Err(Box::new(err));
                }
            };
            let initial_state = tauri::async_runtime::block_on(runtime.snapshot());
            app.manage(runtime);
            sync_tray_status(&app.handle().clone(), &initial_state);

            #[cfg(target_os = "macos")]
            menu_bar::build(app.handle())?;

            if !std::env::args().any(|arg| arg == HIDDEN_LAUNCH_ARG) {
                open_main_window(app.handle());
            }

            Ok(())
        })
        .on_window_event(|window, event| {
            if window.label() == DASHBOARD_LABEL {
                if let WindowEvent::CloseRequested { api, .. } = event {
                    api.prevent_close();
                    if let Err(err) = window.hide() {
                        eprintln!("signal window: failed to hide dashboard: {err}");
                    }
                }
            }

            #[cfg(target_os = "macos")]
            if window.label() == menu_bar::LABEL && matches!(event, WindowEvent::Focused(false)) {
                if let Err(err) = window.hide() {
                    eprintln!("signal tray: failed to dismiss menu bar popover: {err}");
                }
            }
        })
        .invoke_handler(tauri::generate_handler![
            get_initial_state,
            set_selected_interface,
            menu_bar_action
        ])
        .run(tauri::generate_context!())
        .expect("error while running tauri application");
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample(rx_bytes_per_sec: f64, tx_bytes_per_sec: f64) -> ThroughputSample {
        ThroughputSample {
            interface_id: "en0".to_string(),
            timestamp_ms: 0,
            rx_bytes_per_sec,
            tx_bytes_per_sec,
            rx_packets_per_sec: 0.0,
            tx_packets_per_sec: 0.0,
            rx_errors_per_sec: 0.0,
            tx_errors_per_sec: 0.0,
        }
    }

    #[test]
    fn tray_signal_is_red_when_download_is_meaningfully_higher() {
        assert_eq!(
            tray_signal_state(&sample(91_000.0, 11_300.0)),
            TrafficLightState::DownloadHeavy
        );
    }

    #[test]
    fn tray_signal_is_green_when_upload_is_meaningfully_higher() {
        assert_eq!(
            tray_signal_state(&sample(12_000.0, 80_000.0)),
            TrafficLightState::UploadHeavy
        );
    }

    #[test]
    fn tray_signal_is_yellow_when_traffic_is_idle_or_balanced() {
        assert_eq!(
            tray_signal_state(&sample(1_000.0, 500.0)),
            TrafficLightState::Neutral
        );
        assert_eq!(
            tray_signal_state(&sample(40_000.0, 44_000.0)),
            TrafficLightState::Neutral
        );
    }

    #[test]
    fn tray_rate_format_switches_to_megabytes() {
        assert_eq!(format_tray_rate(950_000.0), "950.0KB/s");
        assert_eq!(format_tray_rate(1_260_000.0), " 1.3MB/s");
    }
}
