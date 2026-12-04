// A single-series time chart in plain SVG: line, optional reference line (target weight),
// crosshair and tooltip on hover/touch. One series, so no legend: the title names it.

import { useLayoutEffect, useMemo, useRef, useState } from "react";
import { formatDateTime, formatNumber } from "./format";

export interface Point {
  t: number; // ms since epoch
  v: number;
}

interface Props {
  points: Point[];
  unit: string;
  digits: number;
  /** Shown as a labelled hairline, e.g. the target weight. */
  reference?: { value: number; label: string };
  /** The x range; defaults to the points' extent. */
  from?: number;
  to?: number;
}

const HEIGHT = 260;
const MARGIN = { top: 12, right: 16, bottom: 28, left: 44 };
const DAY = 86_400_000;
/** A longer pause between readings breaks the line instead of bridging it. */
const GAP = 45 * DAY;

export function Chart({ points, unit, digits, reference, from, to }: Props) {
  const containerRef = useRef<HTMLDivElement>(null);
  const [width, setWidth] = useState(600);
  const [hover, setHover] = useState<number | null>(null);

  // The empty state renders a different element, so observe again when it changes.
  const empty = points.length === 0;
  useLayoutEffect(() => {
    const element = containerRef.current;
    if (!element) return;
    const observer = new ResizeObserver(([entry]) => setWidth(entry.contentRect.width));
    observer.observe(element);
    return () => observer.disconnect();
  }, [empty]);

  const geometry = useMemo(() => {
    if (points.length === 0) return null;
    const x0 = from ?? Math.min(...points.map((p) => p.t));
    const x1 = Math.max(to ?? Math.max(...points.map((p) => p.t)), x0 + DAY);
    const values = points.map((p) => p.v);
    if (reference) values.push(reference.value);
    const yTicks = niceTicks(Math.min(...values), Math.max(...values), 5);
    const y0 = yTicks[0];
    const y1 = yTicks[yTicks.length - 1];
    const plotWidth = Math.max(width - MARGIN.left - MARGIN.right, 10);
    const plotHeight = HEIGHT - MARGIN.top - MARGIN.bottom;
    const sx = (t: number) => MARGIN.left + ((t - x0) / (x1 - x0)) * plotWidth;
    const sy = (v: number) => MARGIN.top + (1 - (v - y0) / (y1 - y0 || 1)) * plotHeight;
    const xTicks = timeTicks(x0, x1, Math.max(2, Math.floor(plotWidth / 80)));
    return { sx, sy, yTicks, xTicks, plotWidth, plotHeight };
  }, [points, reference, from, to, width]);

  if (empty) {
    return (
      <div ref={containerRef} className="chart chart-empty">
        Keine Messungen in diesem Zeitraum.
      </div>
    );
  }

  const { sx, sy, yTicks, xTicks, plotWidth, plotHeight } = geometry!;
  const breaks = (i: number) => i === 0 || points[i].t - points[i - 1].t > GAP;
  const path = points
    .map((p, i) => `${breaks(i) ? "M" : "L"}${sx(p.t).toFixed(1)},${sy(p.v).toFixed(1)}`)
    .join("");
  const showDots = plotWidth / points.length > 12;
  // Without dots, a reading between two gaps would be invisible.
  const isolated = points.filter((_, i) => breaks(i) && (i === points.length - 1 || breaks(i + 1)));
  const hovered = hover === null ? null : points[hover];

  // Nearest point by time; the whole plot is the hit target.
  const pick = (clientX: number) => {
    const box = containerRef.current!.getBoundingClientRect();
    const x = clientX - box.left;
    let best = 0;
    for (let i = 1; i < points.length; i++) {
      if (Math.abs(sx(points[i].t) - x) < Math.abs(sx(points[best].t) - x)) best = i;
    }
    setHover(best);
  };

  return (
    <div ref={containerRef} className="chart">
      <svg
        width={width}
        height={HEIGHT}
        role="img"
        aria-label="Verlauf; die Werte stehen auch in der Tabelle darunter"
        onPointerMove={(e) => pick(e.clientX)}
        onPointerDown={(e) => pick(e.clientX)}
        onPointerLeave={() => setHover(null)}
      >
        {yTicks.map((v) => (
          <g key={v}>
            <line className="grid" x1={MARGIN.left} x2={MARGIN.left + plotWidth} y1={sy(v)} y2={sy(v)} />
            <text className="tick" x={MARGIN.left - 6} y={sy(v)} textAnchor="end" dominantBaseline="middle">
              {formatNumber(v, Number.isInteger(v) ? 0 : 1)}
            </text>
          </g>
        ))}
        {xTicks.map(({ t, label }) => (
          <text key={t} className="tick" x={sx(t)} y={MARGIN.top + plotHeight + 18} textAnchor="middle">
            {label}
          </text>
        ))}
        {reference && (
          <g>
            <line
              className="reference"
              x1={MARGIN.left}
              x2={MARGIN.left + plotWidth}
              y1={sy(reference.value)}
              y2={sy(reference.value)}
            />
            <text className="reference-label" x={MARGIN.left + plotWidth} y={sy(reference.value) - 5} textAnchor="end">
              {reference.label}
            </text>
          </g>
        )}
        <path className="series-line" d={path} />
        {(showDots ? points : isolated).map((p) => (
          <circle key={p.t} className="series-dot" cx={sx(p.t)} cy={sy(p.v)} r={4} />
        ))}
        {hovered && (
          <g>
            <line className="crosshair" x1={sx(hovered.t)} x2={sx(hovered.t)} y1={MARGIN.top} y2={MARGIN.top + plotHeight} />
            <circle className="series-dot hovered" cx={sx(hovered.t)} cy={sy(hovered.v)} r={5} />
          </g>
        )}
      </svg>
      {hovered && (
        <div
          className="tooltip"
          style={{
            left: Math.min(Math.max(sx(hovered.t), 70), width - 70),
            // Above the point, or below it when there is no room above.
            top: sy(hovered.v) > 70 ? sy(hovered.v) - 66 : sy(hovered.v) + 14,
          }}
        >
          <strong>
            {formatNumber(hovered.v, digits)} {unit}
          </strong>
          <span>{formatDateTime(hovered.t)}</span>
        </div>
      )}
    </div>
  );
}

/** Round tick values covering [min, max]. */
function niceTicks(min: number, max: number, count: number): number[] {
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
function timeTicks(x0: number, x1: number, max: number): { t: number; label: string }[] {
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
