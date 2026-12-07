import { useCallback, useEffect, useState, type ReactNode } from "react";
import { currentSession, describeError, getProfile, setUnauthorizedHandler, type Profile, type Session } from "./api";
import { Link, navigate, usePath } from "./router";
import { Dashboard } from "./pages/Dashboard";
import { Login } from "./pages/Login";
import { ProfilePage } from "./pages/ProfilePage";
import { Register } from "./pages/Register";
import { Settings } from "./pages/Settings";

type State =
  | { kind: "loading" }
  | { kind: "error"; message: string }
  | { kind: "loggedOut" }
  | { kind: "loggedIn"; session: Session; profile: Profile | null };

export function App() {
  const path = usePath();
  const [state, setState] = useState<State>({ kind: "loading" });

  const load = useCallback(async () => {
    try {
      const session = await currentSession();
      if (!session) {
        setState({ kind: "loggedOut" });
        return;
      }
      setState({ kind: "loggedIn", session, profile: await getProfile() });
    } catch (e) {
      setState({ kind: "error", message: describeError(e) });
    }
  }, []);

  useEffect(() => {
    // Any 401, e.g. an expired session, shows the login page instead of a page without data.
    setUnauthorizedHandler(() => setState({ kind: "loggedOut" }));
    load();
  }, [load]);

  const afterLogin = () => {
    if (path === "/register" || path === "/login") navigate("/", { replace: true });
    setState({ kind: "loading" });
    load();
  };

  // Also when logged in: an invite link may be for someone else on this device.
  if (path === "/register") {
    return withHeader(<Register onRegistered={afterLogin} />);
  }

  switch (state.kind) {
    case "loading":
      return withHeader(<main className="narrow">Lade …</main>);
    case "error":
      return withHeader(
        <main className="narrow">
          <p className="error">{state.message}</p>
          <button onClick={() => load()}>Nochmal versuchen</button>
        </main>,
      );
    case "loggedOut":
      return withHeader(<Login onLogin={afterLogin} />);
  }

  const { profile } = state;
  const setProfile = (p: Profile) => setState({ ...state, profile: p });

  let page;
  if (path === "/settings") {
    page = (
      <Settings
        onLogout={() => {
          navigate("/", { replace: true });
          setState({ kind: "loggedOut" });
        }}
      />
    );
  } else if (path === "/profile" || profile === null) {
    page = <ProfilePage key={profile ? "edit" : "new"} profile={profile} onSaved={setProfile} />;
  } else {
    page = <Dashboard profile={profile} />;
  }

  return withHeader(page, path);
}

/** The red bar of the old app, with the navigation once logged in. */
function withHeader(page: ReactNode, path?: string) {
  const link = (to: string, label: string) => (
    <Link to={to} className={path === to ? "active" : undefined}>
      {label}
    </Link>
  );
  return (
    <>
      <header>
        <Link to="/" className="brand">
          Phoehnlix
        </Link>
        {path !== undefined && (
          <nav>
            {link("/", "Verlauf")}
            {link("/profile", "Profil")}
            {link("/settings", "Einstellungen")}
          </nav>
        )}
      </header>
      {page}
    </>
  );
}
