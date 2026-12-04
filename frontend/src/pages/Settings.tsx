import { useEffect, useState } from "react";
import { deletePasskey, describeError, getPasskeys, logout, registerPasskey, type Passkey } from "../api";
import { formatDate } from "../format";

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

      <section className="card">
        <h2>Abmelden</h2>
        <p>Meldet dich auf diesem Gerät ab. Dein Passkey bleibt erhalten.</p>
        <button
          onClick={async () => {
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
