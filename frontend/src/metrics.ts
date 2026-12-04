import type { Measurement } from "./api";

export interface Metric {
  key: "weight" | "bodyFatPercent" | "bodyWaterPercent" | "muscleMassPercent" | "bodyMassIndex" | "metabolicRate";
  label: string;
  unit: string;
  digits: number;
}

export const METRICS: Metric[] = [
  { key: "weight", label: "Gewicht", unit: "kg", digits: 1 },
  { key: "bodyFatPercent", label: "Fett", unit: "%", digits: 1 },
  { key: "bodyWaterPercent", label: "Wasser", unit: "%", digits: 1 },
  { key: "muscleMassPercent", label: "Muskel", unit: "%", digits: 1 },
  { key: "bodyMassIndex", label: "BMI", unit: "", digits: 1 },
  { key: "metabolicRate", label: "kcal", unit: "kcal/Tag", digits: 0 },
];

export const valueOf = (m: Measurement, metric: Metric) => m[metric.key];
