import { useEffect, useMemo, useState } from "react";
import {
  assign,
  deleteMeasurement,
  describeError,
  getMeasurements,
  getUnassigned,
  restoreMeasurement,
  unassign,
  type Measurement,
  type Profile,
} from "../api";
import { DAY, GAP } from "../chartKit";
import { formatDate, formatDateTime, formatNumber } from "../format";
import { Menu } from "../Menu";
import { BIA_KEYS, forChart, IMPLAUSIBLE_HINT, METRICS, metricColor, type Metric, type MetricKey } from "../metrics";
import { NostalgiaChart } from "../NostalgiaChart";
import { OverviewChart } from "../OverviewChart";
import { aggregate, AGGREGATION_LABEL, AGGREGATION_SPAN, nostalgiaBuckets, type Aggregation } from "../series";
import { SpanDialog, type Span } from "../SpanDialog";

const RANGES: { label: string; days: number | null; aggregation: Aggregation; nostalgiaPoints: number }[] = [
  { label: "Woche", days: 7, aggregation: "day", nostalgiaPoints: 7 },
  { label: "Monat", days: 31, aggregation: "day", nostalgiaPoints: 10 },
  { label: "3 Mon.", days: 92, aggregation: "week", nostalgiaPoints: 13 },
  { label: "Jahr", days: 365, aggregation: "week", nostalgiaPoints: 13 },
  { label: "Alle", days: null, aggregation: "month", nostalgiaPoints: 13 },
];

/** The range tab for a span picked in the dialog or on the chart. */
const CUSTOM = "Eigener";
/** The narrowest span one can zoom into. */
const MIN_SPAN = DAY;

/** Aggregation and nostalgia points for a custom span, matching the presets of similar length. */
function customRange(span: Span) {
  const days = (span.to - span.from) / DAY;
  return {
    label: CUSTOM,
    days,
    aggregation: (days <= 45 ? "day" : days <= 400 ? "week" : "month") as Aggregation,
    nostalgiaPoints: days <= 10 ? 7 : days <= 45 ? 10 : 13,
  };
}

type View = "overview" | "nostalgia";

interface Settings {
  view: View;
  range: string;
  /** The span of the CUSTOM range (ms). */
  custom: Span | null;
  visible: MetricKey[];
  smooth: boolean;
}

const SETTINGS_KEY = "phoehnlix.dashboard";
// The old app's default: everything but the calories.
const DEFAULTS: Settings = {
  view: "overview",
  range: "3 Mon.",
  custom: null,
  visible: METRICS.filter((m) => m.key !== "metabolicRate").map((m) => m.key),
  smooth: true,
};

function loadSettings(): Settings {
  try {
    return { ...DEFAULTS, ...JSON.parse(localStorage.getItem(SETTINGS_KEY) ?? "{}") };
  } catch {
    return DEFAULTS;
  }
}

/** The table shows the newest rows of the range. */
const TABLE_ROWS = 30;

