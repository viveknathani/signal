import { invoke } from "@tauri-apps/api/core";
import { listen, type UnlistenFn } from "@tauri-apps/api/event";
import { useEffect, useEffectEvent, useState } from "react";
import "./App.css";
import type {
  AppState,
  ConnectivitySample,
  NetworkInterface,
  ThroughputSample,
} from "./types";

const APP_STATE_UPDATED_EVENT = "app://state-updated";
const THROUGHPUT_SAMPLE_EVENT = "app://throughput-sample";
const PROBE_ORDER = ["Gateway", "Dns", "Internet"] as const;
const GRAPH_WIDTH = 960;
const GRAPH_HEIGHT = 240;
const GRAPH_PADDING_LEFT = 62;
const GRAPH_PADDING_RIGHT = 18;
const GRAPH_PADDING_TOP = 18;
const GRAPH_PADDING_BOTTOM = 36;
const X_AXIS_TICK_MS = 2 * 60 * 1_000;

function formatRate(bytesPerSecond: number) {
  const kilobytesPerSecond = bytesPerSecond / 1_000;

  if (kilobytesPerSecond >= 1_000) {
    return formatDisplayValue(kilobytesPerSecond / 1_000, "MB/s", 1);
  }

  return formatDisplayValue(kilobytesPerSecond, "KB/s", 1);
}

function formatClock(timestampMs: number) {
  return new Date(timestampMs).toLocaleTimeString([], { hour12: false });
}

function formatHourMinute(timestampMs: number) {
  return new Date(timestampMs).toLocaleTimeString([], {
    hour12: false,
    hour: "2-digit",
    minute: "2-digit",
  });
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
  }
}

function lastItem<T>(items: T[]) {
  return items.length > 0 ? items[items.length - 1] : null;
}

function buildThroughputPath(
  samples: ThroughputSample[],
  accessor: (sample: ThroughputSample) => number,
  maxValue: number,
) {
  if (samples.length === 0) {
    return "";
  }

  const usableHeight = GRAPH_HEIGHT - GRAPH_PADDING_TOP - GRAPH_PADDING_BOTTOM;
  const xStart = GRAPH_PADDING_LEFT;
  const usablePlotWidth = GRAPH_WIDTH - GRAPH_PADDING_LEFT - GRAPH_PADDING_RIGHT;

  return samples
    .map((sample, index) => {
      const x =
        xStart +
        (samples.length === 1
          ? usablePlotWidth / 2
          : (index / (samples.length - 1)) * usablePlotWidth);
      const y =
        GRAPH_HEIGHT -
        GRAPH_PADDING_BOTTOM -
        (Math.max(accessor(sample), 0) / maxValue) * usableHeight;

      return `${index === 0 ? "M" : "L"} ${x.toFixed(2)} ${y.toFixed(2)}`;
    })
    .join(" ");
}

function sampleX(index: number, count: number) {
  const usableWidth = GRAPH_WIDTH - GRAPH_PADDING_LEFT - GRAPH_PADDING_RIGHT;

  if (count <= 1) {
    return GRAPH_PADDING_LEFT + usableWidth / 2;
  }

  return GRAPH_PADDING_LEFT + (index / (count - 1)) * usableWidth;
}

function sampleY(value: number, maxValue: number) {
  const usableHeight = GRAPH_HEIGHT - GRAPH_PADDING_TOP - GRAPH_PADDING_BOTTOM;
  return (
    GRAPH_HEIGHT -
    GRAPH_PADDING_BOTTOM -
    (Math.max(value, 0) / maxValue) * usableHeight
  );
}

function formatAxisRate(bytesPerSecond: number) {
  if (bytesPerSecond <= 0) {
    return "0";
  }

  const kilobytesPerSecond = bytesPerSecond / 1_000;
  if (kilobytesPerSecond >= 1_000) {
    return formatDisplayValue(kilobytesPerSecond / 1_000, "MB/s", 1);
  }

  return formatDisplayValue(kilobytesPerSecond, "KB/s", 0);
}

function formatDisplayValue(value: number, unit: "KB/s" | "MB/s", fractionDigits: number) {
  const fixed = value.toFixed(fractionDigits);
  const [whole] = fixed.split(".");

  if (whole.length > 5) {
    return `${whole.slice(0, 5)}... ${unit}`;
  }

  return `${fixed} ${unit}`;
}

