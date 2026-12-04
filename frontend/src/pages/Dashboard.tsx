import { useEffect, useMemo, useState } from "react";
import {
  assign,
  deleteMeasurement,
  describeError,
  getMeasurements,
  getUnassigned,
  unassign,
  type Measurement,
  type Profile,
} from "../api";
import { Chart } from "../Chart";
import { formatDateTime, formatNumber } from "../format";
import { METRICS, valueOf, type Metric } from "../metrics";

const RANGES = [
  { label: "Woche", days: 7 },
  { label: "Monat", days: 31 },
  { label: "3 Mon.", days: 92 },
  { label: "Jahr", days: 365 },
  { label: "Alle", days: null },
] as const;

type Range = (typeof RANGES)[number];

/** The table shows the newest rows; the chart covers the whole range. */
const TABLE_ROWS = 30;

export function Dashboard({ profile }: { profile: Profile }) {
  const [range, setRange] = useState<Range>(RANGES[2]);
  const [metric, setMetric] = useState<Metric>(METRICS[0]);
  const [measurements, setMeasurements] = useState<Measurement[] | null>(null);
  const [unassigned, setUnassigned] = useState<Measurement[]>([]);
  const [error, setError] = useState<string | null>(null);
  const [reloads, setReloads] = useState(0);
  const [showAll, setShowAll] = useState(false);

  // Fixed per range selection, so the x axis does not move while the data loads.
  const from = useMemo(
    () => (range.days === null ? undefined : new Date(Date.now() - range.days * 86_400_000)),
    [range, reloads],
  );

  useEffect(() => {
    let cancelled = false;
    setError(null);
    Promise.all([getMeasurements(from), getUnassigned()])
      .then(([m, u]) => {
        if (cancelled) return;
        setMeasurements(m);
        setUnassigned(u);
      })
      .catch((e) => !cancelled && setError(describeError(e)));
    return () => {
      cancelled = true;
    };
  }, [from]);

  const act = async (action: () => Promise<void>) => {
    try {
      await action();
      setReloads((n) => n + 1);
    } catch (e) {
      setError(describeError(e));
    }
  };

  const points = useMemo(
    () =>
      (measurements ?? []).flatMap((m) => {
        const v = valueOf(m, metric);
        return v === null ? [] : [{ t: Date.parse(m.timestamp), v }];
      }),
    [measurements, metric],
  );

  const latest = measurements?.[measurements.length - 1];
  const first = measurements?.[0];

  return (
    <main>
      {error && <p className="error">{error}</p>}

      {latest && (
        <section className="tiles">
          <Tile label="Gewicht" value={latest.weight} unit="kg" change={first && latest.weight - first.weight} />
          <Tile label="Fett" value={latest.bodyFatPercent} unit="%" />
          <Tile label="Wasser" value={latest.bodyWaterPercent} unit="%" />
          <Tile label="Muskel" value={latest.muscleMassPercent} unit="%" />
        </section>
      )}

      <section className="card">
        <div className="controls">
          <div className="segmented" role="group" aria-label="Zeitraum">
            {RANGES.map((r) => (
              <button key={r.label} aria-pressed={r === range} onClick={() => setRange(r)}>
                {r.label}
              </button>
            ))}
          </div>
          <div className="segmented" role="group" aria-label="Wert">
            {METRICS.map((m) => (
              <button key={m.key} aria-pressed={m === metric} onClick={() => setMetric(m)}>
                {m.label}
              </button>
            ))}
          </div>
        </div>
        <h2>
          {metric.label}
          {metric.unit && <span className="muted"> in {metric.unit}</span>}
        </h2>
        {measurements === null ? (
          <div className="chart chart-empty">Lade …</div>
        ) : (
          <Chart
            points={points}
            unit={metric.unit}
            digits={metric.digits}
            from={from?.getTime()}
            to={from ? Date.now() : undefined}
            reference={
              metric.key === "weight" && profile.targetWeight !== null
                ? { value: profile.targetWeight, label: `Ziel ${formatNumber(profile.targetWeight)} kg` }
                : undefined
            }
          />
        )}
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
                  <button
                    title="Keine Person, z. B. ein Koffer"
                    onClick={() => {
                      const what = `${formatDateTime(m.timestamp)} (${formatNumber(m.weight)} kg)`;
                      if (confirm(`Messung vom ${what} löschen?`)) {
                        act(() => deleteMeasurement(m.id));
                      }
                    }}
                  >
                    Löschen
                  </button>
                </div>
              </li>
            ))}
          </ul>
        </details>
      )}

      {measurements && measurements.length > 0 && (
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
                    <td>
                      <button
                        className="small"
                        title="Jemand anderes stand auf der Waage"
                        onClick={() => {
                          if (confirm(`Messung vom ${formatDateTime(m.timestamp)} war nicht von dir?`)) {
                            act(() => unassign(m.id));
                          }
                        }}
                      >
                        Nicht ich
                      </button>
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
    </main>
  );
}

function Tile(props: { label: string; value: number | null; unit: string; change?: number }) {
  return (
    <div className="tile">
      <span className="muted">{props.label}</span>
      <strong>
        {formatNumber(props.value)} <small>{props.unit}</small>
      </strong>
      {props.change !== undefined && Math.abs(props.change) >= 0.05 && (
        <span className="muted">
          {props.change > 0 ? "+" : "−"}
          {formatNumber(Math.abs(props.change))} {props.unit} im Zeitraum
        </span>
      )}
    </div>
  );
}
