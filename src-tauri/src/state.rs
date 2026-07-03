use crate::types::ConnectivitySample;
use crate::types::InterfaceKind;
use crate::types::InterfaceStatus;
use crate::types::NetworkInterface;
use crate::types::NetworkInterfaceSnapshot;
use crate::types::ThroughputSample;
use crate::types::WifiSnapshot;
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

        let mut state = Self {
            available_interfaces,
            selected_interface: None,
            latest_interface_snapshot: None,
            throughput_history: Vec::new(),
            connectivity_history: Vec::new(),
        };

        state.select_interface("en0".to_string());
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
