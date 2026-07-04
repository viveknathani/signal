use super::ConnectivityProbeRequest;
use super::InterfaceCounters;
use super::InterfaceReader;
use super::InterfaceReaderError;
use super::InterfaceReaderResult;
use crate::types::ConnectivitySample;
use crate::types::InterfaceKind;
use crate::types::InterfaceStatus;
use crate::types::IpAddress;
use crate::types::IpFamily;
use crate::types::IpScope;
use crate::types::NetworkInterface;
use crate::types::NetworkInterfaceSnapshot;
use crate::types::ProbeStatus;
use crate::types::WifiSnapshot;
use core::ffi::c_void;
use core_foundation::base::TCFType;
use core_foundation::string::CFString;
use core_foundation::string::CFStringRef as WrappedCFStringRef;
use core_foundation_sys::array::CFArrayGetCount;
use core_foundation_sys::array::CFArrayGetValueAtIndex;
use core_foundation_sys::array::CFArrayRef;
use core_foundation_sys::base::Boolean;
use core_foundation_sys::base::CFIndex;
use core_foundation_sys::base::CFRelease;
use core_foundation_sys::base::CFRetain;
use core_foundation_sys::dictionary::CFDictionaryGetValue;
use core_foundation_sys::dictionary::CFDictionaryRef;
use core_foundation_sys::string::kCFStringEncodingUTF8;
use core_foundation_sys::string::CFStringGetCString;
use core_foundation_sys::string::CFStringGetCStringPtr;
use core_foundation_sys::string::CFStringGetLength;
use core_foundation_sys::string::CFStringGetMaximumSizeForEncoding;
use core_foundation_sys::string::CFStringRef;
use libc::freeifaddrs;
use libc::getifaddrs;
use libc::if_data;
use libc::if_nametoindex;
use libc::ifaddrs;
use libc::ifreq;
use libc::sockaddr;
use libc::sockaddr_in;
use libc::sockaddr_in6;
use libc::AF_INET;
use libc::AF_INET6;
use libc::AF_LINK;
use libc::IFF_RUNNING;
use libc::IFF_UP;
use libc::IPPROTO_IP;
use libc::IPPROTO_IPV6;
use libc::SOCK_DGRAM;
use libc::{self};
use objc2_core_wlan::CWPHYMode;
use objc2_core_wlan::CWSecurity;
use objc2_core_wlan::CWWiFiClient;
use objc2_foundation::NSString;
use socket2::Domain;
use socket2::Protocol;
use socket2::SockAddr;
use socket2::Socket;
use socket2::Type;
use std::collections::HashSet;
use std::ffi::CStr;
use std::ffi::CString;
use std::mem;
use std::net::Ipv4Addr;
use std::net::Ipv6Addr;
use std::net::SocketAddr;
use std::net::ToSocketAddrs;
use std::os::fd::AsRawFd;
use std::ptr;
use std::time::Duration;
use std::time::Instant;
use std::time::SystemTime;
use std::time::UNIX_EPOCH;
use system_configuration_sys::dynamic_store::SCDynamicStoreCopyValue;
use system_configuration_sys::dynamic_store::SCDynamicStoreCreate;
use system_configuration_sys::network_configuration::kSCNetworkInterfaceTypeEthernet;
use system_configuration_sys::network_configuration::kSCNetworkInterfaceTypeIEEE80211;
use system_configuration_sys::network_configuration::SCNetworkInterfaceCopyAll;
use system_configuration_sys::network_configuration::SCNetworkInterfaceGetBSDName;
use system_configuration_sys::network_configuration::SCNetworkInterfaceGetHardwareAddressString;
use system_configuration_sys::network_configuration::SCNetworkInterfaceGetInterfaceType;
use system_configuration_sys::network_configuration::SCNetworkInterfaceGetLocalizedDisplayName;
use system_configuration_sys::network_configuration::SCNetworkInterfaceRef;
use system_configuration_sys::schema_definitions::kSCDynamicStorePropNetPrimaryInterface;
use system_configuration_sys::schema_definitions::kSCPropNetIPv4Router;

