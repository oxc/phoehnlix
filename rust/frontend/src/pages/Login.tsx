import { useState } from "react";
import { describeError, loginWithPasskey, type Session } from "../api";

export function Login({ onLogin }: { onLogin: (session: Session) => void }) {
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);

  const login = async () => {
    setBusy(true);
    setError(null);
    try {
      onLogin(await loginWithPasskey());
    } catch (e) {
      setError(describeError(e));
    } finally {
      setBusy(false);
    }
  };

  return (
    <main className="narrow">
      <h1>Phoehnlix</h1>
      <p>Melde dich mit deinem Passkey an.</p>
      <button className="primary large" onClick={login} disabled={busy}>
        {busy ? "Anmelden …" : "Mit Passkey anmelden"}
      </button>
      {error && <p className="error">{error}</p>}
      <p className="hint">
        Noch keinen Passkey? Du brauchst einen Einladungslink. Auf einem neuen Gerät kannst du dich
        auch mit dem Passkey von deinem Handy anmelden (QR-Code) und dann unter „Einstellungen“
        einen Passkey für dieses Gerät anlegen.
      </p>
    </main>
  );
}
