#[cfg(target_os = "macos")]
mod macos;

use crate::types::ConnectivitySample;
use crate::types::NetworkInterface;
use crate::types::NetworkInterfaceSnapshot;
use crate::types::ProbeId;
use std::fmt;
use std::sync::Arc;

#[derive(Clone, Debug)]
pub struct ConnectivityProbeRequest {
    pub id: ProbeId,
    pub host: String,
    pub port: u16,
    pub timeout_ms: u64,
}

impl ConnectivityProbeRequest {
    pub fn gateway() -> Self {
        Self {
            id: ProbeId::Gateway,
            host: String::new(),
            port: 0,
            timeout_ms: 500,
        }
    }

    pub fn internet() -> Self {
        Self {
            id: ProbeId::Internet,
            host: "1.1.1.1".to_string(),
            port: 443,
            timeout_ms: 1_500,
        }
    }

    pub fn dns() -> Self {
        Self {
            id: ProbeId::Dns,
            host: "1.1.1.1".to_string(),
            port: 53,
            timeout_ms: 1_500,
        }
    }

    pub fn http() -> Self {
        Self {
            id: ProbeId::Http,
            host: "captive.apple.com".to_string(),
            port: 80,
            timeout_ms: 2_000,
        }
    }

    pub fn all() -> Vec<Self> {
        vec![Self::gateway(), Self::internet(), Self::dns(), Self::http()]
    }
}

#[derive(Clone, Debug)]
pub struct InterfaceCounters {
    pub timestamp_ms: i64,
    pub rx_bytes: u64,
    pub tx_bytes: u64,
    pub rx_packets: u64,
    pub tx_packets: u64,
    pub rx_errors: u64,
    pub tx_errors: u64,
}

pub trait InterfaceReader: Send + Sync {
    fn list_interfaces(&self) -> InterfaceReaderResult<Vec<NetworkInterface>>;
    fn read_interface(&self, interface_id: &str)
        -> InterfaceReaderResult<NetworkInterfaceSnapshot>;
    fn read_interface_counters(
        &self,
        interface_id: &str,
    ) -> InterfaceReaderResult<InterfaceCounters>;
    fn probe_connectivity(
        &self,
        interface_id: &str,
        request: &ConnectivityProbeRequest,
    ) -> InterfaceReaderResult<ConnectivitySample>;
}

pub fn create_default_interface_reader() -> Arc<dyn InterfaceReader> {
    #[cfg(target_os = "macos")]
    {
        Arc::new(macos::MacOsInterfaceReader::new())
    }

    #[cfg(not(target_os = "macos"))]
    {
        Arc::new(UnsupportedInterfaceReader)
    }
}

#[derive(Debug)]
pub enum InterfaceReaderError {
    NotFound(String),
    #[cfg(not(target_os = "macos"))]
    Unsupported(String),
    SystemCall(String),
    InvalidData(String),
    Io(std::io::Error),
}

impl fmt::Display for InterfaceReaderError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NotFound(message) => write!(formatter, "interface not found: {message}"),
            #[cfg(not(target_os = "macos"))]
            Self::Unsupported(message) => write!(formatter, "unsupported operation: {message}"),
            Self::SystemCall(message) => write!(formatter, "system call failed: {message}"),
            Self::InvalidData(message) => write!(formatter, "invalid interface data: {message}"),
            Self::Io(err) => write!(formatter, "io error: {err}"),
        }
    }
}

impl std::error::Error for InterfaceReaderError {}

impl From<std::io::Error> for InterfaceReaderError {
    fn from(value: std::io::Error) -> Self {
        Self::Io(value)
    }
}

pub type InterfaceReaderResult<T> = Result<T, InterfaceReaderError>;

#[cfg(not(target_os = "macos"))]
struct UnsupportedInterfaceReader;

#[cfg(not(target_os = "macos"))]
impl InterfaceReader for UnsupportedInterfaceReader {
    fn list_interfaces(&self) -> InterfaceReaderResult<Vec<NetworkInterface>> {
        Err(InterfaceReaderError::Unsupported(
            "interface reader is only implemented on macOS".to_string(),
        ))
    }

    fn read_interface(
        &self,
        _interface_id: &str,
    ) -> InterfaceReaderResult<NetworkInterfaceSnapshot> {
        Err(InterfaceReaderError::Unsupported(
            "interface reader is only implemented on macOS".to_string(),
        ))
    }

    fn read_interface_counters(
        &self,
        _interface_id: &str,
    ) -> InterfaceReaderResult<InterfaceCounters> {
        Err(InterfaceReaderError::Unsupported(
            "interface reader is only implemented on macOS".to_string(),
        ))
    }

    fn probe_connectivity(
        &self,
        _interface_id: &str,
        request: &ConnectivityProbeRequest,
    ) -> InterfaceReaderResult<ConnectivitySample> {
        Ok(ConnectivitySample {
            id: request.id.clone(),
            timestamp_ms: 0,
            status: crate::types::ProbeStatus::Unknown,
            latency_ms: None,
            error: Some("interface reader is only implemented on macOS".to_string()),
            detail: None,
        })
    }
}