const IP_BOUND_IF: libc::c_int = 25;
const IPV6_BOUND_IF: libc::c_int = 125;
const SIOCGIFMTU_REQUEST: libc::c_ulong = 0xc020_6933;

pub struct MacOsInterfaceReader;

impl MacOsInterfaceReader {
    pub fn new() -> Self {
        Self
    }
}

impl InterfaceReader for MacOsInterfaceReader {
    fn list_interfaces(&self) -> InterfaceReaderResult<Vec<NetworkInterface>> {
        let mut seen = HashSet::new();
        let mut interfaces = Vec::new();

        for interface_ref in copy_all_interfaces()? {
            let Some(metadata) = sc_interface_metadata(interface_ref)? else {
                continue;
            };

            if seen.insert(metadata.id.clone()) {
                interfaces.push(NetworkInterface {
                    id: metadata.id,
                    kind: metadata.kind,
                    display_name: metadata.display_name,
                });
            }
        }

        interfaces.sort_by(|left, right| left.display_name.cmp(&right.display_name));
        Ok(interfaces)
    }

    fn read_interface(
        &self,
        interface_id: &str,
    ) -> InterfaceReaderResult<NetworkInterfaceSnapshot> {
        let metadata = find_interface_metadata(interface_id)?
            .ok_or_else(|| InterfaceReaderError::NotFound(interface_id.to_string()))?;
        let live_data = read_live_interface_data(interface_id)?;

        Ok(NetworkInterfaceSnapshot {
            id: metadata.id,
            kind: metadata.kind.clone(),
            status: live_data.status,
            display_name: metadata.display_name,
            is_up: live_data.is_up,
            is_running: live_data.is_running,
            ip_addresses: live_data.ip_addresses,
            mtu: live_data.mtu,
            mac_address: metadata.mac_address,
            throughput: None,
            wifi: read_wifi_snapshot(&interface_id, &metadata.kind),
            probes: Vec::new(),
        })
    }

    fn read_interface_counters(
        &self,
        interface_id: &str,
    ) -> InterfaceReaderResult<InterfaceCounters> {
        read_interface_counters(interface_id)
    }

    fn probe_connectivity(
        &self,
        interface_id: &str,
        request: &ConnectivityProbeRequest,
    ) -> InterfaceReaderResult<ConnectivitySample> {
        if matches!(request.id, crate::types::ProbeId::Gateway) {
            return probe_gateway(interface_id, request);
        }

        let timestamp_ms = now_ms();
        let interface_index = interface_index(interface_id)?;
        let resolved = (request.host.as_str(), request.port).to_socket_addrs()?;
        let mut last_error = None;

        for address in resolved {
            let start = Instant::now();
            match connect_on_interface(interface_index, address, request.timeout_ms) {
                Ok(()) => {
                    return Ok(ConnectivitySample {
                        id: request.id.clone(),
                        timestamp_ms,
                        status: ProbeStatus::Healthy,
                        latency_ms: Some(start.elapsed().as_secs_f64() * 1_000.0),
                        error: None,
                        detail: Some(format!("{}:{}", request.host, request.port)),
                    });
                }
                Err(err) => {
                    last_error = Some(err.to_string());
                }
            }
        }

        Ok(ConnectivitySample {
            id: request.id.clone(),
            timestamp_ms,
            status: ProbeStatus::Failed,
            latency_ms: None,
            error: last_error.or_else(|| Some("failed to resolve probe target".to_string())),
            detail: Some(format!("{}:{}", request.host, request.port)),
        })
    }
}

#[derive(Clone)]
struct InterfaceMetadata {
    id: String,
    kind: InterfaceKind,
    display_name: String,
    mac_address: Option<String>,
}

struct LiveInterfaceData {
    status: InterfaceStatus,
    is_up: bool,
    is_running: bool,
    ip_addresses: Vec<IpAddress>,
    mtu: Option<u32>,
}

