import type { Measurement } from "./api";

export type MetricKey =
  | "weight"
  | "bodyFatPercent"
  | "bodyWaterPercent"
  | "muscleMassPercent"
  | "bodyMassIndex"
  | "metabolicRate";

export interface Metric {
  key: MetricKey;
  label: string;
  /** Unit in text and tables. */
  unit: string;
  /** Unit in the round value badges. */
  shortUnit: string;
  digits: number;
  /** The original Soehnle app's color, used by the Nostalgia view. */
  nostalgiaColor: string;
}

// The modern colors are the CSS variables --metric-<key> in style.css (light and dark).
export const METRICS: Metric[] = [
  { key: "weight", label: "Gewicht", unit: "kg", shortUnit: "kg", digits: 1, nostalgiaColor: "#cd2129" },
  { key: "bodyFatPercent", label: "Fett", unit: "%", shortUnit: "%", digits: 1, nostalgiaColor: "#faa21e" },
  { key: "bodyWaterPercent", label: "Wasser", unit: "%", shortUnit: "%", digits: 1, nostalgiaColor: "#2395cb" },
  { key: "muscleMassPercent", label: "Muskel", unit: "%", shortUnit: "%", digits: 1, nostalgiaColor: "#a408a4" },
  { key: "bodyMassIndex", label: "BMI", unit: "", shortUnit: "", digits: 1, nostalgiaColor: "#76b525" },
  { key: "metabolicRate", label: "Kalorien", unit: "kcal/Tag", shortUnit: "kcal", digits: 0, nostalgiaColor: "#51a97e" },
];

export const metric = (key: MetricKey) => METRICS.find((m) => m.key === key)!;
export const metricColor = (key: MetricKey) => `var(--metric-${key})`;
export const valueOf = (m: Measurement, key: MetricKey) => m[key];

/** The values computed from the impedance; meaningless when a reading is `implausible`. */
export const BIA_KEYS: ReadonlySet<MetricKey> = new Set([
  "bodyFatPercent",
  "bodyWaterPercent",
  "muscleMassPercent",
  "metabolicRate",
]);

export const IMPLAUSIBLE_HINT =
  "Unplausibel, wahrscheinlich schlechter Kontakt zu den Elektroden (z. B. mit Socken gemessen). " +
  "Nicht im Diagramm; das Gewicht stimmt.";

/** The reading as the charts use it: without the body composition of an implausible reading. */
export function forChart(m: Measurement): Measurement {
  if (!m.implausible) return m;
  return { ...m, bodyFatPercent: null, bodyWaterPercent: null, muscleMassPercent: null, metabolicRate: null };
}
