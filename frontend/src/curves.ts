// SVG path builders for chart lines. All work in pixel coordinates.

export type Pt = [number, number];

const f = (n: number) => n.toFixed(1);

export function linePath(points: Pt[]): string {
  return points.map(([x, y], i) => `${i ? "L" : "M"}${f(x)},${f(y)}`).join("");
}

/**
 * Monotone cubic interpolation (Fritsch–Carlson, as d3's curveMonotoneX): smooth, passes
 * through every point, and never overshoots, so it invents no highs or lows between readings.
 */
export function monotonePath(points: Pt[]): string {
  const n = points.length;
  if (n < 3) return linePath(points);
  const slope = (i: number) => (points[i + 1][1] - points[i][1]) / (points[i + 1][0] - points[i][0] || 1e-9);
  const tangents: number[] = new Array(n);
  for (let i = 1; i < n - 1; i++) {
    const h0 = points[i][0] - points[i - 1][0];
    const h1 = points[i + 1][0] - points[i][0];
    const s0 = slope(i - 1);
    const s1 = slope(i);
    const p = (s0 * h1 + s1 * h0) / (h0 + h1 || 1e-9);
    tangents[i] = (Math.sign(s0) + Math.sign(s1)) * Math.min(Math.abs(s0), Math.abs(s1), 0.5 * Math.abs(p)) || 0;
  }
  tangents[0] = (3 * slope(0) - tangents[1]) / 2;
  tangents[n - 1] = (3 * slope(n - 2) - tangents[n - 2]) / 2;
  let d = `M${f(points[0][0])},${f(points[0][1])}`;
  for (let i = 1; i < n; i++) {
    const [x0, y0] = points[i - 1];
    const [x1, y1] = points[i];
    const dx = (x1 - x0) / 3;
    d += `C${f(x0 + dx)},${f(y0 + dx * tangents[i - 1])},${f(x1 - dx)},${f(y1 - dx * tangents[i])},${f(x1)},${f(y1)}`;
  }
  return d;
}

/**
 * Chart.js 2's default line (`lineTension: 0.4`, `helpers.splineCurve`), control points
 * capped to the chart area. Rounder than the monotone curve; it can swing past a point.
 */
export function chartjsSplinePath(points: Pt[], area: { top: number; bottom: number }, tension = 0.4): string {
  const n = points.length;
  if (n < 3) return linePath(points);
  const controls = points.map((current, i) => {
    const previous = points[Math.max(0, i - 1)];
    const next = points[Math.min(n - 1, i + 1)];
    const d01 = Math.hypot(current[0] - previous[0], current[1] - previous[1]);
    const d12 = Math.hypot(next[0] - current[0], next[1] - current[1]);
    const s01 = d01 / (d01 + d12) || 0;
    const s12 = d12 / (d01 + d12) || 0;
    const fa = tension * s01;
    const fb = tension * s12;
    const cap = (y: number) => Math.min(Math.max(y, area.top), area.bottom);
    return {
      prev: [current[0] - fa * (next[0] - previous[0]), cap(current[1] - fa * (next[1] - previous[1]))] as Pt,
      next: [current[0] + fb * (next[0] - previous[0]), cap(current[1] + fb * (next[1] - previous[1]))] as Pt,
    };
  });
  let d = `M${f(points[0][0])},${f(points[0][1])}`;
  for (let i = 1; i < n; i++) {
    const a = controls[i - 1].next;
    const b = controls[i].prev;
    d += `C${f(a[0])},${f(a[1])},${f(b[0])},${f(b[1])},${f(points[i][0])},${f(points[i][1])}`;
  }
  return d;
}