function graphTickMarks(samples: ThroughputSample[]) {
  if (samples.length === 0) {
    return [];
  }

  const firstTimestamp = samples[0].timestamp_ms;
  const lastTimestamp = samples[samples.length - 1].timestamp_ms;
  if (lastTimestamp <= firstTimestamp) {
    return [{ timestampMs: firstTimestamp, x: sampleX(0, samples.length) }];
  }

  const firstTick = Math.ceil(firstTimestamp / X_AXIS_TICK_MS) * X_AXIS_TICK_MS;
  const ticks: Array<{ timestampMs: number; x: number }> = [];
  for (let tick = firstTick; tick <= lastTimestamp; tick += X_AXIS_TICK_MS) {
    const progress = (tick - firstTimestamp) / (lastTimestamp - firstTimestamp);
    const x =
      GRAPH_PADDING_LEFT +
      progress * (GRAPH_WIDTH - GRAPH_PADDING_LEFT - GRAPH_PADDING_RIGHT);
    ticks.push({ timestampMs: tick, x });
  }

  if (ticks.length === 0) {
    ticks.push({ timestampMs: firstTimestamp, x: sampleX(0, samples.length) });
  }

  return ticks;
}

function probeHistory(history: ConnectivitySample[], probeId: ConnectivitySample["id"]) {
  return history.filter((sample) => sample.id === probeId);
}

function selectInterfaceOptions(
  availableInterfaces: NetworkInterface[],
  selectedInterface: string | null,
) {
  return availableInterfaces.map((networkInterface) => ({
    ...networkInterface,
    selected: networkInterface.id === selectedInterface,
  }));
}

function latestProbe(samples: ConnectivitySample[], probeId: ConnectivitySample["id"]) {
  return [...samples].reverse().find((sample) => sample.id === probeId);
}

function connectivitySummary(
  interfaceName: string | null,
  throughput: ThroughputSample | null,
  history: ConnectivitySample[],
) {
  const gateway = latestProbe(history, "Gateway");
  const dns = latestProbe(history, "Dns");
  const internet = latestProbe(history, "Internet");
  const name = interfaceName ?? "Selected interface";
  const download = formatRate(throughput?.rx_bytes_per_sec ?? 0);
  const upload = formatRate(throughput?.tx_bytes_per_sec ?? 0);

  if (gateway?.status === "Healthy" && dns?.status === "Healthy" && internet?.status === "Healthy") {
    return `${name} is healthy. Download is ${download}, upload is ${upload}. Gateway, DNS, and internet are reachable.`;
  }

  if (gateway?.status === "Healthy" && dns?.status === "Failed") {
    return `${name} is up, but DNS is failing. Download is ${download}, upload is ${upload}. Gateway is reachable while DNS is not.`;
  }

  if (gateway?.status === "Healthy" && internet?.status === "Failed") {
    return `${name} is up, but internet reachability is failing. Download is ${download}, upload is ${upload}. Gateway and local link are present.`;
  }

  if (gateway?.status === "Failed") {
    return `${name} is selected, but the gateway is unreachable. Download is ${download}, upload is ${upload}.`;
  }

  return `${name} is being monitored. Download is ${download}, upload is ${upload}. Connectivity checks are still settling.`;
}

