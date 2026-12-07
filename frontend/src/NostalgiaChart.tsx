// The old Kotlin frontend's chart, itself modelled on the Soehnle app: every value in one
// plot with axes for kg (left), % and kcal (right), Chart.js 2 splines through a few bucket
// means, the Soehnle colors on gray. Kept for nostalgia; read values off the tooltip, since
// lines on different axes cannot be compared by position.

import { useMemo, useState } from "react";
import { DAY, nearest, niceTicks, timeTicks, useSpanGestures, useWidth } from "./chartKit";
import { chartjsSplinePath, type Pt } from "./curves";
import { formatNumber } from "./format";
import { METRICS, type MetricKey } from "./metrics";
import type { Row } from "./series";

type AxisId = "weight" | "percent" | "calories";

const axisOf = (key: MetricKey): AxisId =>
  key === "weight" ? "weight" : key === "metabolicRate" ? "calories" : "percent";

const AXIS_LABEL: Record<AxisId, string> = { weight: "kg", percent: "%", calories: "kcal" };
/** The old chart's minimum span of the kg axis. */
const MIN_WEIGHT_RANGE = 4.5;
const HEIGHT = 320;
const PAD = { top: 30, bottom: 30, side: 8 };
const AXIS_WIDTH = 40;

interface Props {
  rows: Row[];
  visible: Set<MetricKey>;
  to?: number;
  targetWeight: number | null;
  /** Called with a span picked on the chart (dragged over, pinched, Ctrl + wheel). */
  onSpan?: (from: number, to: number) => void;
}