fn read_wifi_snapshot(interface_id: &str, kind: &InterfaceKind) -> Option<WifiSnapshot> {
    if !matches!(kind, InterfaceKind::Wifi) {
        return None;
    }

    let interface_name = NSString::from_str(interface_id);
    let interface =
        unsafe { CWWiFiClient::sharedWiFiClient().interfaceWithName(Some(&interface_name)) }?;
    let snapshot = WifiSnapshot {
        ssid: unsafe { interface.ssid().map(|ssid| ssid.to_string()) },
        tx_rate_mbps: unsafe {
            let tx_rate = interface.transmitRate();
            (tx_rate > 0.0).then_some(tx_rate)
        },
        security: unsafe { map_cw_security(interface.security()) },
        standard: unsafe { map_cw_phy_mode(interface.activePHYMode()) },
    };

    (snapshot.ssid.is_some()
        || snapshot.tx_rate_mbps.is_some()
        || snapshot.security.is_some()
        || snapshot.standard.is_some())
    .then_some(snapshot)
}

fn map_cw_phy_mode(phy_mode: CWPHYMode) -> Option<String> {
    let standard = if phy_mode == CWPHYMode::Mode11a {
        "802.11a"
    } else if phy_mode == CWPHYMode::Mode11b {
        "802.11b"
    } else if phy_mode == CWPHYMode::Mode11g {
        "802.11g"
    } else if phy_mode == CWPHYMode::Mode11n {
        "802.11n"
    } else if phy_mode == CWPHYMode::Mode11ac {
        "802.11ac"
    } else if phy_mode == CWPHYMode::Mode11ax {
        "802.11ax"
    } else {
        return None;
    };

    Some(standard.to_string())
}

fn map_cw_security(security: CWSecurity) -> Option<String> {
    let label = if security == CWSecurity::None {
        "Open"
    } else if security == CWSecurity::WEP {
        "WEP"
    } else if security == CWSecurity::WPAPersonal {
        "WPA Personal"
    } else if security == CWSecurity::WPAPersonalMixed {
        "WPA Personal Mixed"
    } else if security == CWSecurity::WPA2Personal {
        "WPA2 Personal"
    } else if security == CWSecurity::Personal {
        "Personal"
    } else if security == CWSecurity::DynamicWEP {
        "Dynamic WEP"
    } else if security == CWSecurity::WPAEnterprise {
        "WPA Enterprise"
    } else if security == CWSecurity::WPAEnterpriseMixed {
        "WPA Enterprise Mixed"
    } else if security == CWSecurity::WPA2Enterprise {
        "WPA2 Enterprise"
    } else if security == CWSecurity::Enterprise {
        "Enterprise"
    } else if security == CWSecurity::WPA3Personal {
        "WPA3 Personal"
    } else if security == CWSecurity::WPA3Enterprise {
        "WPA3 Enterprise"
    } else if security == CWSecurity::WPA3Transition {
        "WPA3 Transition"
    } else if security == CWSecurity::OWE {
        "OWE"
    } else if security == CWSecurity::OWETransition {
        "OWE Transition"
    } else {
        return None;
    };

    Some(label.to_string())
}

fn probe_gateway(
    selected_interface_id: &str,
    request: &ConnectivityProbeRequest,
) -> InterfaceReaderResult<ConnectivitySample> {
    let timestamp_ms = now_ms();
    let default_route = read_default_route()?;
    let is_selected_route = default_route
        .as_ref()
        .is_some_and(|route| route.primary_interface == selected_interface_id);
    let gateway = default_route
        .as_ref()
        .and_then(|route| route.router.clone());

    Ok(ConnectivitySample {
        id: request.id.clone(),
        timestamp_ms,
        status: if is_selected_route && gateway.is_some() {
            ProbeStatus::Healthy
        } else {
            ProbeStatus::Failed
        },
        latency_ms: None,
        detail: gateway.clone(),
        error: if gateway.is_none() {
            Some("no default gateway available".to_string())
        } else if !is_selected_route {
            Some("selected interface is not carrying the default route".to_string())
        } else {
            None
        },
    })
}