export function Dashboard({ profile }: { profile: Profile }) {
  const [settings, setSettings] = useState(loadSettings);
  const [all, setAll] = useState<Measurement[] | null>(null);
  const [unassigned, setUnassigned] = useState<Measurement[]>([]);
  const [error, setError] = useState<string | null>(null);
  const [reloads, setReloads] = useState(0);
  const [showAll, setShowAll] = useState(false);
  const [undo, setUndo] = useState<{ message: string; run: () => Promise<void> } | null>(null);
  const [picking, setPicking] = useState(false);

  const update = (change: Partial<Settings>) =>
    setSettings((s) => {
      const next = { ...s, ...change };
      localStorage.setItem(SETTINGS_KEY, JSON.stringify(next));
      return next;
    });

  const custom = settings.range === CUSTOM ? settings.custom : null;
  const range = custom ? customRange(custom) : (RANGES.find((r) => r.label === settings.range) ?? RANGES[2]);
  const visible = useMemo(() => new Set(settings.visible), [settings.visible]);
  const toggle = (key: MetricKey) =>
    update({ visible: visible.has(key) ? settings.visible.filter((k) => k !== key) : [...settings.visible, key] });

  // All readings at once (a few hundred kB after years of daily use); ranges filter locally.
  useEffect(() => {
    let cancelled = false;
    setError(null);
    Promise.all([getMeasurements(), getUnassigned()])
      .then(([m, u]) => {
        if (cancelled) return;
        setAll(m);
        setUnassigned(u);
      })
      .catch((e) => !cancelled && setError(describeError(e)));
    return () => {
      cancelled = true;
    };
  }, [reloads]);

  const act = async (action: () => Promise<void>) => {
    try {
      await action();
      setReloads((n) => n + 1);
    } catch (e) {
      setError(describeError(e));
    }
  };

  /** Runs `action` and offers to revert it for a while, instead of asking beforehand. */
  const withUndo = (message: string, action: () => Promise<void>, revert: () => Promise<void>) =>
    act(async () => {
      await action();
      setUndo({ message, run: revert });
    });

  useEffect(() => {
    if (!undo) return;
    const timer = setTimeout(() => setUndo(null), 10_000);
    return () => clearTimeout(timer);
  }, [undo]);

  const describe = (m: Measurement) => `Messung vom ${formatDateTime(m.timestamp)} (${formatNumber(m.weight)} kg)`;
  const remove = (m: Measurement) =>
    withUndo(`${describe(m)} gelöscht.`, () => deleteMeasurement(m.id), () => restoreMeasurement(m.id));

  // Fixed per range selection and reload, so the x axis does not move.
  const now = useMemo(() => Date.now(), [settings.range, all]);
  const from = custom ? custom.from : range.days === null ? undefined : now - range.days * DAY;
  const to = custom ? custom.to : from === undefined ? undefined : now;
  const measurements = useMemo(
    () =>
      (all ?? []).filter((m) => {
        const t = Date.parse(m.timestamp);
        return (from === undefined || t >= from) && (to === undefined || t <= to);
      }),
    [all, from, to],
  );

  // What zooming can reach: from the first reading until now.
  const bounds: Span = useMemo(
    () => ({ from: all?.length ? Math.min(Date.parse(all[0].timestamp), now - MIN_SPAN) : now - MIN_SPAN, to: now }),
    [all, now],
  );
  // The span on screen, for the span bar and the zoom buttons ("Alle": first to last reading).
  const shown: Span = {
    from: from ?? bounds.from,
    to: to ?? (all?.length ? Date.parse(all[all.length - 1].timestamp) : now),
  };

  /** Shows a span picked on the chart or zoomed to, kept within the readings and at least a day long. */
  const showSpan = (a: number, b: number) => {
    const width = Math.max(b - a, MIN_SPAN);
    if (width >= bounds.to - bounds.from) return update({ range: "Alle" });
    const center = Math.min(Math.max((a + b) / 2, bounds.from + width / 2), bounds.to - width / 2);
    update({ range: CUSTOM, custom: { from: center - width / 2, to: center + width / 2 } });
  };
  const zoom = (factor: number) => {
    const center = (shown.from + shown.to) / 2;
    const half = ((shown.to - shown.from) * factor) / 2;
    showSpan(center - half, center + half);
  };

  const aggregation: Aggregation = settings.smooth ? range.aggregation : "none";
  // Implausible body composition stays out of lines and means; the table shows it in parentheses.
  const charted = useMemo(() => measurements.map(forChart), [measurements]);
  const readings = useMemo(() => aggregate(charted, "none"), [charted]);
  const rows = useMemo(
    () => (aggregation === "none" ? readings : aggregate(charted, aggregation)),
    [charted, readings, aggregation],
  );
  const nostalgiaRows = useMemo(
    () => nostalgiaBuckets(charted, range.nostalgiaPoints),
    [charted, range],
  );

  const latest = all?.[all.length - 1];
  const first = measurements[0];
  const last = measurements[measurements.length - 1];
  const nostalgia = settings.view === "nostalgia";

  return (
    <main>
      {error && <p className="error">{error}</p>}

      <section className={`card graph${nostalgia ? " nostalgia" : ""}`}>
        <div className="graph-head">
          <h2>{latest ? `Ihre Messwerte vom ${formatDate(latest.timestamp)}` : "Noch keine Messungen"}</h2>
          <div className="segmented view-switch" role="group" aria-label="Darstellung">
            <button aria-pressed={!nostalgia} onClick={() => update({ view: "overview" })}>
              Übersicht
            </button>
            <button aria-pressed={nostalgia} onClick={() => update({ view: "nostalgia" })}>
              Nostalgie
            </button>
          </div>
        </div>

        {latest && (
          <div className="bullets" role="group" aria-label="Werte im Diagramm">
            {METRICS.map((m) => (
              <Bullet
                key={m.key}
                metric={m}
                value={latest[m.key]}
                implausible={latest.implausible && BIA_KEYS.has(m.key)}
                on={visible.has(m.key)}
                color={nostalgia ? m.nostalgiaColor : metricColor(m.key)}
                onToggle={() => toggle(m.key)}
              />
            ))}
          </div>
        )}

        <div className="segmented ranges" role="group" aria-label="Zeitraum">
          {RANGES.map((r) => (
            <button key={r.label} aria-pressed={r === range} onClick={() => update({ range: r.label })}>
              {r.label}
            </button>
          ))}
          <button aria-pressed={custom !== null} aria-haspopup="dialog" onClick={() => setPicking(true)}>
            {CUSTOM} …
          </button>
        </div>

        {all !== null && all.length > 0 && (
          <div className="span-bar">
            <button
              className="zoom"
              aria-label="Herauszoomen"
              title="Herauszoomen"
              disabled={settings.range === "Alle"}
              onClick={() => zoom(2)}
            >
              −
            </button>
            <button className="span-label" title="Zeitraum wählen" aria-haspopup="dialog" onClick={() => setPicking(true)}>
              {formatDate(shown.from)} – {formatDate(shown.to)}
            </button>
            <button
              className="zoom"
              aria-label="Hineinzoomen"
              title="Hineinzoomen"
              disabled={shown.to - shown.from <= MIN_SPAN}
              onClick={() => zoom(0.5)}
            >
              +
            </button>
          </div>
        )}

        {all === null ? (
          <div className="chart chart-empty">Lade …</div>
        ) : nostalgia ? (
          <NostalgiaChart
            rows={nostalgiaRows}
            visible={visible}
            to={to}
            targetWeight={profile.targetWeight}
            onSpan={showSpan}
          />
        ) : (
          <OverviewChart
            rows={rows}
            readings={aggregation === "none" ? undefined : readings}
            visible={visible}
            gap={Math.max(GAP, 2.5 * AGGREGATION_SPAN[aggregation])}
            from={from}
            to={to}
            targetWeight={profile.targetWeight}
            onSpan={showSpan}
          />
        )}

        <div className="graph-foot">
          {!nostalgia && (
            <label className="check">
              <input type="checkbox" checked={settings.smooth} onChange={(e) => update({ smooth: e.target.checked })} />
              Glätten
            </label>
          )}
          <span className="muted">
            {nostalgia
              ? `Linien durch ${range.nostalgiaPoints} Mittelwerte, wie in der alten App`
              : aggregation === "none"
                ? "Linien durch alle Messungen"
                : `Linien: ${AGGREGATION_LABEL[aggregation]} · Punkte: einzelne Messungen`}
            {first && last && first !== last && (
              <>
                {" · Gewicht im Zeitraum "}
                {last.weight - first.weight >= 0 ? "+" : "−"}
                {formatNumber(Math.abs(last.weight - first.weight))} kg
              </>
            )}
          </span>
        </div>
      </section>

      {unassigned.length > 0 && (
        <details className="card notice">
          <summary>
            {unassigned.length === 1 ? "1 Messung" : `${unassigned.length} Messungen`} ohne Zuordnung
          </summary>
          <p>
            Diese Messungen konnte die Waage niemandem zuordnen. Waren das deine? Was keine Person war
            (z. B. ein Koffer), kannst du löschen.
          </p>
          <ul className="readings">
            {unassigned.map((m) => (
              <li key={m.id}>
                <span>{formatDateTime(m.timestamp)}</span>
                <strong>{formatNumber(m.weight)} kg</strong>
                <div className="actions">
                  <button onClick={() => act(() => assign(m.id))}>Das war ich</button>
                  <button title="Keine Person, z. B. ein Koffer" onClick={() => remove(m)}>
                    Löschen
                  </button>
                </div>
              </li>
            ))}
          </ul>
        </details>
      )}

      {measurements.length > 0 && (
        <section className="card">
          <h2>Messungen</h2>
          <div className="table-scroll">
            <table>
              <thead>
                <tr>
                  <th>Zeitpunkt</th>
                  <th className="num">Gewicht</th>
                  <th className="num">Fett</th>
                  <th className="num">Wasser</th>
                  <th className="num">Muskel</th>
                  <th className="num">BMI</th>
                  <th className="num">kcal</th>
                  <th />
                </tr>
              </thead>
              <tbody>
                {[...measurements]
                  .reverse()
                  .slice(0, showAll ? undefined : TABLE_ROWS)
                  .map((m) => (
                  <tr key={m.id}>
                    <td>{formatDateTime(m.timestamp)}</td>
                    {METRICS.map(({ key, digits }) => (
                      <td key={key} className="num">
                        {m.implausible && BIA_KEYS.has(key) ? (
                          <span className="implausible" title={IMPLAUSIBLE_HINT}>
                            ({formatNumber(m[key], digits)})
                          </span>
                        ) : (
                          formatNumber(m[key], digits)
                        )}
                      </td>
                    ))}
                    <td className="row-menu">
                      <Menu
                        label={`Aktionen für die Messung vom ${formatDateTime(m.timestamp)}`}
                        items={[
                          {
                            // Someone else stood on the scale: the reading stays, without owner.
                            label: "Nicht ich",
                            onSelect: () =>
                              withUndo(
                                `${describe(m)} ist jetzt ohne Zuordnung.`,
                                () => unassign(m.id),
                                () => assign(m.id),
                              ),
                          },
                          { label: "Löschen", danger: true, onSelect: () => remove(m) },
                        ]}
                      />
                    </td>
                  </tr>
                ))}
              </tbody>
            </table>
          </div>
          {!showAll && measurements.length > TABLE_ROWS && (
            <button className="show-all" onClick={() => setShowAll(true)}>
              Alle {measurements.length} Messungen anzeigen
            </button>
          )}
        </section>
      )}

      {picking && (
        <SpanDialog
          span={shown}
          bounds={bounds}
          onApply={(span) => update({ range: CUSTOM, custom: span })}
          onClose={() => setPicking(false)}
        />
      )}

      {undo && (
        <div className="undo" role="status">
          <span>{undo.message}</span>
          <button
            onClick={() => {
              const { run } = undo;
              setUndo(null);
              act(run);
            }}
          >
            Rückgängig
          </button>
        </div>
      )}
    </main>
  );
}

function Bullet(props: {
  metric: Metric;
  value: number | null;
  implausible: boolean;
  on: boolean;
  color: string;
  onToggle: () => void;
}) {
  const { metric, value, on, implausible } = props;
  const action = on ? `${metric.label} ausblenden` : `${metric.label} einblenden`;
  return (
    <button
      className={`bullet${implausible ? " implausible" : ""}`}
      aria-pressed={on}
      title={implausible ? `${action}. ${IMPLAUSIBLE_HINT}` : action}
      onClick={props.onToggle}
    >
      <span className="circle" style={on ? { background: props.color } : undefined}>
        {implausible ? `(${formatNumber(value, metric.digits)})` : formatNumber(value, metric.digits)}
        {metric.shortUnit && <sup className={metric.shortUnit.length > 2 ? "own-line" : undefined}>{metric.shortUnit}</sup>}
      </span>
      <span className="caption">{metric.label}</span>
    </button>
  );
}
