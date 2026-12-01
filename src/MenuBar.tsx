import { invoke } from "@tauri-apps/api/core";
import { useCallback, useEffect, useState } from "react";
import signalMark from "../src-tauri/icons/app-icon.svg";
import {
  buildThroughputPath,
  formatProbeLabel,
  formatRate,
  latestProbe,
  maxThroughput,
  PROBE_ORDER,
  sampleY,
} from "./signal";
import type { ConnectivitySample, ThroughputSample } from "./types";
import { useSignalState } from "./useSignalState";
import "./MenuBar.css";

const HISTORY_MS = 10 * 60 * 1_000;
const PROBE_MAX_AGE_MS = 30 * 1_000;
const RATE_MAX_AGE_MS = 5 * 1_000;
const PLOT = { left: 1, right: 301, top: 2, bottom: 87 };
type Action = "open" | "hide" | "dismiss" | "quit";

const ACTION_SHORTCUTS: Partial<Record<string, Action>> = { o: "open", h: "hide", q: "quit" };
const ICONS = {
  expand: "M11 3h6v6m0-6-8 8m6 0v5a1 1 0 0 1-1 1H4a1 1 0 0 1-1-1V6a1 1 0 0 1 1-1h5",
  open: "M6 4H4a2 2 0 0 0-2 2v9a2 2 0 0 0 2 2h12a2 2 0 0 0 2-2V6a2 2 0 0 0-2-2H6ZM2 8h16",
  hide: "M6 4H4a2 2 0 0 0-2 2v9a2 2 0 0 0 2 2h12a2 2 0 0 0 2-2V6a2 2 0 0 0-2-2H6Zm0 8h8",
  quit: "M10 2v7m4.5-4.5a7.5 7.5 0 1 1-9 0",
  healthy: "M18 10a8 8 0 1 1-16 0 8 8 0 0 1 16 0ZM6 10l2.5 2.5L14 7",
  failed: "M18 10a8 8 0 1 1-16 0 8 8 0 0 1 16 0ZM10 6v5m0 3v.1",
  unknown: "M18 10a8 8 0 1 1-16 0 8 8 0 0 1 16 0ZM10 6v4l2.5 1.5",
};

function Icon({ name }: { name: keyof typeof ICONS }) {
  return (
    <svg className="menu-bar-icon" viewBox="0 0 20 20" aria-hidden="true">
      <path d={ICONS[name]} />
    </svg>
  );
}

function Sparkline({ samples }: { samples: ThroughputSample[] }) {
  const max = maxThroughput(samples);
  const first = samples[0];

  return (
    <svg
      className="menu-bar-chart"
      viewBox="0 0 302 90"
      preserveAspectRatio="none"
      role="img"
      aria-label="Download and upload over the last ten minutes"
    >
      <line className="menu-bar-chart-baseline" x1={1} x2={301} y1={87} y2={87} />
      <path className="graph-line graph-line-download" d={buildThroughputPath(PLOT, samples, "rx_bytes_per_sec", max)} />
      <path className="graph-line graph-line-upload" d={buildThroughputPath(PLOT, samples, "tx_bytes_per_sec", max)} />
      {samples.length === 1 && (
        <>
          <circle className="menu-bar-download" cx={151} cy={sampleY(PLOT, first.rx_bytes_per_sec, max)} r={2} />
          <circle className="menu-bar-upload" cx={151} cy={sampleY(PLOT, first.tx_bytes_per_sec, max)} r={2} />
        </>
      )}
    </svg>
  );
}

function probeValue(probe: ConnectivitySample | undefined) {
  if (!probe || probe.status === "Unknown") return "—";
  if (probe.status === "Failed") return "Unreachable";
  if (probe.latency_ms != null) return `${probe.latency_ms.toFixed(1)} ms`;
  return probe.id === "Gateway" ? "Route check" : "Reachable";
}

