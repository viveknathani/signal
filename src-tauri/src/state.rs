use crate::types::ConnectivitySample;
use crate::types::InterfaceKind;
use crate::types::InterfaceStatus;
use crate::types::NetworkInterface;
use crate::types::NetworkInterfaceSnapshot;
use crate::types::ThroughputSample;
use serde::Serialize;

#[derive(Clone, Debug, Serialize)]
pub struct AppState {
    pub available_interfaces: Vec<NetworkInterface>,
    pub selected_interface: Option<String>,
    pub latest_interface_snapshot: Option<NetworkInterfaceSnapshot>,
    pub throughput_history: Vec<ThroughputSample>,
    pub connectivity_history: Vec<ConnectivitySample>,
}

impl AppState {
    pub fn bootstrap() -> Self {
        let available_interfaces = vec![
            NetworkInterface {
                id: "en0".to_string(),
                kind: InterfaceKind::Wifi,
                display_name: "Wi-Fi".to_string(),
            },
            NetworkInterface {
                id: "en1".to_string(),
                kind: InterfaceKind::Ethernet,
                display_name: "Ethernet".to_string(),
            },
        ];

        let selected_interface = Some("en0".to_string());
        let latest_interface_snapshot = Some(NetworkInterfaceSnapshot {
            id: "en0".to_string(),
            kind: InterfaceKind::Wifi,
            status: InterfaceStatus::Active,
            display_name: "Wi-Fi".to_string(),
            is_up: true,
            is_running: true,
            ip_addresses: Vec::new(),
            mtu: Some(1500),
            mac_address: None,
            throughput: None,
            wifi: None,
            probes: Vec::new(),
        });

        Self {
            available_interfaces,
            selected_interface,
            latest_interface_snapshot,
            throughput_history: Vec::new(),
            connectivity_history: Vec::new(),
        }
    }
}