function ThroughputGraph({ samples }: { samples: ThroughputSample[] }) {
  const [hoveredIndex, setHoveredIndex] = useState<number | null>(null);

  if (samples.length === 0) {
    return (
      <div className="graph-empty">
        <span>No throughput samples yet.</span>
      </div>
    );
  }

  const maxValue = Math.max(
    1,
    ...samples.flatMap((sample) => [sample.rx_bytes_per_sec, sample.tx_bytes_per_sec]),
  );
  const hoveredSample = hoveredIndex == null ? null : samples[hoveredIndex];
  const downloadPath = buildThroughputPath(samples, (sample) => sample.rx_bytes_per_sec, maxValue);
  const uploadPath = buildThroughputPath(samples, (sample) => sample.tx_bytes_per_sec, maxValue);
  const hoverX = hoveredIndex == null ? null : sampleX(hoveredIndex, samples.length);
  const ticks = graphTickMarks(samples);

  return (
    <div className="graph-shell" onMouseLeave={() => setHoveredIndex(null)}>
      <svg
        className="throughput-graph"
        viewBox={`0 0 ${GRAPH_WIDTH} ${GRAPH_HEIGHT}`}
        preserveAspectRatio="none"
      >
        <line
          className="graph-axis"
          x1={GRAPH_PADDING_LEFT}
          x2={GRAPH_PADDING_LEFT}
          y1={GRAPH_PADDING_TOP}
          y2={GRAPH_HEIGHT - GRAPH_PADDING_BOTTOM}
        />
        <line
          className="graph-axis"
          x1={GRAPH_PADDING_LEFT}
          x2={GRAPH_WIDTH - GRAPH_PADDING_RIGHT}
          y1={GRAPH_HEIGHT - GRAPH_PADDING_BOTTOM}
          y2={GRAPH_HEIGHT - GRAPH_PADDING_BOTTOM}
        />
        <text className="graph-label graph-label-y" x={0} y={GRAPH_PADDING_TOP + 6}>
          {formatAxisRate(maxValue)}
        </text>
        <text className="graph-label graph-label-y" x={26} y={GRAPH_HEIGHT - GRAPH_PADDING_BOTTOM + 5}>
          0
        </text>
        <path className="graph-line graph-line-download" d={downloadPath} />
        <path className="graph-line graph-line-upload" d={uploadPath} />
        {ticks.map((tick) => (
          <g key={tick.timestampMs}>
            <line
              className="graph-tick"
              x1={tick.x}
              x2={tick.x}
              y1={GRAPH_HEIGHT - GRAPH_PADDING_BOTTOM}
              y2={GRAPH_HEIGHT - GRAPH_PADDING_BOTTOM + 6}
            />
            <text
              className="graph-label graph-label-x"
              x={tick.x}
              y={GRAPH_HEIGHT - 8}
              textAnchor="middle"
            >
              {formatHourMinute(tick.timestampMs)}
            </text>
          </g>
        ))}
        {hoverX != null ? (
          <line
            className="graph-hover-line"
            x1={hoverX}
            x2={hoverX}
            y1={GRAPH_PADDING_TOP}
            y2={GRAPH_HEIGHT - GRAPH_PADDING_BOTTOM}
          />
        ) : null}
        {samples.map((sample, index) => {
          const width =
            (GRAPH_WIDTH - GRAPH_PADDING_LEFT - GRAPH_PADDING_RIGHT) /
            Math.max(samples.length, 1);
          const x = sampleX(index, samples.length) - width / 2;

          return (
            <rect
              key={sample.timestamp_ms}
              className="graph-hitbox"
              x={x}
              y={0}
              width={Math.max(width, 8)}
              height={GRAPH_HEIGHT}
              onMouseEnter={() => setHoveredIndex(index)}
            />
          );
        })}
        {hoveredSample && hoverX != null ? (
          <>
            <circle
              className="graph-point graph-point-download"
              cx={hoverX}
              cy={sampleY(hoveredSample.rx_bytes_per_sec, maxValue)}
              r={4}
            />
            <circle
              className="graph-point graph-point-upload"
              cx={hoverX}
              cy={sampleY(hoveredSample.tx_bytes_per_sec, maxValue)}
              r={4}
            />
          </>
        ) : null}
      </svg>

      {hoveredSample && hoverX != null ? (
        <div
          className="graph-tooltip"
          style={{
            left: `clamp(12px, ${(hoverX / GRAPH_WIDTH) * 100}%, calc(100% - 224px))`,
          }}
        >
          <span>{formatClock(hoveredSample.timestamp_ms)}</span>
          <strong>↓ {formatRate(hoveredSample.rx_bytes_per_sec)}</strong>
          <strong>↑ {formatRate(hoveredSample.tx_bytes_per_sec)}</strong>
        </div>
      ) : null}
    </div>
  );
}