fn read_default_route() -> InterfaceReaderResult<Option<DefaultRoute>> {
    unsafe {
        let store_name = CFString::new("signal.interface_reader");
        let store = SCDynamicStoreCreate(
            ptr::null(),
            store_name.as_concrete_TypeRef(),
            None,
            ptr::null_mut(),
        );
        if store.is_null() {
            return Err(InterfaceReaderError::SystemCall(
                "SCDynamicStoreCreate returned null".to_string(),
            ));
        }

        let key = CFString::new("State:/Network/Global/IPv4");
        let value = SCDynamicStoreCopyValue(store, key.as_concrete_TypeRef());
        CFRelease(store.cast::<c_void>());
        if value.is_null() {
            return Ok(None);
        }

        let dictionary = value as CFDictionaryRef;
        let primary_interface =
            cf_dictionary_get_string(dictionary, kSCDynamicStorePropNetPrimaryInterface);
        let router = cf_dictionary_get_string(dictionary, kSCPropNetIPv4Router);
        CFRelease(value.cast::<c_void>());

        Ok(primary_interface.map(|primary_interface| DefaultRoute {
            primary_interface,
            router,
        }))
    }
}

unsafe fn cf_dictionary_get_string(
    dictionary: CFDictionaryRef,
    key: WrappedCFStringRef,
) -> Option<String> {
    if dictionary.is_null() || key.is_null() {
        return None;
    }

    let value = CFDictionaryGetValue(dictionary, key.cast::<c_void>());
    if value.is_null() {
        return None;
    }

    cf_string_to_owned_string(value as CFStringRef)
}

struct DefaultRoute {
    primary_interface: String,
    router: Option<String>,
}

fn read_interface_counters(interface_id: &str) -> InterfaceReaderResult<InterfaceCounters> {
    let mut addrs: *mut ifaddrs = ptr::null_mut();
    let result = unsafe { getifaddrs(&mut addrs) };
    if result != 0 {
        return Err(InterfaceReaderError::SystemCall(
            std::io::Error::last_os_error().to_string(),
        ));
    }

    let mut current = addrs;
    let mut counters = None;

    while !current.is_null() {
        let entry = unsafe { &*current };
        let name = unsafe { CStr::from_ptr(entry.ifa_name) }.to_string_lossy();

        if name == interface_id
            && matches_address_family(entry.ifa_addr, AF_LINK)
            && !entry.ifa_data.is_null()
        {
            let data = unsafe { &*(entry.ifa_data as *const if_data) };
            counters = Some(InterfaceCounters {
                timestamp_ms: now_ms(),
                rx_bytes: u64::from(data.ifi_ibytes),
                tx_bytes: u64::from(data.ifi_obytes),
                rx_packets: u64::from(data.ifi_ipackets),
                tx_packets: u64::from(data.ifi_opackets),
                rx_errors: u64::from(data.ifi_ierrors),
                tx_errors: u64::from(data.ifi_oerrors),
            });
            break;
        }

        current = entry.ifa_next;
    }

    unsafe { freeifaddrs(addrs) };

    counters.ok_or_else(|| InterfaceReaderError::NotFound(interface_id.to_string()))
}

fn copy_all_interfaces() -> InterfaceReaderResult<Vec<SCNetworkInterfaceRef>> {
    let array_ref = raw_copy_all_interfaces()?;
    unsafe {
        let count = CFArrayGetCount(array_ref);
        let mut interfaces = Vec::with_capacity(count as usize);

        for index in 0..count {
            let value = CFArrayGetValueAtIndex(array_ref, index);
            if !value.is_null() {
                CFRetain(value);
                interfaces.push(value as SCNetworkInterfaceRef);
            }
        }

        CFRelease(array_ref as *const c_void);
        Ok(interfaces)
    }
}

