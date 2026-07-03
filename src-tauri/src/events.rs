use crate::types::ConnectivitySample;
use crate::types::NetworkInterfaceSnapshot;
use crate::types::ThroughputSample;
use serde::Serialize;

#[derive(Clone, Debug, Serialize)]
pub enum AppEvent {
    Config(ConfigEvent),
    Throughput(ThroughputSample),
    Connectivity(ConnectivitySample),
    InterfaceSnapshot(NetworkInterfaceSnapshot),
}

#[derive(Clone, Debug, Serialize)]
pub enum ConfigEvent {
    SelectedInterfaceChanged(String),
}
