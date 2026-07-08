use crate::interface_reader::InterfaceCounters;
use crate::interface_reader::InterfaceReader;
use crate::types::AppEvent;
use crate::types::ThroughputSample;
use crate::AppState;
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::mpsc;
use tokio::sync::RwLock;

pub fn start_throughput_sampler(
    interface_reader: Arc<dyn InterfaceReader>,
    state: Arc<RwLock<AppState>>,
    sender: mpsc::Sender<AppEvent>,
) {
    tauri::async_runtime::spawn(async move {
        let mut previous_sample: Option<InterfaceCounters> = None;
        let mut previous_interface_id: Option<String> = None;

        loop {
            tokio::time::sleep(Duration::from_secs(1)).await;

            let selected_interface = {
                let state = state.read().await;
                state.selected_interface.clone()
            };

            let Some(interface_id) = selected_interface else {
                continue;
            };

            let current_sample = match interface_reader.read_interface_counters(&interface_id) {
                Ok(sample) => sample,
                Err(_) => {
                    previous_sample = None;
                    previous_interface_id = Some(interface_id);
                    continue;
                }
            };

            let sample = previous_sample
                .as_ref()
                .filter(|_| previous_interface_id.as_deref() == Some(interface_id.as_str()))
                .and_then(|previous| {
                    throughput_sample_from_counters(&interface_id, previous, &current_sample)
                });

            previous_interface_id = Some(interface_id.clone());
            previous_sample = Some(current_sample);

            let Some(sample) = sample else {
                continue;
            };

            if sender.send(AppEvent::Throughput(sample)).await.is_err() {
                break;
            }
        }
    });
}

fn throughput_sample_from_counters(
    interface_id: &str,
    previous: &InterfaceCounters,
    current: &InterfaceCounters,
) -> Option<ThroughputSample> {
    let elapsed_ms = current.timestamp_ms - previous.timestamp_ms;
    if elapsed_ms <= 0 {
        return None;
    }

    let elapsed_secs = elapsed_ms as f64 / 1_000.0;

    Some(ThroughputSample {
        interface_id: interface_id.to_string(),
        timestamp_ms: current.timestamp_ms,
        rx_bytes_per_sec: counter_rate(previous.rx_bytes, current.rx_bytes, elapsed_secs)?,
        tx_bytes_per_sec: counter_rate(previous.tx_bytes, current.tx_bytes, elapsed_secs)?,
        rx_packets_per_sec: counter_rate(previous.rx_packets, current.rx_packets, elapsed_secs)?,
        tx_packets_per_sec: counter_rate(previous.tx_packets, current.tx_packets, elapsed_secs)?,
        rx_errors_per_sec: counter_rate(previous.rx_errors, current.rx_errors, elapsed_secs)?,
        tx_errors_per_sec: counter_rate(previous.tx_errors, current.tx_errors, elapsed_secs)?,
    })
}

fn counter_rate(previous: u64, current: u64, elapsed_secs: f64) -> Option<f64> {
    let delta = current.checked_sub(previous)?;
    Some(delta as f64 / elapsed_secs)
}

#[cfg(test)]
mod tests {
    use super::throughput_sample_from_counters;
    use crate::interface_reader::InterfaceCounters;

    #[test]
    fn throughput_sample_uses_counter_deltas() {
        let previous = InterfaceCounters {
            timestamp_ms: 1_000,
            rx_bytes: 1_000,
            tx_bytes: 500,
            rx_packets: 100,
            tx_packets: 80,
            rx_errors: 4,
            tx_errors: 2,
        };
        let current = InterfaceCounters {
            timestamp_ms: 3_000,
            rx_bytes: 3_000,
            tx_bytes: 2_500,
            rx_packets: 140,
            tx_packets: 120,
            rx_errors: 6,
            tx_errors: 4,
        };

        let sample = throughput_sample_from_counters("en0", &previous, &current).unwrap();

        assert_eq!(sample.interface_id, "en0");
        assert_eq!(sample.timestamp_ms, 3_000);
        assert_eq!(sample.rx_bytes_per_sec, 1_000.0);
        assert_eq!(sample.tx_bytes_per_sec, 1_000.0);
        assert_eq!(sample.rx_packets_per_sec, 20.0);
        assert_eq!(sample.tx_packets_per_sec, 20.0);
        assert_eq!(sample.rx_errors_per_sec, 1.0);
        assert_eq!(sample.tx_errors_per_sec, 1.0);
    }

    #[test]
    fn sample_is_dropped_when_counters_go_backwards() {
        let previous = InterfaceCounters {
            timestamp_ms: 1_000,
            rx_bytes: 4_000,
            tx_bytes: 2_000,
            rx_packets: 100,
            tx_packets: 80,
            rx_errors: 4,
            tx_errors: 2,
        };
        let current = InterfaceCounters {
            timestamp_ms: 2_000,
            rx_bytes: 100,
            tx_bytes: 50,
            rx_packets: 10,
            tx_packets: 8,
            rx_errors: 0,
            tx_errors: 0,
        };

        assert!(throughput_sample_from_counters("en0", &previous, &current).is_none());
    }
}
