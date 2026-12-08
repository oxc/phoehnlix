// Push notifications about new readings on this device (src/push.rs, public/sw.js).

import { request } from "./api";

export type PushSupport =
  /** Service worker and Push API are there. */
  | "supported"
  /** iPhone/iPad: Web Push only works in an app added to the home screen. */
  | "homeScreen"
  | "unsupported";

const isIos = () =>
  /iPhone|iPad|iPod/.test(navigator.userAgent) ||
  // iPadOS reports itself as a Mac.
  (navigator.userAgent.includes("Macintosh") && navigator.maxTouchPoints > 1);

export function pushSupport(): PushSupport {
  if ("serviceWorker" in navigator && "PushManager" in window && "Notification" in window) return "supported";
  return isIos() ? "homeScreen" : "unsupported";
}

export function registerServiceWorker() {
  if (!("serviceWorker" in navigator)) return;
  navigator.serviceWorker.register("/sw.js").catch((e) => console.warn("service worker", e));
}

async function registration(): Promise<ServiceWorkerRegistration> {
  registerServiceWorker();
  return navigator.serviceWorker.ready;
}

/** This device's subscription, if notifications are on. */
export async function currentSubscription(): Promise<PushSubscription | null> {
  if (pushSupport() !== "supported") return null;
  return (await registration()).pushManager.getSubscription();
}

function base64UrlToBytes(value: string): Uint8Array<ArrayBuffer> {
  const base64 = value.replace(/-/g, "+").replace(/_/g, "/");
  const binary = atob(base64 + "=".repeat((4 - (base64.length % 4)) % 4));
  return Uint8Array.from(binary, (c) => c.charCodeAt(0));
}

const save = (subscription: PushSubscription) => request<void>("POST", "/push/subscriptions", subscription.toJSON());

/** Asks for permission and registers this device. Returns false if permission was refused. */
export async function enablePush(): Promise<boolean> {
  if ((await Notification.requestPermission()) !== "granted") return false;
  const { publicKey } = await request<{ publicKey: string }>("GET", "/push/key");
  const pushManager = (await registration()).pushManager;
  let subscription = await pushManager.getSubscription();
  // A subscription for another server key cannot be reused.
  if (subscription && !sameKey(subscription, publicKey)) {
    await subscription.unsubscribe();
    subscription = null;
  }
  subscription ??= await withTimeout(
    pushManager.subscribe({ userVisibleOnly: true, applicationServerKey: base64UrlToBytes(publicKey) }),
    // Without a reachable push service (e.g. Brave without Google services) this never ends.
    30_000,
    "Der Push-Dienst des Browsers antwortet nicht.",
  );
  await save(subscription);
  return true;
}

function withTimeout<T>(promise: Promise<T>, ms: number, message: string): Promise<T> {
  return Promise.race([
    promise,
    new Promise<never>((_, reject) => setTimeout(() => reject(new Error(message)), ms)),
  ]);
}

function sameKey(subscription: PushSubscription, publicKey: string): boolean {
  const key = subscription.options.applicationServerKey;
  if (!key) return false;
  const a = new Uint8Array(key);
  const b = base64UrlToBytes(publicKey);
  return a.length === b.length && a.every((byte, i) => byte === b[i]);
}

export async function disablePush(): Promise<void> {
  const subscription = await currentSubscription();
  if (!subscription) return;
  await request<void>("DELETE", "/push/subscriptions", { endpoint: subscription.endpoint });
  await subscription.unsubscribe();
}

/** Registers an existing subscription again, e.g. for the user who is now logged in. */
export async function resyncPush(subscription: PushSubscription): Promise<void> {
  await save(subscription);
}

/** Sends the latest reading to this device. */
export const sendTestPush = (subscription: PushSubscription) =>
  request<void>("POST", "/push/test", { endpoint: subscription.endpoint });
