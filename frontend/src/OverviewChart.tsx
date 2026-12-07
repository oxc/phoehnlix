// The combined view: one panel per kind of value (kg, %, BMI, kcal), each with its own honest
// axis, stacked on a shared time axis with one crosshair. Lines run through period means
// (monotone curve, no overshoot); the single readings show as faint dots behind them.

import { useMemo, useState } from "react";
import { DAY, GAP, nearest, niceTicks, timeTicks, useSpanGestures, useWidth } from "./chartKit";
import { monotonePath, type Pt } from "./curves";
import { formatNumber } from "./format";
import { metric, metricColor, type MetricKey } from "./metrics";
import type { Row } from "./series";

interface Panel {
  title: string;
  unit: string;
  metrics: MetricKey[];
  height: number;
}

const PANELS: Panel[] = [
  { title: "Gewicht", unit: "kg", metrics: ["weight"], height: 150 },
  {
    title: "Körperzusammensetzung",
    unit: "%",
    metrics: ["bodyFatPercent", "bodyWaterPercent", "muscleMassPercent"],
    height: 190,
  },
  { title: "BMI", unit: "", metrics: ["bodyMassIndex"], height: 100 },
  { title: "Grundumsatz", unit: "kcal/Tag", metrics: ["metabolicRate"], height: 100 },
];

const MARGIN = { left: 44, right: 62, header: 24, gap: 14, axis: 26 };
const LABEL_SPACING = 13;

interface Props {
  /** The lines go through these (period means, or the readings themselves). */
  rows: Row[];
  /** Single readings drawn as faint dots when `rows` are means. */
  readings?: Row[];
  visible: Set<MetricKey>;
  /** Pauses longer than this break the lines. */
  gap?: number;
  from?: number;
  to?: number;
  targetWeight: number | null;
  /** Called with a span picked on the chart (dragged over, pinched, Ctrl + wheel). */
  onSpan?: (from: number, to: number) => void;
}

