export interface NetworkInterface {
  id: string;
  kind: "Wifi" | "Ethernet" | "ThunderBolt";
  display_name: string;
}

export interface ThroughputSample {
  interface_id: string;
  timestamp_ms: number;
  rx_bytes_per_sec: number;
  tx_bytes_per_sec: number;
  rx_packets_per_sec: number;
  tx_packets_per_sec: number;
  rx_errors_per_sec: number;
  tx_errors_per_sec: number;
}

export interface ConnectivitySample {
  id: "Gateway" | "Internet" | "Dns" | "Http";
  timestamp_ms: number;
  status: "Unknown" | "Healthy" | "Failed";
  latency_ms: number | null;
  error: string | null;
  detail: string | null;
}

export interface NetworkInterfaceSnapshot {
  id: string;
  kind: "Wifi" | "Ethernet" | "ThunderBolt";
  status: "Active" | "Disconnected" | "Disabled" | "Unknown";
  display_name: string;
  is_up: boolean;
  is_running: boolean;
  ip_addresses: Array<{
    addr: string;
    family: "V4" | "V6";
    scope: "Private" | "LinkLocal" | "Global" | "Loopback" | "Unknown";
  }>;
  mtu: number | null;
  mac_address: string | null;
  throughput: ThroughputSample | null;
  wifi: {
    ssid: string | null;
    tx_rate_mbps: number | null;
    security: string | null;
    standard: string | null;
  } | null;
  probes: ConnectivitySample[];
}

export interface AppState {
  available_interfaces: NetworkInterface[];
  selected_interface: string | null;
  latest_interface_snapshot: NetworkInterfaceSnapshot | null;
  throughput_history: ThroughputSample[];
  connectivity_history: ConnectivitySample[];
}
