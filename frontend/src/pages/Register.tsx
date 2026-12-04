import { useState } from "react";
import { describeError, registerPasskey, type Session } from "../api";
import { defaultPasskeyName } from "./Settings";

/** Opened from an invite link `/register#<token>`. */
export function Register({ onRegistered }: { onRegistered: (session: Session) => void }) {
  // Read once: the token is removed from the address bar after a successful registration.
  const [invite] = useState(() => window.location.hash.slice(1));
  const [name, setName] = useState(defaultPasskeyName);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);

  if (!invite) {
    return (
      <main className="narrow">
        <h1>Passkey anlegen</h1>
        <p className="error">Dieser Link ist unvollständig. Bitte öffne den Einladungslink noch einmal.</p>
      </main>
    );
  }

  const register = async (e: React.FormEvent) => {
    e.preventDefault();
    setBusy(true);
    setError(null);
    try {
      const session = await registerPasskey(name.trim() || defaultPasskeyName(), invite);
      onRegistered(session);
    } catch (e) {
      setError(describeError(e));
    } finally {
      setBusy(false);
    }
  };

  return (
    <main className="narrow">
      <h1>Willkommen bei Phoehnlix</h1>
      <p>
        Lege einen Passkey an. Damit meldest du dich künftig an, ohne Passwort: mit Fingerabdruck,
        Gesicht oder der Geräte-PIN.
      </p>
      <form onSubmit={register}>
        <label>
          Name des Geräts
          <input value={name} onChange={(e) => setName(e.target.value)} maxLength={100} />
        </label>
        <button className="primary large" disabled={busy}>
          {busy ? "Passkey wird angelegt …" : "Passkey anlegen"}
        </button>
      </form>
      {error && <p className="error">{error}</p>}
    </main>
  );
}