function ProbeStreakRow({
  label,
  samples,
}: {
  label: string;
  samples: ConnectivitySample[];
}) {
  const [hoveredIndex, setHoveredIndex] = useState<number | null>(null);
  const visibleSamples = samples.slice(-80);
  const hoveredSample = hoveredIndex == null ? null : visibleSamples[hoveredIndex];

  return (
    <div className="probe-row">
      <div className="probe-row-label">{label}</div>
      <div className="probe-row-track" onMouseLeave={() => setHoveredIndex(null)}>
        {visibleSamples.length === 0 ? <div className="probe-row-empty" /> : null}
        <div
          className="probe-row-streak"
          style={{
            gridTemplateColumns: `repeat(${Math.max(visibleSamples.length, 1)}, minmax(0, 1fr))`,
          }}
        >
          {visibleSamples.map((sample, index) => (
            <button
              key={`${sample.id}-${sample.timestamp_ms}-${index}`}
              className={`probe-cell probe-cell-${sample.status === "Healthy" ? "healthy" : sample.status === "Failed" ? "failed" : "unknown"}`}
              onMouseEnter={() => setHoveredIndex(index)}
              type="button"
            />
          ))}
        </div>

        {hoveredSample ? (
          <div
            className="probe-tooltip"
            style={{
              left: `clamp(10px, ${((hoveredIndex ?? 0) / Math.max(visibleSamples.length - 1, 1)) * 100}%, calc(100% - 260px))`,
            }}
          >
            <span>{formatClock(hoveredSample.timestamp_ms)}</span>
            <strong>{hoveredSample.status}</strong>
            <span>{formatLatency(hoveredSample)}</span>
            <span>{hoveredSample.detail ?? hoveredSample.error ?? "No extra info"}</span>
          </div>
        ) : null}
      </div>
    </div>
  );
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

  async function selectInterfaceById(interfaceId: string) {
    setError(null);

    try {
      await invoke("set_selected_interface", { interfaceId });
    } catch (cause) {
      setError(cause instanceof Error ? cause.message : "Failed to change interface");
    }
  }

  if (loading) {
    return (
      <main className="shell shell-center">
        <section className="dashboard dashboard-state">
          <strong>Bootstrapping runtime</strong>
          <span>Waiting for reducer, collectors, and live state.</span>
        </section>
      </main>
    );
  }

  if (error || !appState) {
    return (
      <main className="shell shell-center">
        <section className="dashboard dashboard-state">
          <strong>Runtime unavailable</strong>
          <span>{error ?? "No application state returned from Rust."}</span>
        </section>
      </main>
    );
  }

  const activeSample = appState.latest_interface_snapshot?.throughput ?? lastSample;
  const throughputSamples = appState.throughput_history;
  const interfaceOptions = selectInterfaceOptions(appState.available_interfaces, appState.selected_interface);
  const summary = connectivitySummary(
    appState.latest_interface_snapshot?.display_name ?? null,
    activeSample,
    appState.connectivity_history,
  );

  return (
    <main className="shell">
      <section className="dashboard">
        <header className="dashboard-header">
          <div className="dashboard-brand">SIGNAL</div>

          <label className="interface-select-shell" aria-label="Interface selector">
            <select
              className="interface-select"
              onChange={(event) => selectInterfaceById(event.target.value)}
              value={appState.selected_interface ?? ""}
            >
              {interfaceOptions.map((networkInterface) => (
                <option key={networkInterface.id} value={networkInterface.id}>
                  {networkInterface.display_name}
                </option>
              ))}
            </select>
          </label>
        </header>

        <section className="graph-section">
          <div className="graph-header">
            <div className="graph-legend">
              <div className="legend-item">
                <span className="legend-swatch legend-swatch-download" />
                <span>
                  download{" "}
                  <strong className="legend-value">
                    ({activeSample ? formatRate(activeSample.rx_bytes_per_sec) : "0.0 KB/s"})
                  </strong>
                </span>
              </div>
              <div className="legend-item">
                <span className="legend-swatch legend-swatch-upload" />
                <span>
                  upload{" "}
                  <strong className="legend-value">
                    ({activeSample ? formatRate(activeSample.tx_bytes_per_sec) : "0.0 KB/s"})
                  </strong>
                </span>
              </div>
            </div>
          </div>

          <ThroughputGraph samples={throughputSamples} />
        </section>

        <section className="probe-section">
          <div className="section-divider" />
          <div className="probe-list">
            {PROBE_ORDER.map((probeId) => (
              <ProbeStreakRow
                key={probeId}
                label={formatProbeLabel(probeId)}
                samples={probeHistory(appState.connectivity_history, probeId)}
              />
            ))}
          </div>
          <div className="connectivity-summary">{summary}</div>
        </section>
      </section>
    </main>
  );
}

export default App;