export function NostalgiaChart({ rows, visible, to, targetWeight, onSpan }: Props) {
  const [containerRef, width] = useWidth();
  const [hover, setHover] = useState<number | null>(null);
  const shown = METRICS.filter((m) => visible.has(m.key) && rows.some((r) => r.values[m.key] !== null));

  const layout = useMemo(() => {
    if (rows.length === 0) return null;
    const axes = (["weight", "percent", "calories"] as AxisId[]).filter((id) => shown.some((m) => axisOf(m.key) === id));
    const left = PAD.side + (axes.includes("weight") ? AXIS_WIDTH : 0);
    const rightAxes = axes.filter((id) => id !== "weight");
    const right = width - PAD.side - rightAxes.length * AXIS_WIDTH;
    const top = PAD.top;
    const bottom = HEIGHT - PAD.bottom;
    const times = rows.map((r) => r.t);
    const x0 = times[0];
    const x1 = Math.max(to ?? times[times.length - 1], x0 + DAY);
    const sx = (t: number) => left + ((t - x0) / (x1 - x0)) * (right - left);

    const scales = {} as Record<AxisId, { ticks: number[]; sy: (v: number) => number }>;
    for (const id of axes) {
      const values = rows.flatMap((r) =>
        shown.filter((m) => axisOf(m.key) === id).flatMap((m) => (r.values[m.key] === null ? [] : [r.values[m.key]!])),
      );
      let lo = Math.min(...values);
      let hi = Math.max(...values);
      if (id === "weight") {
        if (targetWeight !== null) {
          lo = Math.min(lo, targetWeight);
          hi = Math.max(hi, targetWeight);
        }
        if (hi - lo < MIN_WEIGHT_RANGE) {
          const all = targetWeight === null ? values : [...values, targetWeight];
          const avg = all.reduce((a, b) => a + b, 0) / all.length;
          const half = MIN_WEIGHT_RANGE / 2;
          const suggestedLo = Math.floor(Math.max(avg - half, hi - MIN_WEIGHT_RANGE));
          const suggestedHi = Math.ceil(Math.min(avg + half, lo + MIN_WEIGHT_RANGE));
          lo = Math.min(lo, suggestedLo);
          hi = Math.max(hi, suggestedHi);
        }
      } else if (id === "percent") {
        lo = Math.min(lo, 10);
        hi = Math.max(hi, 60);
      } else {
        lo = Math.min(lo, 1500);
        hi = Math.max(hi, 3000);
      }
      const ticks = niceTicks(lo, hi, 6);
      const v0 = ticks[0];
      const v1 = ticks[ticks.length - 1];
      scales[id] = { ticks, sy: (v: number) => bottom - ((v - v0) / (v1 - v0 || 1)) * (bottom - top) };
    }
    const xTicks = timeTicks(x0, x1, Math.max(2, Math.floor((right - left) / 70)));
    return { axes, rightAxes, left, right, top, bottom, times, x0, x1, sx, scales, xTicks };
  }, [rows, shown.map((m) => m.key).join(), to, width, targetWeight]);

  const { band, handlers } = useSpanGestures(containerRef, {
    left: layout?.left ?? 0,
    right: layout?.right ?? 1,
    x0: layout?.x0 ?? 0,
    x1: layout?.x1 ?? 1,
    onHover: (t) => setHover(t === null || !layout ? null : nearest(layout.times, t)),
    onSpan,
  });

  if (!layout || shown.length === 0) {
    return (
      <div ref={containerRef} className="chart nostalgia-chart chart-empty">
        {rows.length === 0 ? "Keine Messungen in diesem Zeitraum." : "Wähle oben mindestens einen Wert aus."}
      </div>
    );
  }

  const { axes, rightAxes, left, right, top, bottom, times, x1, sx, scales, xTicks } = layout;
  const hovered = hover === null ? null : rows[hover];

  return (
    <div ref={containerRef} className="chart nostalgia-chart">
      <svg
        width={width}
        height={HEIGHT}
        role="img"
        aria-label="Verlauf im Stil der alten App; die Messungen stehen auch in der Tabelle darunter"
        {...handlers}
      >
        {/* Chart.js drew horizontal grid lines for the kg axis only, vertical ones for time. */}
        {xTicks.map(({ t, label }) => (
          <g key={t}>
            <line className="n-grid" x1={sx(t)} x2={sx(t)} y1={top} y2={bottom + 6} />
            <text className="n-tick" x={sx(t)} y={bottom + 20} textAnchor="middle">
              {label}
            </text>
          </g>
        ))}
        {axes.map((id) => {
          const { ticks, sy } = scales[id];
          const isLeft = id === "weight";
          const x = isLeft ? left : right + rightAxes.indexOf(id) * AXIS_WIDTH;
          return (
            <g key={id}>
              <line className="n-grid" x1={x} x2={x} y1={top} y2={bottom} />
              {ticks.map((v) => (
                <g key={v}>
                  {isLeft && <line className="n-grid" x1={left} x2={right} y1={sy(v)} y2={sy(v)} />}
                  <text
                    className="n-tick"
                    x={isLeft ? x - 6 : x + 6}
                    y={sy(v)}
                    textAnchor={isLeft ? "end" : "start"}
                    dominantBaseline="middle"
                  >
                    {formatNumber(v, Number.isInteger(v) ? 0 : 1)}
                  </text>
                </g>
              ))}
              <text className="n-tick" x={isLeft ? x - 6 : x + 6} y={top - 12} textAnchor={isLeft ? "end" : "start"}>
                {AXIS_LABEL[id]}
              </text>
            </g>
          );
        })}
        <line className="n-grid" x1={left} x2={right} y1={bottom} y2={bottom} />
        {targetWeight !== null && scales.weight && (
          <line
            className="n-line"
            stroke={METRICS[0].nostalgiaColor}
            x1={sx(times[0])}
            x2={sx(x1)}
            y1={scales.weight.sy(targetWeight)}
            y2={scales.weight.sy(targetWeight)}
          />
        )}
        {shown.map((m) => {
          const { sy } = scales[axisOf(m.key)];
          const points: Pt[] = rows.flatMap((r) => (r.values[m.key] === null ? [] : [[sx(r.t), sy(r.values[m.key]!)] as Pt]));
          return (
            <g key={m.key}>
              <path className="n-line" stroke={m.nostalgiaColor} d={chartjsSplinePath(points, { top, bottom })} />
              {points.map(([x, y]) => (
                <circle key={x} cx={x} cy={y} r={hovered && sx(hovered.t) === x ? 4 : 2.5} fill={m.nostalgiaColor} />
              ))}
            </g>
          );
        })}
        {band && (
          <rect
            className="selection"
            x={Math.min(...band)}
            width={Math.abs(band[1] - band[0])}
            y={top}
            height={bottom - top}
          />
        )}
      </svg>
      {hovered && (
        <div
          className={`n-tooltip ${sx(hovered.t) > width / 2 ? "left" : "right"}`}
          style={{ left: sx(hovered.t), top: top + 10 }}
        >
          <strong>{hovered.label}</strong>
          {shown.map((m) => (
            <div key={m.key}>
              <span className="n-swatch" style={{ background: m.nostalgiaColor }} />
              {m.label}: {formatNumber(hovered.values[m.key], m.digits)}
            </div>
          ))}
        </div>
      )}
    </div>
  );
}