export function OverviewChart({ rows, readings, visible, gap = GAP, from, to, targetWeight, onSpan }: Props) {
  const [containerRef, width] = useWidth();
  const [hover, setHover] = useState<number | null>(null);

  const layout = useMemo(() => {
    if (rows.length === 0) return null;
    const times = rows.map((r) => r.t);
    const x0 = from ?? times[0];
    const x1 = Math.max(to ?? times[times.length - 1], x0 + DAY);
    const plotWidth = Math.max(width - MARGIN.left - MARGIN.right, 10);
    const sx = (t: number) => MARGIN.left + ((t - x0) / (x1 - x0)) * plotWidth;

    let y = 0;
    const panels = PANELS.flatMap((panel) => {
      const metrics = panel.metrics.filter((key) => visible.has(key));
      if (!metrics.length) return [];
      const collect = (list: Row[]) =>
        list.flatMap((row) => metrics.flatMap((key) => (row.values[key] === null ? [] : [row.values[key]!])));
      const values = collect(rows);
      if (!values.length) return [];
      // Single readings widen the axis, except for the most extreme 1 % (faulty readings
      // such as 108 % water); those dots are left out rather than flattening every line.
      const dots = collect(readings ?? []).sort((a, b) => a - b);
      if (dots.length) values.push(dots[Math.floor(dots.length * 0.005)], dots[Math.ceil(dots.length * 0.995) - 1]);
      const target = metrics.includes("weight") ? targetWeight : null;
      if (target !== null) values.push(target);
      const ticks = niceTicks(Math.min(...values), Math.max(...values), Math.round(panel.height / 40));
      const top = y + MARGIN.header;
      const bottom = top + panel.height;
      const v0 = ticks[0];
      const v1 = ticks[ticks.length - 1];
      const sy = (v: number) => bottom - ((v - v0) / (v1 - v0 || 1)) * panel.height;
      y = bottom + MARGIN.gap;
      const contains = (v: number) => v >= v0 && v <= v1;
      return [{ ...panel, metrics, ticks, top, bottom, sy, contains, target }];
    });
    const height = Math.max(y - MARGIN.gap, 0) + MARGIN.axis;
    const xTicks = timeTicks(x0, x1, Math.max(2, Math.floor(plotWidth / 80)));
    return { times, x0, x1, sx, plotWidth, panels, height, xTicks };
  }, [rows, readings, visible, from, to, width, targetWeight]);

  const { band, handlers } = useSpanGestures(containerRef, {
    left: MARGIN.left,
    right: MARGIN.left + (layout?.plotWidth ?? 1),
    x0: layout?.x0 ?? 0,
    x1: layout?.x1 ?? 1,
    onHover: (t) => setHover(t === null || !layout ? null : nearest(layout.times, t)),
    onSpan,
  });

  if (!layout || layout.panels.length === 0) {
    return (
      <div ref={containerRef} className="chart chart-empty">
        {rows.length === 0 ? "Keine Messungen in diesem Zeitraum." : "Wähle oben mindestens einen Wert aus."}
      </div>
    );
  }

  const { sx, plotWidth, panels, height, xTicks } = layout;
  const right = MARGIN.left + plotWidth;
  const showDots = plotWidth / rows.length > 14;
  const hovered = hover === null ? null : rows[hover];

  return (
    <div ref={containerRef} className="chart overview">
      <svg
        width={width}
        height={height}
        role="img"
        aria-label="Verlauf aller gewählten Werte; die Messungen stehen auch in der Tabelle darunter"
        {...handlers}
      >
        {panels.map((panel) => {
          // Direct labels at the right end of each line, pushed apart where they would collide.
          const labels = panel.metrics.length > 1 ? endLabels(panel.metrics, rows, panel.sy) : [];
          return (
            <g key={panel.title}>
              <text className="panel-title" x={MARGIN.left} y={panel.top - 9}>
                {panel.title}
                {panel.unit && <tspan className="muted"> {panel.unit}</tspan>}
              </text>
              {panel.ticks.map((v) => (
                <g key={v}>
                  <line className="grid" x1={MARGIN.left} x2={right} y1={panel.sy(v)} y2={panel.sy(v)} />
                  <text className="tick" x={MARGIN.left - 6} y={panel.sy(v)} textAnchor="end" dominantBaseline="middle">
                    {formatNumber(v, Number.isInteger(v) ? 0 : 1)}
                  </text>
                </g>
              ))}
              {panel.target !== null && (
                <g>
                  <line className="reference" x1={MARGIN.left} x2={right} y1={panel.sy(panel.target)} y2={panel.sy(panel.target)} />
                  <text className="reference-label" x={right + 6} y={panel.sy(panel.target)} dominantBaseline="middle">
                    Ziel
                  </text>
                </g>
              )}
              {panel.metrics.map((key) => (
                <g key={key} style={{ color: metricColor(key) }}>
                  {readings?.map((r) =>
                    r.values[key] === null || !panel.contains(r.values[key]!) ? null : (
                      <circle key={r.t} className="reading-dot" cx={sx(r.t)} cy={panel.sy(r.values[key]!)} r={2} />
                    ),
                  )}
                  {segments(rows, key, gap).map((segment, i) => {
                    const points: Pt[] = segment.map((r) => [sx(r.t), panel.sy(r.values[key]!)]);
                    return points.length === 1 ? (
                      <circle key={i} className="series-dot" cx={points[0][0]} cy={points[0][1]} r={4} />
                    ) : (
                      <path key={i} className="series-line" d={monotonePath(points)} />
                    );
                  })}
                  {showDots &&
                    rows.map((r) =>
                      r.values[key] === null ? null : (
                        <circle key={r.t} className="series-dot" cx={sx(r.t)} cy={panel.sy(r.values[key]!)} r={4} />
                      ),
                    )}
                </g>
              ))}
              {labels.map(({ key, y }) => (
                <g key={key}>
                  <line className="label-swatch" style={{ stroke: metricColor(key) }} x1={right + 6} x2={right + 14} y1={y} y2={y} />
                  <text className="direct-label" x={right + 18} y={y} dominantBaseline="middle">
                    {metric(key).label}
                  </text>
                </g>
              ))}
            </g>
          );
        })}
        {xTicks.map(({ t, label }) => (
          <text key={t} className="tick" x={sx(t)} y={height - 8} textAnchor="middle">
            {label}
          </text>
        ))}
        {band && (
          <rect
            className="selection"
            x={Math.min(...band)}
            width={Math.abs(band[1] - band[0])}
            y={panels[0].top}
            height={panels[panels.length - 1].bottom - panels[0].top}
          />
        )}
        {hovered && (
          <g>
            <line
              className="crosshair"
              x1={sx(hovered.t)}
              x2={sx(hovered.t)}
              y1={panels[0].top}
              y2={panels[panels.length - 1].bottom}
            />
            {panels.flatMap((panel) =>
              panel.metrics.map((key) =>
                hovered.values[key] === null ? null : (
                  <circle
                    key={key}
                    className="series-dot hovered"
                    style={{ color: metricColor(key) }}
                    cx={sx(hovered.t)}
                    cy={panel.sy(hovered.values[key]!)}
                    r={5}
                  />
                ),
              ),
            )}
          </g>
        )}
      </svg>
      {hovered && (
        <div
          className={`tooltip multi ${sx(hovered.t) > width / 2 ? "left" : "right"}`}
          style={{ left: sx(hovered.t), top: panels[0].top }}
        >
          <strong>{hovered.label}</strong>
          {hovered.n > 1 && <span className="muted">aus {hovered.n} Messungen</span>}
          <table>
            <tbody>
              {panels.flatMap((panel) =>
                panel.metrics.map((key) => {
                  const m = metric(key);
                  return (
                    <tr key={key}>
                      <td>
                        <span className="swatch" style={{ background: metricColor(key) }} />
                        {m.label}
                      </td>
                      <td className="num">
                        {formatNumber(hovered.values[key], m.digits)} {m.shortUnit}
                      </td>
                    </tr>
                  );
                }),
              )}
            </tbody>
          </table>
        </div>
      )}
    </div>
  );
}

/** Runs of rows with a value for `key`, split where the pause is longer than `gap`. */
function segments(rows: Row[], key: MetricKey, gap: number): Row[][] {
  const result: Row[][] = [];
  let last: Row | null = null;
  for (const row of rows) {
    if (row.values[key] === null) continue;
    if (!last || row.t - last.t > gap) result.push([]);
    result[result.length - 1].push(row);
    last = row;
  }
  return result;
}

function endLabels(keys: MetricKey[], rows: Row[], sy: (v: number) => number) {
  const labels = keys.flatMap((key) => {
    for (let i = rows.length - 1; i >= 0; i--) {
      const v = rows[i].values[key];
      if (v !== null) return [{ key, y: sy(v) }];
    }
    return [];
  });
  labels.sort((a, b) => a.y - b.y);
  for (let i = 1; i < labels.length; i++) {
    labels[i].y = Math.max(labels[i].y, labels[i - 1].y + LABEL_SPACING);
  }
  return labels;
}
