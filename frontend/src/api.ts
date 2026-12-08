// The JSON API of the Rust backend (src/api.rs, src/auth.rs).

import {
  startAuthentication,
  startRegistration,
  WebAuthnError,
  type PublicKeyCredentialCreationOptionsJSON,
  type PublicKeyCredentialRequestOptionsJSON,
} from "@simplewebauthn/browser";

export type Sex = "male" | "female";
export type ActivityLevel = "veryLow" | "low" | "normal" | "high" | "veryHigh";

export interface Profile {
  name: string;
  sex: Sex;
  /** YYYY-MM-DD */
  birthday: string;
  /** cm */
  height: number;
  activityLevel: ActivityLevel;
  /** kg */
  targetWeight: number | null;
}

export interface Measurement {
  id: number;
  /** RFC 3339, UTC */
  timestamp: string;
  weight: number;
  bodyFatPercent: number | null;
  bodyWaterPercent: number | null;
  muscleMassPercent: number | null;
  bodyMassIndex: number | null;
  metabolicRate: number | null;
  /** Fat, water, muscle and kcal are physically impossible (bad electrode contact). */
  implausible: boolean;
}

export interface Passkey {
  id: number;
  name: string;
  createdAt: string;
  lastUsedAt: string | null;
}

export interface Session {
  userId: number;
}

export class ApiError extends Error {
  constructor(
    readonly status: number,
    message: string,
  ) {
    super(message);
  }
}

/** Called on every 401, so that any page can fall back to the login page. */
let onUnauthorized: () => void = () => {};
export function setUnauthorizedHandler(handler: () => void) {
  onUnauthorized = handler;
}

export async function request<T>(method: string, path: string, body?: unknown): Promise<T> {
  const response = await fetch(`/api${path}`, {
    method,
    headers: body === undefined ? {} : { "Content-Type": "application/json" },
    body: body === undefined ? undefined : JSON.stringify(body),
    credentials: "same-origin",
  });
  if (!response.ok) {
    let message = `${response.status} ${response.statusText}`;
    try {
      message = (await response.json()).error ?? message;
    } catch {
      // not JSON
    }
    if (response.status === 401) {
      onUnauthorized();
    }
    throw new ApiError(response.status, message);
  }
  const text = await response.text();
  return (text ? JSON.parse(text) : undefined) as T;
}

/** Like `request`, but a 401 is an answer here, not a reason to show the login page. */
export async function currentSession(): Promise<Session | null> {
  const response = await fetch("/api/auth/session", { credentials: "same-origin" });
  if (response.status === 401) return null;
  if (!response.ok) throw new ApiError(response.status, "Sitzung konnte nicht geprüft werden");
  return response.json();
}

/** null until the profile has been filled in. */
export async function getProfile(): Promise<Profile | null> {
  try {
    return await request<Profile>("GET", "/profile");
  } catch (e) {
    if (e instanceof ApiError && e.status === 404) return null;
    throw e;
  }
}

export const putProfile = (profile: Profile) => request<Profile>("PUT", "/profile", profile);

export function getMeasurements(from?: Date): Promise<Measurement[]> {
  const query = from ? `?from=${encodeURIComponent(from.toISOString())}` : "";
  return request("GET", `/measurements${query}`);
}

export const getUnassigned = () => request<Measurement[]>("GET", "/measurements/unassigned");
export const assign = (id: number) => request<void>("POST", `/measurements/${id}/assign`);
export const unassign = (id: number) => request<void>("POST", `/measurements/${id}/unassign`);
/** One's own readings and unassigned ones on one's scales; undo with `restoreMeasurement`. */
export const deleteMeasurement = (id: number) => request<void>("DELETE", `/measurements/${id}`);
export const restoreMeasurement = (id: number) => request<void>("POST", `/measurements/${id}/restore`);

export const logout = () => request<void>("POST", "/auth/logout");
export const getPasskeys = () => request<Passkey[]>("GET", "/auth/passkeys");
export const deletePasskey = (id: number) => request<void>("DELETE", `/auth/passkeys/${id}`);

interface CeremonyStart<T> {
  ceremonyId: string;
  options: { publicKey: T };
}

/** Usernameless: the browser offers the passkeys it has for this site. */
export async function loginWithPasskey(): Promise<Session> {
  const start = await request<CeremonyStart<PublicKeyCredentialRequestOptionsJSON>>(
    "POST",
    "/auth/login/start",
  );
  const credential = await startAuthentication({ optionsJSON: start.options.publicKey });
  return request("POST", "/auth/login/finish", { ceremonyId: start.ceremonyId, credential });
}

/** With an invite token for a new device or user, without one for the logged-in user. */
export async function registerPasskey(name: string, invite?: string): Promise<Session> {
  const start = await request<CeremonyStart<PublicKeyCredentialCreationOptionsJSON>>(
    "POST",
    "/auth/register/start",
    { invite: invite ?? null },
  );
  const credential = await startRegistration({ optionsJSON: start.options.publicKey });
  return request("POST", "/auth/register/finish", {
    ceremonyId: start.ceremonyId,
    credential,
    name,
  });
}

/** A message for the user, in German like the rest of the UI. */
export function describeError(e: unknown): string {
  if (e instanceof WebAuthnError) {
    switch (e.code) {
      case "ERROR_CEREMONY_ABORTED":
        return "Abgebrochen.";
      case "ERROR_AUTHENTICATOR_PREVIOUSLY_REGISTERED":
        return "Dieser Passkey ist schon registriert.";
      default:
        return `Passkey-Fehler: ${e.message}`;
    }
  }
  if (e instanceof Error && e.name === "NotAllowedError") {
    return "Abgebrochen oder nicht erlaubt.";
  }
  if (e instanceof Error) return e.message;
  return String(e);
}