fn raw_copy_all_interfaces() -> InterfaceReaderResult<CFArrayRef> {
    unsafe {
        let array_ref = SCNetworkInterfaceCopyAll();
        if array_ref.is_null() {
            return Err(InterfaceReaderError::SystemCall(
                "SCNetworkInterfaceCopyAll returned null".to_string(),
            ));
        }

        Ok(array_ref)
    }
}

fn find_interface_metadata(interface_id: &str) -> InterfaceReaderResult<Option<InterfaceMetadata>> {
    for interface_ref in copy_all_interfaces()? {
        let metadata = sc_interface_metadata(interface_ref)?;
        if metadata
            .as_ref()
            .is_some_and(|metadata| metadata.id == interface_id)
        {
            return Ok(metadata);
        }
    }

    Ok(None)
}

fn sc_interface_metadata(
    interface_ref: SCNetworkInterfaceRef,
) -> InterfaceReaderResult<Option<InterfaceMetadata>> {
    let Some(id) = raw_get_bsd_name(interface_ref)? else {
        return Ok(None);
    };

    let display_name = raw_get_display_name(interface_ref)?.unwrap_or_else(|| id.clone());
    let interface_type = raw_get_interface_type(interface_ref);
    let Some(kind) = map_interface_kind(interface_type, &display_name) else {
        return Ok(None);
    };
    let mac_address = raw_get_hardware_address(interface_ref)?;

    Ok(Some(InterfaceMetadata {
        id,
        kind,
        display_name,
        mac_address,
    }))
}

fn map_interface_kind(
    interface_type_ref: core_foundation::string::CFStringRef,
    display_name: &str,
) -> Option<InterfaceKind> {
    if interface_type_ref.is_null() {
        return None;
    }

    let is_thunderbolt = display_name.to_ascii_lowercase().contains("thunderbolt");
    let interface_type = unsafe { cf_string_to_rust_string(interface_type_ref) }?;
    let wifi_type = unsafe { cf_string_to_rust_string(kSCNetworkInterfaceTypeIEEE80211) }?;
    let ethernet_type = unsafe { cf_string_to_rust_string(kSCNetworkInterfaceTypeEthernet) }?;

    if interface_type == wifi_type {
        Some(InterfaceKind::Wifi)
    } else if is_thunderbolt {
        Some(InterfaceKind::ThunderBolt)
    } else if interface_type == ethernet_type {
        Some(InterfaceKind::Ethernet)
    } else {
        None
    }
}

fn read_live_interface_data(interface_id: &str) -> InterfaceReaderResult<LiveInterfaceData> {
    let mut addrs: *mut ifaddrs = ptr::null_mut();
    let result = unsafe { getifaddrs(&mut addrs) };
    if result != 0 {
        return Err(InterfaceReaderError::SystemCall(
            std::io::Error::last_os_error().to_string(),
        ));
    }

    let mut current = addrs;
    let mut ip_addresses = Vec::new();
    let mut flags = None;

    while !current.is_null() {
        let entry = unsafe { &*current };
        let name = unsafe { CStr::from_ptr(entry.ifa_name) }.to_string_lossy();

        if name == interface_id {
            flags.get_or_insert(entry.ifa_flags);

            if let Some(address) = parse_ip_address(entry.ifa_addr) {
                ip_addresses.push(address);
            }
        }

        current = entry.ifa_next;
    }

    unsafe { freeifaddrs(addrs) };

    let flags = flags.ok_or_else(|| InterfaceReaderError::NotFound(interface_id.to_string()))?;
    let is_up = flags & (IFF_UP as u32) != 0;
    let is_running = flags & (IFF_RUNNING as u32) != 0;
    let status = if is_up && is_running {
        InterfaceStatus::Active
    } else if is_up {
        InterfaceStatus::Disconnected
    } else {
        InterfaceStatus::Disabled
    };

    Ok(LiveInterfaceData {
        status,
        is_up,
        is_running,
        ip_addresses,
        mtu: read_interface_mtu(interface_id)?,
    })
}

