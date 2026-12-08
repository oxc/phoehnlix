import { useEffect, useState } from "react";
import { deletePasskey, describeError, getPasskeys, logout, registerPasskey, type Passkey } from "../api";
import { formatDate } from "../format";
import { currentSubscription, disablePush, enablePush, pushSupport, resyncPush, sendTestPush } from "../push";

/** A guess for the passkey's name, e.g. "iPhone" or "Windows". */
export function defaultPasskeyName(): string {
  const ua = navigator.userAgent;
  for (const [pattern, name] of [
    [/iPhone/, "iPhone"],
    [/iPad/, "iPad"],
    [/Android/, "Android"],
    [/Mac OS X/, "Mac"],
    [/Windows/, "Windows"],
    [/Linux/, "Linux"],
  ] as const) {
    if (pattern.test(ua)) return name;
  }
  return "Passkey";
}

export function Settings({ onLogout }: { onLogout: () => void }) {
  const [passkeys, setPasskeys] = useState<Passkey[] | null>(null);
  const [name, setName] = useState(defaultPasskeyName);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);

  const reload = () =>
    getPasskeys()
      .then(setPasskeys)
      .catch((e) => setError(describeError(e)));
  useEffect(() => {
    reload();
  }, []);

  const run = async (action: () => Promise<unknown>) => {
    setBusy(true);
    setError(null);
    try {
      await action();
      await reload();
    } catch (e) {
      setError(describeError(e));
    } finally {
      setBusy(false);
    }
  };

  return (
    <main>
      <h1>Einstellungen</h1>

      <section className="card">
        <h2>Passkeys</h2>
        {passkeys === null ? (
          <p>Lade …</p>
        ) : (
          <ul className="passkeys">
            {passkeys.map((p) => (
              <li key={p.id}>
                <div>
                  <strong>{p.name}</strong>
                  <span className="muted">
                    angelegt {formatDate(p.createdAt)}
                    {p.lastUsedAt && `, zuletzt benutzt ${formatDate(p.lastUsedAt)}`}
                  </span>
                </div>
                <button
                  disabled={busy || passkeys.length <= 1}
                  title={passkeys.length <= 1 ? "Der letzte Passkey kann nicht gelöscht werden" : undefined}
                  onClick={() => {
                    if (confirm(`Passkey „${p.name}“ löschen?`)) run(() => deletePasskey(p.id));
                  }}
                >
                  Löschen
                </button>
              </li>
            ))}
          </ul>
        )}
        <form
          className="inline"
          onSubmit={(e) => {
            e.preventDefault();
            run(() => registerPasskey(name.trim() || defaultPasskeyName()));
          }}
        >
          <input value={name} onChange={(e) => setName(e.target.value)} maxLength={100} aria-label="Name des Geräts" />
          <button className="primary" disabled={busy}>
            Passkey für dieses Gerät hinzufügen
          </button>
        </form>
        {error && <p className="error">{error}</p>}
      </section>

      <Notifications />

      <section className="card">
        <h2>Abmelden</h2>
        <p>Meldet dich auf diesem Gerät ab. Dein Passkey bleibt erhalten, Benachrichtigungen werden abgeschaltet.</p>
        <button
          onClick={async () => {
            // Notifications are for the logged-in user; stop them on this device.
            await disablePush().catch(() => {});
            await logout().catch(() => {});
            onLogout();
          }}
        >
          Abmelden
        </button>
      </section>
    </main>
  );
}

/** The toggle for push notifications about new readings, for this device. */
function Notifications() {
  const support = pushSupport();
  const [subscription, setSubscription] = useState<PushSubscription | null | undefined>(undefined);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [info, setInfo] = useState<string | null>(null);
  const denied = support === "supported" && Notification.permission === "denied";

  useEffect(() => {
    if (support !== "supported") return;
    currentSubscription()
      .then((s) => {
        setSubscription(s);
        // The server may not know it (yet), e.g. after logging in as someone else.
        if (s) resyncPush(s).catch(() => {});
      })
      .catch((e) => setError(describeError(e)));
  }, [support]);

  const run = async (action: () => Promise<unknown>) => {
    setBusy(true);
    setError(null);
    setInfo(null);
    try {
      await action();
    } catch (e) {
      setError(describeError(e));
    } finally {
      setSubscription(await currentSubscription().catch(() => null));
      setBusy(false);
    }
  };

  const toggle = (on: boolean) =>
    run(async () => {
      if (!on) return disablePush();
      if (!(await enablePush())) setError("Benachrichtigungen wurden im Browser nicht erlaubt.");
    });

  return (
    <section className="card">
      <h2>Benachrichtigungen</h2>
      {support === "supported" ? (
        <>
          <label className="check">
            <input
              type="checkbox"
              checked={!!subscription}
              disabled={busy || subscription === undefined || (denied && !subscription)}
              onChange={(e) => toggle(e.target.checked)}
            />
            Auf diesem Gerät über neue Messungen benachrichtigen
          </label>
          {denied && !subscription && (
            <p className="hint">Benachrichtigungen sind für diese Seite in den Browser-Einstellungen blockiert.</p>
          )}
          {subscription && (
            <p className="push-test">
              <button
                disabled={busy}
                onClick={() => run(async () => {
                  await sendTestPush(subscription);
                  setInfo("Gesendet: die letzte Messung sollte gleich erscheinen.");
                })}
              >
                Testbenachrichtigung senden
              </button>
            </p>
          )}
        </>
      ) : support === "homeScreen" ? (
        <p className="hint">
          Auf iPhone und iPad gibt es Benachrichtigungen nur für Apps auf dem Home-Bildschirm: in Safari über
          „Teilen“ → „Zum Home-Bildschirm“ hinzufügen, Phoehnlix dort öffnen und hier einschalten.
        </p>
      ) : (
        <p className="hint">Dieser Browser unterstützt keine Benachrichtigungen.</p>
      )}
      {info && <p className="success">{info}</p>}
      {error && <p className="error">{error}</p>}
    </section>
  );
}
