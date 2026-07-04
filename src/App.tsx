import { invoke } from "@tauri-apps/api/core";
import { listen, type UnlistenFn } from "@tauri-apps/api/event";
import { useEffect, useEffectEvent, useState } from "react";
import "./App.css";
import type {
  AppState,
  ConnectivitySample,
  NetworkInterface,
  NetworkInterfaceSnapshot,
  ThroughputSample,
} from "./types";

const APP_STATE_UPDATED_EVENT = "app://state-updated";
const THROUGHPUT_SAMPLE_EVENT = "app://throughput-sample";
const PROBE_ORDER = ["Gateway", "Internet", "Dns", "Http"] as const;

function formatRate(bytesPerSecond: number) {
  const kilobytesPerSecond = bytesPerSecond / 1_000;

  if (kilobytesPerSecond >= 1_000) {
    return `${(kilobytesPerSecond / 1_000).toFixed(1)} MB/s`;
  }

  return `${kilobytesPerSecond.toFixed(1)} KB/s`;
}

function formatLatency(sample: ConnectivitySample | undefined) {
  if (!sample || sample.latency_ms == null) {
    if (!sample) {
      return "No probe yet";
    }

    if (sample.id === "Gateway") {
      return "Route check";
    }

    return "No latency";
  }

  return `${sample.latency_ms.toFixed(0)} ms`;
}

function formatProbeLabel(probeId: ConnectivitySample["id"]) {
  switch (probeId) {
    case "Gateway":
      return "Gateway";
    case "Internet":
      return "Internet";
    case "Dns":
      return "DNS";
    case "Http":
      return "HTTP";
  }
}

function formatWifiValue(value: string | null | undefined) {
  return value && value.trim().length > 0 ? value : "Unavailable";
}

function latestProbeById(
  snapshot: NetworkInterfaceSnapshot | null,
  history: ConnectivitySample[],
  probeId: ConnectivitySample["id"],
) {
  const snapshotProbe = [...(snapshot?.probes ?? [])]
    .reverse()
    .find((sample) => sample.id === probeId);

  if (snapshotProbe) {
    return snapshotProbe;
  }

  return [...history].reverse().find((sample) => sample.id === probeId);
}

function lastItem<T>(items: T[]) {
  return items.length > 0 ? items[items.length - 1] : null;
}

