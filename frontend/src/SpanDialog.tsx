// Picking a time span by date: a modal dialog with two date fields.

import { useEffect, useRef, useState } from "react";

export interface Span {
  from: number;
  to: number;
}

/** "YYYY-MM-DD" of the local day containing `t`, as date inputs want it. */
function toInput(t: number): string {
  const d = new Date(t);
  const pad = (n: number) => String(n).padStart(2, "0");
  return `${d.getFullYear()}-${pad(d.getMonth() + 1)}-${pad(d.getDate())}`;
}

/** Local midnight of an input's day, plus `days`. */
function fromInput(value: string, days = 0): number {
  const [y, m, d] = value.split("-").map(Number);
  return new Date(y, m - 1, d + days).getTime();
}

export function SpanDialog(props: {
  span: Span;
  /** The first and the last day that have readings. */
  bounds: Span;
  onApply: (span: Span) => void;
  onClose: () => void;
}) {
  const ref = useRef<HTMLDialogElement>(null);
  const [from, setFrom] = useState(toInput(props.span.from));
  const [to, setTo] = useState(toInput(props.span.to));

  useEffect(() => {
    const dialog = ref.current!;
    dialog.showModal();
    return () => dialog.close();
  }, []);

  const valid = from !== "" && to !== "" && from <= to;

  return (
    <dialog
      ref={ref}
      className="span-dialog"
      aria-labelledby="span-dialog-title"
      onClose={props.onClose}
      // A click on the backdrop lands on the dialog element itself.
      onClick={(e) => e.target === e.currentTarget && ref.current!.close()}
    >
      <form
        method="dialog"
        onSubmit={() => valid && props.onApply({ from: fromInput(from), to: fromInput(to, 1) - 1 })}
      >
        <h2 id="span-dialog-title">Zeitraum wählen</h2>
        <div className="span-fields">
          <label>
            Von
            <input
              type="date"
              required
              value={from}
              min={toInput(props.bounds.from)}
              max={to || toInput(props.bounds.to)}
              onChange={(e) => setFrom(e.target.value)}
            />
          </label>
          <label>
            Bis
            <input
              type="date"
              required
              value={to}
              min={from || toInput(props.bounds.from)}
              max={toInput(props.bounds.to)}
              onChange={(e) => setTo(e.target.value)}
            />
          </label>
        </div>
        {!valid && from !== "" && to !== "" && <p className="error">„Von“ muss vor „Bis“ liegen.</p>}
        <div className="dialog-actions">
          <button type="button" onClick={() => ref.current!.close()}>
            Abbrechen
          </button>
          <button type="submit" className="primary" disabled={!valid}>
            Anzeigen
          </button>
        </div>
      </form>
    </dialog>
  );
}