export default function MenuBar() {
  const { appState, error } = useSignalState();
  const [actionError, setActionError] = useState(false);

  const runAction = useCallback((action: Action) => {
    setActionError(false);
    void invoke("menu_bar_action", { action }).catch((cause) => {
      console.error("Signal menu bar action failed", cause);
      setActionError(true);
    });
  }, []);

  useEffect(() => {
    function handleShortcut(event: KeyboardEvent) {
      if (event.repeat || event.altKey || event.ctrlKey || event.shiftKey) return;

      const action = event.key === "Escape"
        ? "dismiss"
        : event.metaKey ? ACTION_SHORTCUTS[event.key.toLowerCase()] : undefined;
      if (action) {
        event.preventDefault();
        runAction(action);
      }
    }

    window.addEventListener("keydown", handleShortcut);
    return () => window.removeEventListener("keydown", handleShortcut);
  }, [runAction]);

  const now = Date.now();
  const samples = appState?.throughput_history.filter((sample) =>
    sample.interface_id === appState.selected_interface && sample.timestamp_ms >= now - HISTORY_MS,
  ) ?? [];
  const latestSample = samples[samples.length - 1];
  const liveSample = latestSample && latestSample.timestamp_ms >= now - RATE_MAX_AGE_MS
    ? latestSample
    : undefined;

  const probes = PROBE_ORDER.map((id) => {
    const sample = latestProbe(appState?.connectivity_history ?? [], id);
    const probe = sample && sample.timestamp_ms >= now - PROBE_MAX_AGE_MS ? sample : undefined;
    return { id, probe, status: probe?.status ?? "Unknown" };
  });
  const failedProbe = probes.find(({ status }) => status === "Failed");
  const allHealthy = probes.every(({ status }) => status === "Healthy");
  let summary = "Checking connection…";
  let summaryStatus: "healthy" | "failed" | "unknown" = "unknown";

  if (actionError || error) {
    summary = actionError ? "Action unavailable" : "Monitoring unavailable";
    summaryStatus = "failed";
  } else if (appState && !appState.selected_interface) {
    summary = "No network interface";
  } else if (failedProbe) {
    summary = `${formatProbeLabel(failedProbe.id)} unreachable`;
    summaryStatus = "failed";
  } else if (allHealthy) {
    summary = "All good";
    summaryStatus = "healthy";
  }

  return (
    <main className="menu-bar-panel" aria-label="Signal menu bar">
      <section className="menu-bar-metrics" aria-label="Network activity">
        <header className="menu-bar-header">
          <div className="menu-bar-brand">
            <img src={signalMark} alt="" />
            <span>Signal</span>
          </div>
          <button
            type="button"
            className="menu-bar-expand"
            aria-label="Open Signal dashboard"
            title="Open Signal dashboard"
            onClick={() => runAction("open")}
          >
            <Icon name="expand" />
          </button>
        </header>

        <div className="menu-bar-traffic">
          <div className="menu-bar-rates">
            <span aria-label="Download rate">
              ↓ {liveSample ? formatRate(liveSample.rx_bytes_per_sec) : "—"}
            </span>
            <span aria-label="Upload rate">
              ↑ {liveSample ? formatRate(liveSample.tx_bytes_per_sec) : "—"}
            </span>
          </div>
          <Sparkline samples={samples} />
        </div>

        <dl className="menu-bar-probes">
          {probes.map(({ id, probe, status }) => (
            <div className="menu-bar-probe" key={id}>
              <dt><span className={`menu-bar-dot ${status.toLowerCase()}`} aria-hidden="true" />{formatProbeLabel(id)}</dt>
              <dd>{probeValue(probe)}</dd>
            </div>
          ))}
        </dl>
      </section>

      <div className={`menu-bar-summary ${summaryStatus}`} role="status">
        <Icon name={summaryStatus} />
        <span>{summary}</span>
      </div>

      <div className="menu-bar-actions">
        <button type="button" className="menu-bar-action" aria-keyshortcuts="Meta+O" onClick={() => runAction("open")}>
          <Icon name="open" />
          Open Signal
          <kbd>⌘O</kbd>
        </button>
        <button type="button" className="menu-bar-action" aria-keyshortcuts="Meta+H" onClick={() => runAction("hide")}>
          <Icon name="hide" />
          Hide Signal
          <kbd>⌘H</kbd>
        </button>
      </div>

      <footer className="menu-bar-actions">
        <button type="button" className="menu-bar-action" aria-keyshortcuts="Meta+Q" onClick={() => runAction("quit")}>
          <Icon name="quit" />
          Quit Signal
        </button>
      </footer>
    </main>
  );
}
