use serde::Serialize;

pub enum AppEvent {
    Config(ConfigEvent),
    Throughput(ThroughputSample),
    Connectivity(ConnectivitySample),
    InterfaceSnapshot(NetworkInterfaceSnapshot),
}

pub enum ConfigEvent {
    SelectedInterfaceChanged(String),
}

#[derive(Clone, Debug, Serialize)]
pub struct NetworkInterface {
  pub id: String,
  pub kind: InterfaceKind,
  pub display_name: String,
}

#[derive(Clone, Debug, Serialize)]
pub enum InterfaceKind {
  Wifi,
  Ethernet,
  ThunderBolt
}

#[derive(Clone, Debug, Serialize)]
pub struct NetworkInterfaceSnapshot {
  pub id: String,
  pub kind: InterfaceKind,
  pub status: InterfaceStatus,
  pub display_name: String,
  pub is_up: bool,
  pub is_running: bool,
  pub ip_addresses: Vec<IpAddress>,
  pub mtu: Option<u32>,
  pub mac_address: Option<String>,
  pub throughput: Option<ThroughputSample>,
  pub wifi: Option<WifiSnapshot>,
  pub probes: Vec<ConnectivitySample>,
}

#[derive(Clone, Debug, Serialize)]
pub enum InterfaceStatus {
    Active,
    Disconnected,
    Disabled,
    Unknown,
}

#[derive(Clone, Debug, Serialize)]
pub struct IpAddress {
    pub addr: String,
    pub family: IpFamily,
    pub scope: IpScope,
}

#[derive(Clone, Debug, Serialize)]
pub enum IpFamily {
    V4,
    V6,
}

#[derive(Clone, Debug, Serialize)]
pub enum IpScope {
    Private,
    LinkLocal,
    Global,
    Loopback,
    Unknown,
}

#[derive(Clone, Debug, Serialize)]
pub struct ThroughputSample {
    pub interface_id: String,
    pub timestamp_ms: i64,
    pub rx_bytes_per_sec: f64,
    pub tx_bytes_per_sec: f64,
    pub rx_packets_per_sec: f64,
    pub tx_packets_per_sec: f64,
    pub rx_errors_per_sec: f64,
    pub tx_errors_per_sec: f64,
}

#[derive(Clone, Debug, Serialize)]
pub struct WifiSnapshot {
    pub ssid: Option<String>,
    pub tx_rate_mbps: Option<f64>,
    pub security: Option<String>,
    pub standard: Option<String>,
}

#[derive(Clone, Debug, Serialize)]
pub struct ConnectivitySample {
    pub id: ProbeId,
    pub timestamp_ms: i64,
    pub status: ProbeStatus,
    pub latency_ms: Option<f64>,
    pub error: Option<String>,
}

#[derive(Clone, Debug, Serialize)]
pub enum ProbeId {
    Gateway,
    Internet,
    Dns,
    Http,
}

#[derive(Clone, Debug, Serialize)]
pub enum ProbeStatus {
    Unknown,
    Healthy,
    Failed,
}
