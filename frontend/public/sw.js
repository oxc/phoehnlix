// Service worker: shows the push notifications about new readings (src/push.rs).
// Plain JavaScript, served as is from /sw.js so that its scope is the whole app.

const number = (value, digits) =>
  value.toLocaleString("de-DE", { minimumFractionDigits: digits, maximumFractionDigits: digits });

const dateTime = new Intl.DateTimeFormat("de-DE", {
  weekday: "short",
  day: "2-digit",
  month: "2-digit",
  hour: "2-digit",
  minute: "2-digit",
});

/** "Fett 18,3 % · Wasser 57,1 % · Muskel 41,2 % · BMI 24,1 · 2.150 kcal" */
function details(m) {
  const fat = m.bodyFatPercent != null && `Fett ${number(m.bodyFatPercent, 1)} %`;
  const water = m.bodyWaterPercent != null && `Wasser ${number(m.bodyWaterPercent, 1)} %`;
  const muscle = m.muscleMassPercent != null && `Muskel ${number(m.muscleMassPercent, 1)} %`;
  const kcal = m.metabolicRate != null && `${number(m.metabolicRate, 0)} kcal`;
  const bmi = m.bodyMassIndex != null && `BMI ${number(m.bodyMassIndex, 1)}`;
  const bia = [fat, water, muscle, kcal].filter(Boolean);
  if (m.implausible && bia.length > 0) {
    // As in the table: the weight is right, the body composition is not.
    return [bmi, `(${bia.join(" · ")}, unplausibel)`].filter(Boolean).join(" · ");
  }
  return [fat, water, muscle, bmi, kcal].filter(Boolean).join(" · ");
}

function notification(message) {
  const m = message.measurement;
  const weight = `${number(m.weight, 1)} kg`;
  const lines = [];
  // The bridge may deliver a reading late; then say when it was taken.
  if (Date.now() - new Date(m.timestamp).getTime() > 60 * 60 * 1000) {
    lines.push(`Gemessen ${dateTime.format(new Date(m.timestamp))}`);
  }
  if (message.kind === "unassigned") {
    lines.push("Konnte niemandem zugeordnet werden. Tippen, um sie zuzuordnen.");
    return { title: `Messung ohne Zuordnung · ${weight}`, body: lines.join("\n"), tag: "unassigned" };
  }
  let title = `Neue Messung · ${weight}`;
  if (message.previousWeight != null) {
    const change = Math.round((m.weight - message.previousWeight) * 10) / 10;
    const sign = change > 0 ? "+" : change < 0 ? "−" : "±";
    title += ` (${sign}${number(Math.abs(change), 1)} kg)`;
  }
  const text = details(m);
  if (text) lines.push(text);
  return { title, body: lines.join("\n"), tag: "measurement" };
}

self.addEventListener("install", () => self.skipWaiting());
self.addEventListener("activate", (event) => event.waitUntil(self.clients.claim()));

self.addEventListener("push", (event) => {
  let message;
  try {
    message = event.data.json();
  } catch {
    return;
  }
  const { title, body, tag } = notification(message);
  event.waitUntil(
    self.registration.showNotification(title, {
      body,
      tag,
      renotify: true,
      icon: "/icon-192.png",
      badge: "/badge-96.png",
      timestamp: new Date(message.measurement.timestamp).getTime(),
      data: { url: "/" },
    }),
  );
});

self.addEventListener("notificationclick", (event) => {
  event.notification.close();
  const url = new URL(event.notification.data?.url ?? "/", self.location.origin).href;
  event.waitUntil(
    (async () => {
      const windows = await self.clients.matchAll({ type: "window", includeUncontrolled: true });
      for (const client of windows) {
        if (new URL(client.url).origin === self.location.origin) {
          await client.focus();
          return client.navigate(url);
        }
      }
      return self.clients.openWindow(url);
    })(),
  );
});
