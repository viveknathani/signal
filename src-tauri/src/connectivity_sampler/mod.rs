use crate::interface_reader::ConnectivityProbeRequest;
use crate::interface_reader::InterfaceReader;
use crate::types::AppEvent;
use crate::types::ConnectivitySample;
use crate::types::ProbeStatus;
use crate::AppState;
use std::sync::Arc;
use std::time::Duration;
use std::time::SystemTime;
use std::time::UNIX_EPOCH;
use tokio::sync::mpsc;
use tokio::sync::RwLock;

pub fn start_connectivity_sampler(
    interface_reader: Arc<dyn InterfaceReader>,
    state: Arc<RwLock<AppState>>,
    sender: mpsc::Sender<AppEvent>,
) {
    tauri::async_runtime::spawn(async move {
        let requests = ConnectivityProbeRequest::all();

        loop {
            tokio::time::sleep(Duration::from_secs(5)).await;

            let selected_interface = {
                let state = state.read().await;
                state.selected_interface.clone()
            };

            let Some(interface_id) = selected_interface else {
                continue;
            };

            for request in &requests {
                let sample = sample_from_probe_result(
                    interface_reader.probe_connectivity(&interface_id, request),
                    request,
                );

                let event = AppEvent::Connectivity {
                    interface_id: interface_id.clone(),
                    sample,
                };
                if sender.send(event).await.is_err() {
                    return;
                }
            }
        }
    });
}

fn sample_from_probe_result(
    result: Result<ConnectivitySample, crate::interface_reader::InterfaceReaderError>,
    request: &ConnectivityProbeRequest,
) -> ConnectivitySample {
    match result {
        Ok(sample) => sample,
        Err(err) => ConnectivitySample {
            id: request.id.clone(),
            timestamp_ms: timestamp_ms(),
            status: ProbeStatus::Failed,
            latency_ms: None,
            error: Some(err.to_string()),
            detail: None,
        },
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
    use super::sample_from_probe_result;
    use super::ConnectivityProbeRequest;
    use super::ProbeStatus;
    use crate::interface_reader::InterfaceReaderError;
    use crate::types::ConnectivitySample;
    use crate::types::ProbeId;

    #[test]
    fn successful_probe_result_is_forwarded_unchanged() {
        let request = ConnectivityProbeRequest::internet();
        let sample = ConnectivitySample {
            id: ProbeId::Internet,
            timestamp_ms: 1_234,
            status: ProbeStatus::Healthy,
            latency_ms: Some(14.0),
            error: None,
            detail: Some("captive.apple.com:80".to_string()),
        };

        let forwarded = sample_from_probe_result(Ok(sample.clone()), &request);

        assert!(matches!(forwarded.id, ProbeId::Internet));
        assert_eq!(forwarded.timestamp_ms, 1_234);
        assert!(matches!(forwarded.status, ProbeStatus::Healthy));
        assert_eq!(forwarded.latency_ms, Some(14.0));
        assert_eq!(forwarded.error, None);
        assert_eq!(forwarded.detail, Some("captive.apple.com:80".to_string()));
    }

    #[test]
    fn failed_probe_result_becomes_failed_sample() {
        let request = ConnectivityProbeRequest::internet();

        let sample = sample_from_probe_result(
            Err(InterfaceReaderError::SystemCall("boom".to_string())),
            &request,
        );

        assert!(matches!(sample.id, ProbeId::Internet));
        assert!(matches!(sample.status, ProbeStatus::Failed));
        assert_eq!(sample.latency_ms, None);
        assert_eq!(sample.error, Some("system call failed: boom".to_string()));
        assert_eq!(sample.detail, None);
        assert!(sample.timestamp_ms > 0);
    }

    #[test]
    fn all_probe_requests_cover_every_probe_kind() {
        let requests = ConnectivityProbeRequest::all();

        assert_eq!(requests.len(), 3);
        assert!(matches!(requests[0].id, ProbeId::Gateway));
        assert!(matches!(requests[1].id, ProbeId::Dns));
        assert!(matches!(requests[2].id, ProbeId::Internet));
    }
}