function App() {
  const [appState, setAppState] = useState<AppState | null>(null);
  const [lastSample, setLastSample] = useState<ThroughputSample | null>(null);
  const [loading, setLoading] = useState(true);
  const [error, setError] = useState<string | null>(null);

  const handleAppState = useEffectEvent((nextState: AppState) => {
    setAppState(nextState);
    setLastSample(lastItem(nextState.throughput_history));
  });

  useEffect(() => {
    let mounted = true;
    let unlistenState: UnlistenFn | null = null;
    let unlistenThroughput: UnlistenFn | null = null;

    async function bootstrap() {
      try {
        const initialState = await invoke<AppState>("get_initial_state");
        if (!mounted) {
          return;
        }

        handleAppState(initialState);
        setLoading(false);

        unlistenState = await listen<AppState>(APP_STATE_UPDATED_EVENT, (event) => {
          handleAppState(event.payload);
        });

        unlistenThroughput = await listen<ThroughputSample>(
          THROUGHPUT_SAMPLE_EVENT,
          (event) => {
            setLastSample(event.payload);
          },
        );
      } catch (cause) {
        if (!mounted) {
          return;
        }

        setError(cause instanceof Error ? cause.message : "Failed to load Signal runtime");
        setLoading(false);
      }
    }

    bootstrap();

    return () => {
      mounted = false;
      void unlistenState?.();
      void unlistenThroughput?.();
    };
  }, [handleAppState]);

  async function selectInterface(networkInterface: NetworkInterface) {
    setError(null);

    try {
      await invoke("set_selected_interface", { interfaceId: networkInterface.id });
    } catch (cause) {
      setError(cause instanceof Error ? cause.message : "Failed to change interface");
    }
  }

  if (loading) {
    return (
      <main className="shell">
        <section className="panel hero">
          <p className="eyebrow">Signal</p>
          <h1>Bootstrapping runtime</h1>
          <p className="muted">Waiting for the reducer, collectors and event stream.</p>
        </section>
      </main>
    );
  }

  if (error || !appState) {
    return (
      <main className="shell">
        <section className="panel hero">
          <p className="eyebrow">Signal</p>
          <h1>Runtime unavailable</h1>
          <p className="muted">{error ?? "No application state returned from Rust."}</p>
        </section>
      </main>
    );
  }

  const activeSample = appState.latest_interface_snapshot?.throughput ?? lastSample;
  const latestProbes = PROBE_ORDER.map((probeId) =>
    latestProbeById(appState.latest_interface_snapshot, appState.connectivity_history, probeId),
  );
  const wifi = appState.latest_interface_snapshot?.wifi;

  return (
    <main className="shell">
      <section className="panel hero">
        <div>
          <p className="eyebrow">Signal</p>
          <h1>Single-writer network runtime</h1>
          <p className="muted">
            React is rendering AppState snapshots and live reducer events from the Tauri runtime.
          </p>
        </div>

        <div className="pulse-card">
          <span>Reducer stream</span>
          <strong>{appState.throughput_history.length} samples buffered</strong>
        </div>
      </section>

      <section className="grid">
        <article className="panel">
          <div className="panel-header">
            <h2>Interfaces</h2>
            <span>{appState.available_interfaces.length} detected</span>
          </div>

          <div className="interface-list">
            {appState.available_interfaces.map((networkInterface) => {
              const selected = appState.selected_interface === networkInterface.id;

              return (
                <button
                  key={networkInterface.id}
                  className={`interface-card${selected ? " selected" : ""}`}
                  onClick={() => selectInterface(networkInterface)}
                  type="button"
                >
                  <span>{networkInterface.display_name}</span>
                  <strong>{networkInterface.id}</strong>
                </button>
              );
            })}
          </div>
        </article>

        <article className="panel">
          <div className="panel-header">
            <h2>Live throughput</h2>
            <span>{activeSample ? "streaming" : "idle"}</span>
          </div>

          <div className="metric-grid">
            <div className="metric">
              <span>Download</span>
              <strong>
                {activeSample ? formatRate(activeSample.rx_bytes_per_sec) : "Waiting"}
              </strong>
            </div>
            <div className="metric">
              <span>Upload</span>
              <strong>
                {activeSample ? formatRate(activeSample.tx_bytes_per_sec) : "Waiting"}
              </strong>
            </div>
            <div className="metric">
              <span>Packets</span>
              <strong>
                {activeSample
                  ? `${activeSample.rx_packets_per_sec.toFixed(0)} rx / ${activeSample.tx_packets_per_sec.toFixed(0)} tx`
                  : "Waiting"}
              </strong>
            </div>
            <div className="metric">
              <span>Timestamp</span>
              <strong>
                {activeSample
                  ? new Date(activeSample.timestamp_ms).toLocaleTimeString()
                  : "Waiting"}
              </strong>
            </div>
          </div>
        </article>

        <article className="panel">
          <div className="panel-header">
            <h2>Connectivity</h2>
            <span>{latestProbes.filter(Boolean).length} probes tracked</span>
          </div>

          <div className="probe-grid">
            {PROBE_ORDER.map((probeId, index) => {
              const sample = latestProbes[index];

              return (
                <div className="metric" key={probeId}>
                  <span>{formatProbeLabel(probeId)}</span>
                  <strong>{sample?.status ?? "Unknown"}</strong>
                  <span>{formatLatency(sample)}</span>
                  <span>
                    {sample?.detail ??
                      sample?.error ??
                      appState.selected_interface ??
                      "No interface selected"}
                  </span>
                </div>
              );
            })}
          </div>
        </article>

        {wifi ? (
          <article className="panel">
            <div className="panel-header">
              <h2>Wi-Fi</h2>
              <span>{appState.latest_interface_snapshot?.display_name ?? "Wireless"}</span>
            </div>

            <div className="metric-grid">
              <div className="metric">
                <span>SSID</span>
                <strong>{formatWifiValue(wifi.ssid)}</strong>
              </div>
              <div className="metric">
                <span>TX rate</span>
                <strong>
                  {wifi.tx_rate_mbps != null
                    ? `${wifi.tx_rate_mbps.toFixed(0)} Mbps`
                    : "Unavailable"}
                </strong>
              </div>
              <div className="metric">
                <span>Security</span>
                <strong>{formatWifiValue(wifi.security)}</strong>
              </div>
              <div className="metric">
                <span>Standard</span>
                <strong>{formatWifiValue(wifi.standard)}</strong>
              </div>
            </div>
          </article>
        ) : null}
      </section>
    </main>
  );
}

export default App;
