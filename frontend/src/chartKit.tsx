// Helpers shared by the charts: width tracking, nice axis ticks, nearest-row lookup.

import { useEffect, useLayoutEffect, useRef, useState, type PointerEvent as ReactPointerEvent, type RefObject } from "react";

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

/** Selections narrower than this (px) count as a tap or a wobble, not a span. */
const DRAG_THRESHOLD = 8;

interface SpanGestureOptions {
  /** The plot's horizontal extent (px, relative to the chart) and the times at its ends. */
  left: number;
  right: number;
  x0: number;
  x1: number;
  /** Shows the tooltip for the time under the pointer. */
  onHover: (t: number | null) => void;
  /** A new time span chosen on the chart: dragged over, pinched or wheel-zoomed. */
  onSpan?: (from: number, to: number) => void;
}

/**
 * Pointer handling shared by the charts: hovering shows values, dragging over the plot selects
 * a span, two fingers (or a trackpad pinch, Ctrl + wheel) zoom and pan around the pointer.
 * Returns the selection band (px) while dragging, and handlers for the chart's container.
 */
export function useSpanGestures(containerRef: RefObject<HTMLDivElement | null>, options: SpanGestureOptions) {
  const latest = useRef(options);
  latest.current = options;
  const [band, setBand] = useState<[number, number] | null>(null);
  // Pointer positions (px) and, for a drag, where it started.
  const pointers = useRef(new Map<number, number>());
  const drag = useRef<{ id: number; start: number; selecting: boolean } | null>(null);
  const pinch = useRef<{ ta: number; tb: number; a: number; b: number } | null>(null);

  const localX = (clientX: number) => clientX - containerRef.current!.getBoundingClientRect().left;
  const timeAt = (x: number) => {
    const { left, right, x0, x1 } = latest.current;
    return x0 + ((x - left) / (right - left)) * (x1 - x0);
  };
  const clamp = (x: number) => Math.min(Math.max(x, latest.current.left), latest.current.right);

  // Wheel listeners must be non-passive to keep the page from zooming; React's are passive.
  useEffect(() => {
    const element = containerRef.current;
    if (!element) return;
    const onWheel = (e: WheelEvent) => {
      const { onSpan, x0, x1 } = latest.current;
      // A plain wheel scrolls the page; only a pinch (reported with ctrlKey) or Ctrl + wheel zooms.
      if (!e.ctrlKey || !onSpan) return;
      e.preventDefault();
      const t = timeAt(clamp(localX(e.clientX)));
      const factor = Math.exp(Math.max(-1, Math.min(1, e.deltaY * 0.01)));
      onSpan(t - (t - x0) * factor, t + (x1 - t) * factor);
    };
    element.addEventListener("wheel", onWheel, { passive: false });
    return () => element.removeEventListener("wheel", onWheel);
  });

  const startPinch = () => {
    const [a, b] = [...pointers.current.values()].sort((p, q) => p - q);
    pinch.current = { a, b, ta: timeAt(a), tb: timeAt(b) };
    drag.current = null;
    setBand(null);
    latest.current.onHover(null);
  };

  const handlers = {
    onPointerDown(e: ReactPointerEvent) {
      if (e.pointerType === "mouse" && e.button !== 0) return;
      const x = localX(e.clientX);
      pointers.current.set(e.pointerId, x);
      // Keeps a drag going outside the chart; some synthetic pointers cannot be captured.
      try {
        e.currentTarget.setPointerCapture(e.pointerId);
      } catch {
        /* the drag then ends at the chart's edge */
      }
      if (pointers.current.size === 2 && latest.current.onSpan) return startPinch();
      if (pointers.current.size === 1) drag.current = { id: e.pointerId, start: clamp(x), selecting: false };
      latest.current.onHover(timeAt(x));
    },
    onPointerMove(e: ReactPointerEvent) {
      const x = localX(e.clientX);
      if (pointers.current.has(e.pointerId)) pointers.current.set(e.pointerId, x);
      const p = pinch.current;
      if (p) {
        const [a, b] = [...pointers.current.values()].sort((m, n) => m - n);
        if (b - a < 20) return;
        // Keep the two times that were under the fingers under them: zoom and pan in one.
        const { left, right } = latest.current;
        const perPx = (p.tb - p.ta) / (b - a);
        const from = p.ta - (a - left) * perPx;
        latest.current.onSpan?.(from, from + (right - left) * perPx);
        return;
      }
      const d = drag.current;
      if (d && d.id === e.pointerId && latest.current.onSpan) {
        if (!d.selecting && Math.abs(x - d.start) > DRAG_THRESHOLD) {
          d.selecting = true;
          latest.current.onHover(null);
        }
        if (d.selecting) return setBand([d.start, clamp(x)]);
      }
      latest.current.onHover(timeAt(x));
    },
    onPointerUp(e: ReactPointerEvent) {
      const d = drag.current;
      if (d?.selecting && d.id === e.pointerId) {
        const end = clamp(localX(e.clientX));
        const [a, b] = [Math.min(d.start, end), Math.max(d.start, end)];
        latest.current.onSpan?.(timeAt(a), timeAt(b));
        latest.current.onHover(null);
      }
      handlers.onPointerCancel(e);
    },
    onPointerCancel(e: ReactPointerEvent) {
      pointers.current.delete(e.pointerId);
      if (pointers.current.size < 2) pinch.current = null;
      if (drag.current?.id === e.pointerId || pointers.current.size === 0) drag.current = null;
      setBand(null);
    },
    onPointerLeave(e: ReactPointerEvent) {
      if (e.pointerType === "mouse" && !drag.current) latest.current.onHover(null);
    },
  };

  return { band, handlers };
}