fn raw_get_bsd_name(interface_ref: SCNetworkInterfaceRef) -> InterfaceReaderResult<Option<String>> {
    unsafe {
        Ok(cf_string_from_get(SCNetworkInterfaceGetBSDName(
            interface_ref,
        )))
    }
}

fn raw_get_display_name(
    interface_ref: SCNetworkInterfaceRef,
) -> InterfaceReaderResult<Option<String>> {
    unsafe {
        Ok(cf_string_from_get(
            SCNetworkInterfaceGetLocalizedDisplayName(interface_ref),
        ))
    }
}

fn raw_get_hardware_address(
    interface_ref: SCNetworkInterfaceRef,
) -> InterfaceReaderResult<Option<String>> {
    unsafe {
        Ok(cf_string_from_get(
            SCNetworkInterfaceGetHardwareAddressString(interface_ref),
        ))
    }
}

fn raw_get_interface_type(interface_ref: SCNetworkInterfaceRef) -> CFStringRef {
    unsafe { SCNetworkInterfaceGetInterfaceType(interface_ref) }
}

fn parse_ip_address(address: *mut sockaddr) -> Option<IpAddress> {
    if address.is_null() {
        return None;
    }

    unsafe {
        match i32::from((*address).sa_family) {
            AF_INET => {
                let address = &*(address as *const sockaddr_in);
                let ip = Ipv4Addr::from(address.sin_addr.s_addr.to_ne_bytes());
                Some(IpAddress {
                    addr: ip.to_string(),
                    family: IpFamily::V4,
                    scope: classify_ipv4_scope(ip),
                })
            }
            AF_INET6 => {
                let address = &*(address as *const sockaddr_in6);
                let ip = Ipv6Addr::from(address.sin6_addr.s6_addr);
                Some(IpAddress {
                    addr: ip.to_string(),
                    family: IpFamily::V6,
                    scope: classify_ipv6_scope(ip),
                })
            }
            _ => None,
        }
    }
}

fn matches_address_family(address: *mut sockaddr, family: libc::c_int) -> bool {
    if address.is_null() {
        return false;
    }

    unsafe { i32::from((*address).sa_family) == family }
}

fn classify_ipv4_scope(ip: Ipv4Addr) -> IpScope {
    if ip.is_loopback() {
        IpScope::Loopback
    } else if ip.is_private() {
        IpScope::Private
    } else if ip.is_link_local() {
        IpScope::LinkLocal
    } else {
        IpScope::Global
    }
}

fn classify_ipv6_scope(ip: Ipv6Addr) -> IpScope {
    let segments = ip.segments();
    if ip.is_loopback() {
        IpScope::Loopback
    } else if (segments[0] & 0xffc0) == 0xfe80 {
        IpScope::LinkLocal
    } else if (segments[0] & 0xfe00) == 0xfc00 {
        IpScope::Private
    } else {
        IpScope::Global
    }
}

fn read_interface_mtu(interface_id: &str) -> InterfaceReaderResult<Option<u32>> {
    let interface_name = CString::new(interface_id).map_err(|_| {
        InterfaceReaderError::InvalidData(format!("invalid interface name: {interface_id}"))
    })?;
    let socket = unsafe { libc::socket(AF_INET, SOCK_DGRAM, 0) };
    if socket < 0 {
        return Err(InterfaceReaderError::SystemCall(
            std::io::Error::last_os_error().to_string(),
        ));
    }

    let mut request: ifreq = unsafe { mem::zeroed() };
    unsafe {
        ptr::copy_nonoverlapping(
            interface_name.as_ptr(),
            request.ifr_name.as_mut_ptr(),
            interface_name.as_bytes().len(),
        );
    }

    let status = unsafe { libc::ioctl(socket, SIOCGIFMTU_REQUEST, &mut request) };
    let error = std::io::Error::last_os_error();
    unsafe { libc::close(socket) };

    if status < 0 {
        return Err(InterfaceReaderError::SystemCall(error.to_string()));
    }

    let mtu = unsafe { request.ifr_ifru.ifru_mtu };
    Ok((mtu > 0).then_some(mtu as u32))
}

