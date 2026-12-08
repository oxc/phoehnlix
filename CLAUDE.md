# CLAUDE.md

This file provides guidance to Claude Code (claude.ai/code) when working with code in this repository.

## What this is

Phoehnlix is a self-hosted replacement backend for Soehnle "Web Connect" body-composition scales (the vendor cloud is gone). The scale's bridge sends readings over HTTP. Phoehnlix stores them, calculates BIA body-composition values (fat, water, muscle, BMI, metabolic rate) for the matching user profile, and shows them in a web dashboard.

A single Rust binary (axum, sqlx/SQLite) with an embedded TypeScript React frontend. It replaces the original Kotlin/Ktor implementation, which is kept on the `wip` branch. Read the Kotlin originals with `git show wip:<path>`, e.g. `wip:phoehnlix-dataservice/src/main/kotlin/de/esotechnik/phoehnlix/dataservice/WebConnectProtocol.kt` or `wip:phoehnlix-apiservice/src/main/kotlin/de/esotechnik/phoehnlix/apiservice/bia.kt`.

## Commands

```sh
cd frontend && npm install && npm run build && cd ..   # needed before a release build and for the frontend test
cargo test                                             # unit + integration tests
cargo clippy --all-targets
cargo run -- --config config.toml                      # serve; see config.example.toml
cargo run -- --config config.toml users                # list users and passkey counts
cargo run -- --config config.toml invite <user-id>     # registration link (7 days); `invite --new` creates a user
PHOEHNLIX_TEST_DB=phoehnlix.sqlite cargo test --test golden -- --nocapture   # compare with a real database
cd frontend && npm run dev                             # Vite on :5173, proxies /api to 127.0.0.1:8080
docker build -t phoehnlix:rust . && docker save phoehnlix:rust -o target/phoehnlix_rust.tar   # image for zilux
```

Production runs as a Proxmox OCI container on zilux (static binary on distroless, config at `/etc/phoehnlix/config.toml`, SQLite in `/var/lib/phoehnlix`). haproxy on connlux sends `phoehnlix.obeliks.de` to the app port and the scale's `bridge1.soehnle.de` to the bridge port. The process is PID 1 there, so it must keep handling SIGTERM.

For frontend development, run the backend with `public_url = "http://localhost:5173"`.

## Things that must not break

- **Bridge replies stay byte-identical.** The bridge firmware cannot be changed. `src/protocol.rs` tests replay real requests and replies of the original Soehnle server. The bridge sends `GET /devicedataservice/dataservice?data=<68 hex>`, sometimes with an absolute proxy-style URL. Registering a scale to a bridge (request byte 13 = 0xfa) needs a reply whose format is unknown; don't experiment with it on the working bridge.
- **The schema is the one Exposed created** (`src/schema.sql`), so the Kotlin and Rust versions can share a database during the switch-over. Timestamps are UTC TEXT in Exposed's `YYYY-MM-DD HH:MM:SS.SSS` format; keep it, because the unique index on (scale, timestamp, weight) compares the text. Enums are stored as ordinals. Tables added by the Rust version (WebauthnUsers, Passkeys, Sessions, Invites, PushKey, PushSubscriptions) are appended to `schema.sql`; the one added column, `Measurements.deleted_at`, is added in `db.rs` at startup. Deleting a reading only sets `deleted_at` (undo, and a resent reading stays a duplicate), so every query on Measurements must filter `deleted_at IS NULL`.
- **`src/bia.rs` reproduces the stored Kotlin results exactly** (f32 constants, Java half-up rounding, ages from birthdays in `birthday_utc_offset`). The golden test checks this against a real database.

## Architecture

- One binary, two listeners: the bridge endpoint (`src/bridge.rs`, LAN only, no auth) and the web app (`src/app.rs`: `/api` plus the frontend, behind the reverse proxy).
- `src/db.rs`: storing readings, matching them to a profile (the one profile on the scale whose average of the last 5 weights is within 5 kg), BIA snapshot per measurement. A user's profile id is the user id.
- `src/auth.rs`: passkeys only (webauthn-rs, usernameless). No sign-up; users come from `invite`. Registration overrides webauthn-rs's `residentKey: "discouraged"` with `required`, because usernameless login only finds discoverable credentials. Sessions are random tokens in an HttpOnly cookie, stored as SHA-256, 180 days, extended on `GET /api/auth/session`. State-changing requests with a foreign `Origin` get 403.
- `src/api.rs`: profile, measurements, manual assign / unassign of readings, and delete / restore of one's own readings and of unassigned ones on one's scales.
- `src/push.rs`: Web Push about new readings (to the owner, or for an unassigned reading to everyone on that scale), sent in the background after the bridge reply. The VAPID key is generated into the DB on first start; no push-service account. Subscriptions are only accepted for known push services. `frontend/public/sw.js` turns the JSON message into the German notification text; the settings page has the per-device toggle. iOS needs the app on the home screen (`manifest.webmanifest`).
- `src/web.rs`: serves `frontend/dist`, embedded via rust-embed in release builds (read from disk at runtime in debug builds), with SPA fallback to `index.html`.
- `frontend/`: React 19 + TypeScript, no router or UI library, hand-written SVG chart, German UI. Any 401 from the API shows the login page.

## Configuration

`config.example.toml` is the template. Local configs (`config.toml`, and the Kotlin version's `phoehnlix*.conf`) contain secrets or deployment details; never commit them. The same goes for `rawdata/` and the local `*.sqlite`/`*.sql` dumps (all gitignored).

## Conventions

- Commit messages are Conventional Commits (`feat:`, `chore:`, …).
- `cargo fmt` for Rust.
