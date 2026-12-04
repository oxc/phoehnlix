import { useState } from "react";
import { describeError, putProfile, type ActivityLevel, type Profile } from "../api";

const ACTIVITY_LEVELS: [ActivityLevel, string][] = [
  ["veryLow", "Sehr niedrig – kaum Bewegung"],
  ["low", "Niedrig – wenig Bewegung"],
  ["normal", "Normal – etwas Sport"],
  ["high", "Hoch – regelmäßig Sport"],
  ["veryHigh", "Sehr hoch – Leistungssport"],
];

interface Props {
  profile: Profile | null;
  onSaved: (profile: Profile) => void;
}

export function ProfilePage({ profile, onSaved }: Props) {
  const [draft, setDraft] = useState({
    name: profile?.name ?? "",
    sex: profile?.sex ?? "female",
    birthday: profile?.birthday ?? "",
    height: profile?.height.toString() ?? "",
    activityLevel: profile?.activityLevel ?? "normal",
    targetWeight: profile?.targetWeight?.toString().replace(".", ",") ?? "",
  });
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [saved, setSaved] = useState(false);

  const set = <K extends keyof typeof draft>(key: K, value: (typeof draft)[K]) => {
    setDraft({ ...draft, [key]: value });
    setSaved(false);
  };

  const save = async (e: React.FormEvent) => {
    e.preventDefault();
    setBusy(true);
    setError(null);
    try {
      const target = draft.targetWeight.trim().replace(",", ".");
      const result = await putProfile({
        name: draft.name.trim(),
        sex: draft.sex,
        birthday: draft.birthday,
        height: Number(draft.height),
        activityLevel: draft.activityLevel,
        targetWeight: target ? Number(target) : null,
      });
      setSaved(true);
      onSaved(result);
    } catch (e) {
      setError(describeError(e));
    } finally {
      setBusy(false);
    }
  };

  return (
    <main className="narrow">
      <h1>{profile ? "Profil" : "Profil vervollständigen"}</h1>
      {!profile && (
        <p>Die Waage braucht diese Angaben, um Fett, Wasser und Muskeln aus deinen Messungen zu berechnen.</p>
      )}
      <form onSubmit={save}>
        <label>
          Name
          <input required value={draft.name} onChange={(e) => set("name", e.target.value)} />
        </label>
        <fieldset>
          <legend>Geschlecht</legend>
          <label className="radio">
            <input type="radio" checked={draft.sex === "female"} onChange={() => set("sex", "female")} />
            Weiblich
          </label>
          <label className="radio">
            <input type="radio" checked={draft.sex === "male"} onChange={() => set("sex", "male")} />
            Männlich
          </label>
        </fieldset>
        <label>
          Geburtstag
          <input type="date" required value={draft.birthday} onChange={(e) => set("birthday", e.target.value)} />
        </label>
        <label>
          Körpergröße (cm)
          <input
            type="number"
            inputMode="numeric"
            required
            min={50}
            max={250}
            value={draft.height}
            onChange={(e) => set("height", e.target.value)}
          />
        </label>
        <label>
          Aktivitätsgrad
          <select value={draft.activityLevel} onChange={(e) => set("activityLevel", e.target.value as ActivityLevel)}>
            {ACTIVITY_LEVELS.map(([value, label]) => (
              <option key={value} value={value}>
                {label}
              </option>
            ))}
          </select>
        </label>
        <label>
          Zielgewicht (kg, optional)
          <input
            inputMode="decimal"
            pattern="\d{2,3}([.,]\d)?"
            value={draft.targetWeight}
            onChange={(e) => set("targetWeight", e.target.value)}
          />
        </label>
        <button className="primary large" disabled={busy}>
          Speichern
        </button>
        {saved && <p className="success">Gespeichert. Die Änderungen gelten für neue Messungen.</p>}
        {error && <p className="error">{error}</p>}
      </form>
    </main>
  );
}
