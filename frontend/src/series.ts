// Turning readings into chart rows: one row per reading, per calendar period (mean),
// or per equal time bucket the way the old Kotlin frontend did it.

import type { Measurement } from "./api";
import { formatDate, formatDateTime } from "./format";
import { METRICS, type MetricKey } from "./metrics";

export type Values = Record<MetricKey, number | null>;

export interface Row {
  /** Where the row sits on the time axis (ms). */
  t: number;
  values: Values;
  /** Number of readings behind the row. */
  n: number;
  /** Tooltip heading. */
  label: string;
}

export type Aggregation = "none" | "day" | "week" | "month";

export const AGGREGATION_LABEL: Record<Aggregation, string> = {
  none: "einzelne Messungen",
  day: "Tagesmittel",
  week: "Wochenmittel",
  month: "Monatsmittel",
};

const DAY = 86_400_000;

/** Typical distance between two rows, for deciding when a pause breaks the line. */
export const AGGREGATION_SPAN: Record<Aggregation, number> = {
  none: DAY,
  day: DAY,
  week: 7 * DAY,
  month: 31 * DAY,
};

const timestamp = (m: Measurement) => Date.parse(m.timestamp);

function mean(group: Measurement[], round = false): Values {
  const values = {} as Values;
  for (const { key } of METRICS) {
    const present = group.map((m) => m[key]).filter((v): v is number => v !== null);
    const avg = present.length ? present.reduce((a, b) => a + b, 0) / present.length : null;
    values[key] = avg !== null && round ? Math.round(avg * 10) / 10 : avg;
  }
  return values;
}

export function single(m: Measurement): Row {
  return { t: timestamp(m), values: mean([m]), n: 1, label: formatDateTime(m.timestamp) };
}

const monthFormat = new Intl.DateTimeFormat("de-DE", { month: "long", year: "numeric" });
const shortDate = new Intl.DateTimeFormat("de-DE", { day: "numeric", month: "numeric" });

/** Start of the local calendar period containing `t`. */
function periodStart(t: number, aggregation: Exclude<Aggregation, "none">): Date {
  const d = new Date(t);
  if (aggregation === "month") return new Date(d.getFullYear(), d.getMonth(), 1);
  const day = new Date(d.getFullYear(), d.getMonth(), d.getDate());
  if (aggregation === "week") day.setDate(day.getDate() - ((day.getDay() + 6) % 7)); // Monday
  return day;
}

function periodLabel(start: Date, aggregation: Exclude<Aggregation, "none">): string {
  if (aggregation === "day") return formatDate(start);
  if (aggregation === "month") return monthFormat.format(start);
  const end = new Date(start.getFullYear(), start.getMonth(), start.getDate() + 6);
  return `${shortDate.format(start)}–${formatDate(end)}`;
}

/** Readings (oldest first) as rows: each reading, or the mean per day, week or month. */
export function aggregate(measurements: Measurement[], aggregation: Aggregation): Row[] {
  if (aggregation === "none") return measurements.map(single);
  const rows: Row[] = [];
  let group: Measurement[] = [];
  let groupStart = 0;
  const flush = () => {
    if (!group.length) return;
    const start = new Date(groupStart);
    rows.push({
      // The mean time of the readings, so a half-finished week sits where its data is.
      t: group.reduce((sum, m) => sum + timestamp(m), 0) / group.length,
      values: mean(group),
      n: group.length,
      label: `${AGGREGATION_LABEL[aggregation]} ${periodLabel(start, aggregation)}`,
    });
  };
  for (const m of measurements) {
    const start = periodStart(timestamp(m), aggregation).getTime();
    if (start !== groupStart) {
      flush();
      group = [];
      groupStart = start;
    }
    group.push(m);
  }
  flush();
  return rows;
}

/**
 * The old frontend's `downsampleSimple`: `count` equally spaced points from the first to the
 * last reading, each the mean of the readings within half a step, rounded to one digit.
 * The original lost its place in time after an empty bucket; this skips empty buckets instead.
 */
export function nostalgiaBuckets(measurements: Measurement[], count: number): Row[] {
  if (measurements.length <= count) {
    return measurements.map((m) => ({ ...single(m), values: mean([m], true), label: formatDate(m.timestamp) }));
  }
  const start = timestamp(measurements[0]);
  const end = timestamp(measurements[measurements.length - 1]);
  const step = (end - start) / (count - 1);
  const buckets: Measurement[][] = Array.from({ length: count }, () => []);
  for (const m of measurements) {
    buckets[Math.min(count - 1, Math.round((timestamp(m) - start) / step))].push(m);
  }
  return buckets.flatMap((group, i) => {
    if (!group.length) return [];
    const t = start + i * step;
    return [{ t, values: mean(group, true), n: group.length, label: formatDate(t) }];
  });
}
