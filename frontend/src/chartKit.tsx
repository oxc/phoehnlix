// Helpers shared by the charts: width tracking, nice axis ticks, nearest-row lookup.

import { useLayoutEffect, useRef, useState } from "react";

export const DAY = 86_400_000;
/** A longer pause between readings breaks a line instead of bridging it. */
export const GAP = 45 * DAY;

/** Tracks the width of the returned ref's element. */
export function useWidth() {
  const ref = useRef<HTMLDivElement>(null);
  const [width, setWidth] = useState(600);
  useLayoutEffect(() => {
    const element = ref.current;
    if (!element) return;
    setWidth(element.getBoundingClientRect().width);
    const observer = new ResizeObserver(([entry]) => setWidth(entry.contentRect.width));
    observer.observe(element);
    return () => observer.disconnect();
  }, []);
  return [ref, width] as const;
}

/** Index of the time closest to `t` in an ascending list. */
export function nearest(times: number[], t: number): number {
  let lo = 0;
  let hi = times.length - 1;
  while (hi - lo > 1) {
    const mid = (lo + hi) >> 1;
    if (times[mid] < t) lo = mid;
    else hi = mid;
  }
  return Math.abs(times[hi] - t) < Math.abs(times[lo] - t) ? hi : lo;
}

/** Round tick values covering [min, max]. */
export function niceTicks(min: number, max: number, count: number): number[] {
  if (min === max) {
    min -= 1;
    max += 1;
  }
  const rough = (max - min) / count;
  const magnitude = 10 ** Math.floor(Math.log10(rough));
  const step = [1, 2, 2.5, 5, 10].map((f) => f * magnitude).find((s) => s >= rough)!;
  const ticks = [];
  for (let v = Math.floor(min / step) * step; v <= max + step * 1e-9; v += step) {
    ticks.push(Math.round(v * 1e6) / 1e6);
  }
  if (ticks[ticks.length - 1] < max) ticks.push(ticks[ticks.length - 1] + step);
  return ticks;
}

/** Ticks at day, week, month or year boundaries, at most `max` of them. */
export function timeTicks(x0: number, x1: number, max: number): { t: number; label: string }[] {
  const span = x1 - x0;
  const day = new Intl.DateTimeFormat("de-DE", { day: "numeric", month: "numeric" });
  const month = new Intl.DateTimeFormat("de-DE", { month: "short", year: "2-digit" });
  const year = new Intl.DateTimeFormat("de-DE", { year: "numeric" });
  const candidates: { t: number; label: string }[] = [];
  const start = new Date(x0);
  if (span <= 120 * DAY) {
    const steps = [1, 2, 7, 14, 28];
    const stepDays = steps.find((s) => span / (s * DAY) <= max) ?? 28;
    const d = new Date(start.getFullYear(), start.getMonth(), start.getDate() + 1);
    if (stepDays >= 7) d.setDate(d.getDate() + ((8 - d.getDay()) % 7)); // Mondays
    for (; d.getTime() <= x1; d.setDate(d.getDate() + stepDays)) {
      candidates.push({ t: d.getTime(), label: day.format(d) });
    }
  } else if (span <= 3 * 365 * DAY) {
    const steps = [1, 2, 3, 6, 12];
    const stepMonths = steps.find((s) => span / (s * 30.4 * DAY) <= max) ?? 12;
    const d = new Date(start.getFullYear(), start.getMonth() + 1, 1);
    while (d.getMonth() % stepMonths !== 0) d.setMonth(d.getMonth() + 1);
    for (; d.getTime() <= x1; d.setMonth(d.getMonth() + stepMonths)) {
      candidates.push({ t: d.getTime(), label: month.format(d) });
    }
  } else {
    const stepYears = Math.max(1, Math.ceil(span / (365 * DAY) / max));
    for (let y = start.getFullYear() + 1; new Date(y, 0, 1).getTime() <= x1; y += stepYears) {
      candidates.push({ t: new Date(y, 0, 1).getTime(), label: year.format(new Date(y, 0, 1)) });
    }
  }
  return candidates;
}
