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
import { METRICS, metricColor, type Metric, type MetricKey } from "../metrics";
import { NostalgiaChart } from "../NostalgiaChart";
import { OverviewChart } from "../OverviewChart";
import { aggregate, AGGREGATION_LABEL, AGGREGATION_SPAN, nostalgiaBuckets, type Aggregation } from "../series";

const RANGES: { label: string; days: number | null; aggregation: Aggregation; nostalgiaPoints: number }[] = [
  { label: "Woche", days: 7, aggregation: "day", nostalgiaPoints: 7 },
  { label: "Monat", days: 31, aggregation: "day", nostalgiaPoints: 10 },
  { label: "3 Mon.", days: 92, aggregation: "week", nostalgiaPoints: 13 },
  { label: "Jahr", days: 365, aggregation: "week", nostalgiaPoints: 13 },
  { label: "Alle", days: null, aggregation: "month", nostalgiaPoints: 13 },
];

type View = "overview" | "nostalgia";

interface Settings {
  view: View;
  range: string;
  visible: MetricKey[];
  smooth: boolean;
}

const SETTINGS_KEY = "phoehnlix.dashboard";
// The old app's default: everything but the calories.
const DEFAULTS: Settings = {
  view: "overview",
  range: "3 Mon.",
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

  const update = (change: Partial<Settings>) =>
    setSettings((s) => {
      const next = { ...s, ...change };
      localStorage.setItem(SETTINGS_KEY, JSON.stringify(next));
      return next;
    });

  const range = RANGES.find((r) => r.label === settings.range) ?? RANGES[2];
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
  const now = useMemo(() => Date.now(), [range, all]);
  const from = range.days === null ? undefined : now - range.days * DAY;
  const measurements = useMemo(
    () => (all ?? []).filter((m) => from === undefined || Date.parse(m.timestamp) >= from),
    [all, from],
  );

  const aggregation: Aggregation = settings.smooth ? range.aggregation : "none";
  const readings = useMemo(() => aggregate(measurements, "none"), [measurements]);
  const rows = useMemo(
    () => (aggregation === "none" ? readings : aggregate(measurements, aggregation)),
    [measurements, readings, aggregation],
  );
  const nostalgiaRows = useMemo(
    () => nostalgiaBuckets(measurements, range.nostalgiaPoints),
    [measurements, range],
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
        </div>

        {all === null ? (
          <div className="chart chart-empty">Lade …</div>
        ) : nostalgia ? (
          <NostalgiaChart
            rows={nostalgiaRows}
            visible={visible}
            to={from === undefined ? undefined : now}
            targetWeight={profile.targetWeight}
          />
        ) : (
          <OverviewChart
            rows={rows}
            readings={aggregation === "none" ? undefined : readings}
            visible={visible}
            gap={Math.max(GAP, 2.5 * AGGREGATION_SPAN[aggregation])}
            from={from}
            to={from === undefined ? undefined : now}
            targetWeight={profile.targetWeight}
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
                    <td className="num">{formatNumber(m.weight)}</td>
                    <td className="num">{formatNumber(m.bodyFatPercent)}</td>
                    <td className="num">{formatNumber(m.bodyWaterPercent)}</td>
                    <td className="num">{formatNumber(m.muscleMassPercent)}</td>
                    <td className="num">{formatNumber(m.bodyMassIndex)}</td>
                    <td className="num">{formatNumber(m.metabolicRate, 0)}</td>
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
  on: boolean;
  color: string;
  onToggle: () => void;
}) {
  const { metric, value, on } = props;
  return (
    <button
      className="bullet"
      aria-pressed={on}
      title={on ? `${metric.label} ausblenden` : `${metric.label} einblenden`}
      onClick={props.onToggle}
    >
      <span className="circle" style={on ? { background: props.color } : undefined}>
        {formatNumber(value, metric.digits)}
        {metric.shortUnit && <sup className={metric.shortUnit.length > 2 ? "own-line" : undefined}>{metric.shortUnit}</sup>}
      </span>
      <span className="caption">{metric.label}</span>
    </button>
  );
}
