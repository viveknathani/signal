import type { ConnectivitySample, ThroughputSample } from "./types";

export const PROBE_ORDER = ["Gateway", "Dns", "Internet"] as const;

export function formatRate(bytesPerSecond: number) {
  const kilobytesPerSecond = bytesPerSecond / 1_000;
  return kilobytesPerSecond >= 1_000
    ? formatDisplayValue(kilobytesPerSecond / 1_000, "MB/s", 1)
    : formatDisplayValue(kilobytesPerSecond, "KB/s", 1);
}

export function formatDisplayValue(value: number, unit: "KB/s" | "MB/s", fractionDigits: number) {
  const fixed = value.toFixed(fractionDigits);
  const [whole] = fixed.split(".");
  return whole.length > 5 ? `${whole.slice(0, 5)}... ${unit}` : `${fixed} ${unit}`;
}

export function formatProbeLabel(probeId: ConnectivitySample["id"]) {
  return probeId === "Dns" ? "DNS" : probeId;
}

export function latestProbe(samples: ConnectivitySample[], probeId: ConnectivitySample["id"]) {
  for (let index = samples.length - 1; index >= 0; index--) {
    if (samples[index].id === probeId) {
      return samples[index];
    }
  }
}

type Plot = { left: number; right: number; top: number; bottom: number };

export function sampleX(plot: Plot, index: number, count: number) {
  const progress = count <= 1 ? 0.5 : index / (count - 1);
  return plot.left + progress * (plot.right - plot.left);
}

export function sampleY(plot: Plot, value: number, maxValue: number) {
  return plot.bottom - (Math.max(value, 0) / maxValue) * (plot.bottom - plot.top);
}

export function maxThroughput(samples: ThroughputSample[]) {
  return samples.reduce(
    (max, sample) => Math.max(max, sample.rx_bytes_per_sec, sample.tx_bytes_per_sec),
    1,
  );
}

export function buildThroughputPath(
  plot: Plot,
  samples: ThroughputSample[],
  metric: "rx_bytes_per_sec" | "tx_bytes_per_sec",
  maxValue: number,
) {
  return samples
    .map((sample, index) => {
      const x = sampleX(plot, index, samples.length);
      const y = sampleY(plot, sample[metric], maxValue);
      return `${index === 0 ? "M" : "L"} ${x.toFixed(2)} ${y.toFixed(2)}`;
    })
    .join(" ");
}