fn interface_index(interface_id: &str) -> InterfaceReaderResult<u32> {
    let interface_name = CString::new(interface_id).map_err(|_| {
        InterfaceReaderError::InvalidData(format!("invalid interface name: {interface_id}"))
    })?;
    let index = unsafe { if_nametoindex(interface_name.as_ptr()) };
    if index == 0 {
        return Err(InterfaceReaderError::NotFound(interface_id.to_string()));
    }

    Ok(index)
}

fn connect_on_interface(
    interface_index: u32,
    address: SocketAddr,
    timeout_ms: u64,
) -> std::io::Result<()> {
    let domain = match address {
        SocketAddr::V4(_) => Domain::IPV4,
        SocketAddr::V6(_) => Domain::IPV6,
    };
    let socket = Socket::new(domain, Type::STREAM, Some(Protocol::TCP))?;
    bind_socket_to_interface(&socket, interface_index, address)?;
    socket.connect_timeout(&SockAddr::from(address), Duration::from_millis(timeout_ms))
}

fn bind_socket_to_interface(
    socket: &Socket,
    interface_index: u32,
    address: SocketAddr,
) -> std::io::Result<()> {
    let index = interface_index as libc::c_uint;
    let (level, option) = match address {
        SocketAddr::V4(_) => (IPPROTO_IP, IP_BOUND_IF),
        SocketAddr::V6(_) => (IPPROTO_IPV6, IPV6_BOUND_IF),
    };

    let result = unsafe {
        libc::setsockopt(
            socket.as_raw_fd(),
            level,
            option,
            (&index as *const libc::c_uint).cast::<c_void>(),
            mem::size_of_val(&index) as libc::socklen_t,
        )
    };

    if result == 0 {
        Ok(())
    } else {
        Err(std::io::Error::last_os_error())
    }
}

unsafe fn cf_string_from_get(string_ref: CFStringRef) -> Option<String> {
    cf_string_to_owned_string(string_ref)
}

unsafe fn cf_string_to_rust_string(string_ref: CFStringRef) -> Option<String> {
    cf_string_to_owned_string(string_ref)
}

unsafe fn cf_string_to_owned_string(string_ref: CFStringRef) -> Option<String> {
    if string_ref.is_null() {
        return None;
    }

    let c_string = CFStringGetCStringPtr(string_ref, kCFStringEncodingUTF8);
    if !c_string.is_null() {
        return Some(
            std::ffi::CStr::from_ptr(c_string)
                .to_string_lossy()
                .into_owned(),
        );
    }

    let length: CFIndex = CFStringGetLength(string_ref);
    let max_size = CFStringGetMaximumSizeForEncoding(length, kCFStringEncodingUTF8);
    if max_size < 0 {
        return None;
    }

    let mut buffer = vec![0u8; max_size as usize + 1];
    let success: Boolean = CFStringGetCString(
        string_ref,
        buffer.as_mut_ptr().cast(),
        buffer.len() as CFIndex,
        kCFStringEncodingUTF8,
    );
    if success == 0 {
        return None;
    }

    Some(
        std::ffi::CStr::from_ptr(buffer.as_ptr().cast())
            .to_string_lossy()
            .into_owned(),
    )
}

fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as i64
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn classify_ipv4_scope_variants() {
        assert!(matches!(
            classify_ipv4_scope(Ipv4Addr::new(127, 0, 0, 1)),
            IpScope::Loopback
        ));
        assert!(matches!(
            classify_ipv4_scope(Ipv4Addr::new(192, 168, 1, 10)),
            IpScope::Private
        ));
        assert!(matches!(
            classify_ipv4_scope(Ipv4Addr::new(169, 254, 1, 10)),
            IpScope::LinkLocal
        ));
        assert!(matches!(
            classify_ipv4_scope(Ipv4Addr::new(1, 1, 1, 1)),
            IpScope::Global
        ));
    }

    #[test]
    fn classify_ipv6_scope_variants() {
        assert!(matches!(
            classify_ipv6_scope(Ipv6Addr::LOCALHOST),
            IpScope::Loopback
        ));
        assert!(matches!(
            classify_ipv6_scope("fe80::1".parse().unwrap()),
            IpScope::LinkLocal
        ));
        assert!(matches!(
            classify_ipv6_scope("fd00::1".parse().unwrap()),
            IpScope::Private
        ));
        assert!(matches!(
            classify_ipv6_scope("2606:4700:4700::1111".parse().unwrap()),
            IpScope::Global
        ));
    }

    #[test]
    fn thunderbolt_display_name_maps_to_thunderbolt_kind() {
        let ethernet_type = unsafe { kSCNetworkInterfaceTypeEthernet };
        assert!(matches!(
            map_interface_kind(ethernet_type, "Thunderbolt Bridge"),
            Some(InterfaceKind::ThunderBolt)
        ));
    }

    #[test]
    fn maps_corewlan_security_to_label() {
        assert_eq!(
            map_cw_security(CWSecurity::WPA2Personal).as_deref(),
            Some("WPA2 Personal")
        );
    }

    #[test]
    fn maps_corewlan_phy_mode_to_standard() {
        assert_eq!(
            map_cw_phy_mode(CWPHYMode::Mode11ax).as_deref(),
            Some("802.11ax")
        );
    }

    #[cfg(target_os = "macos")]
    #[test]
    #[ignore = "macOS native smoke test"]
    fn smoke_copy_all_interfaces() {
        let interfaces = copy_all_interfaces().expect("copy_all_interfaces should succeed");
        assert!(!interfaces.is_empty(), "expected at least one interface");
    }

    #[cfg(target_os = "macos")]
    #[test]
    #[ignore = "macOS native smoke test"]
    fn smoke_read_bsd_names() {
        let interfaces = copy_all_interfaces().expect("copy_all_interfaces should succeed");
        let names: Vec<_> = interfaces
            .into_iter()
            .filter_map(|interface_ref| raw_get_bsd_name(interface_ref).ok().flatten())
            .collect();
        assert!(
            !names.is_empty(),
            "expected at least one BSD interface name"
        );
    }

    #[cfg(target_os = "macos")]
    #[test]
    #[ignore = "macOS native smoke test"]
    fn smoke_read_interface_metadata() {
        let interfaces = copy_all_interfaces().expect("copy_all_interfaces should succeed");
        let mut metadata_found = false;

        for interface_ref in interfaces {
            if let Some(metadata) =
                sc_interface_metadata(interface_ref).expect("metadata lookup should not error")
            {
                assert!(!metadata.id.is_empty());
                assert!(!metadata.display_name.is_empty());
                metadata_found = true;
                break;
            }
        }

        assert!(
            metadata_found,
            "expected at least one supported interface metadata record"
        );
    }

    #[cfg(target_os = "macos")]
    #[test]
    #[ignore = "macOS native smoke test"]
    fn smoke_read_live_data_for_first_supported_interface() {
        let reader = MacOsInterfaceReader::new();
        let interfaces = reader
            .list_interfaces()
            .expect("list_interfaces should succeed");
        let first_interface = interfaces
            .first()
            .expect("expected at least one supported interface");

        let live = read_live_interface_data(&first_interface.id)
            .expect("read_live_interface_data should succeed");
        assert!(live.mtu.is_some(), "expected MTU for supported interface");
    }

    #[cfg(target_os = "macos")]
    #[test]
    #[ignore = "macOS native smoke test"]
    fn smoke_probe_on_first_supported_interface() {
        let reader = MacOsInterfaceReader::new();
        let interfaces = reader
            .list_interfaces()
            .expect("list_interfaces should succeed");
        let first_interface = interfaces
            .first()
            .expect("expected at least one supported interface");

        let sample = reader
            .probe_connectivity(&first_interface.id, &ConnectivityProbeRequest::internet())
            .expect("probe_connectivity should not return an error");
        assert!(matches!(sample.id, crate::types::ProbeId::Internet));
    }
}
