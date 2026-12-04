# CLAUDE.md

This file provides guidance to Claude Code (claude.ai/code) when working with code in this repository.

## What this is

Phoehnlix is a self-hosted replacement backend for Soehnle "Web Connect" body-composition scales (the vendor cloud is gone). The scale's bridge sends readings over HTTP. Phoehnlix stores them, calculates BIA body-composition values (fat, water, muscle, BMI, metabolic rate) for the matching user profile, and shows them in a web dashboard with Google login.

Kotlin throughout: Ktor 2 servers on the JVM, a Kotlin/JS React + MUI frontend, and Exposed for persistence (PostgreSQL or SQLite).

## Rust rewrite (`rust/`)

The Kotlin code is being replaced by a single Rust binary (axum, sqlx/SQLite) plus a TypeScript SPA. The Kotlin code stays as the reference until the switch-over. Plan: (1) bridge endpoint ✔, (2) REST API with passkey login and session cookies ✔, (3) Vite + React + TS frontend embedded in the binary ✔, (4) run side by side on zilux, then switch.

- Replies to the bridge must stay byte-identical: the bridge firmware cannot be changed. `src/protocol.rs` tests replay real requests and replies of the original Soehnle server.
- The schema is the one Exposed created (`src/schema.sql`), so both versions can share a database. Timestamps are UTC TEXT in Exposed's `YYYY-MM-DD HH:MM:SS.SSS` format; keep it, because the unique index compares the text.
- `src/bia.rs` reproduces the stored Kotlin results exactly (f32 constants, Java half-up rounding). Check against a real database with `PHOEHNLIX_TEST_DB=../phoehnlix.sqlite cargo test --test golden -- --nocapture`.
- One binary, two listeners: the bridge endpoint (LAN only, no auth) and the web app (`/api`, behind the reverse proxy). Login is passkeys only (`src/auth.rs`, webauthn-rs, usernameless); no sign-up: `phoehnlix --config c.toml invite <user-id>|--new` prints a registration link, `users` lists users. Sessions are random tokens in an HttpOnly cookie, stored as SHA-256. A user's profile id is the user id.
- Tables added by the Rust version (WebauthnUsers, Passkeys, Sessions, Invites) are appended to `schema.sql`; the Kotlin version ignores them.
- Registration overrides webauthn-rs's `residentKey: "discouraged"` with `required`: login is usernameless and only finds discoverable credentials.
- Frontend: `rust/frontend/` (React 19, TypeScript, no router or UI library, hand-written SVG chart; German UI). `npm run build` there before `cargo build --release`, which embeds `frontend/dist` via rust-embed (`src/web.rs`, SPA fallback to `index.html`); debug builds read `dist` from disk at runtime. For development, run the backend with `public_url = "http://localhost:5173"` and `npm run dev`, which proxies `/api` to `127.0.0.1:8080`. Any 401 from the API shows the login page.
- `cd rust && cargo test` (the frontend test needs a built `frontend/dist`), `cargo clippy --all-targets`, `cargo run -- --config config.toml` (see `config.example.toml`).

## Commands (Kotlin)

Gradle wrapper, multi-module build (`settings.gradle.kts`). Versions are in `gradle.properties`.

```sh
./gradlew build                                   # build + test everything
./gradlew :phoehnlix-util:jvmTest                 # tests of one multiplatform module (TestNG)
./gradlew :phoehnlix-util:jvmTest --tests 'de.esotechnik.phoehnlix.util.NumbersKtTest'
./gradlew :phoehnlix-full:run --args="-config=$PWD/phoehnlix.conf"   # all three services on :8080
./gradlew :phoehnlix-frontend:jsBrowserDevelopmentRun --continuous   # webpack dev server on :9000
./gradlew :phoehnlix-full:publishImage            # Ktor/Jib docker image (arm64, needs DOCKER_HUB_USERNAME/PASSWORD)
```

There are very few tests (only `NumbersKtTest`).

## Configuration

Each service is a Ktor `EngineMain` app. Its `application.conf` lists only `ktor.application.modules`. The runtime settings come from an external HOCON file passed with `-config=`. That file starts with `include "application"` and defines a `phoehnlix { ... }` block:

- `apiUrl`: base URL of the API. The dataservice uses it to forward readings, and the frontend uses it in the browser.
- `apiKey`, `jwtSecret` (the apiservice refuses to start without it), `corsHosts` (a list; required).
- `database { url, user, password }`: a JDBC URL. `jdbc:postgresql:` and `jdbc:sqlite:` both work. The schema is created or migrated at startup (`Database.setupSchema()`).
- `googleOAuth { clientId, clientSecret }`

The root `phoehnlix*.conf` files are local deployment configs that contain secrets. `phoehnlix.conf` is gitignored. Do not commit any of them. The same goes for `rawdata/` and the local `*.sqlite`/`*.sql` dumps.

In the docker image the config is read from `/etc/phoehnlix/phoehnlix.conf`.

## Architecture

The modules form a dependency chain. `phoehnlix-full` is the deployable that runs all three Ktor modules in one Netty server (see `phoehnlix-full/src/main/resources/application.conf`). Each service can also run on its own.

- **phoehnlix-platform**: `java-platform` BOM that pins every library version. Every other module applies it as `enforcedPlatform`, so dependency declarations elsewhere have **no versions**. Add new libraries' versions here.
- **phoehnlix-util**: multiplatform (jvm+js) number and byte helpers.
- **phoehnlix-common**: the same helpers plus `ktor/forwardedFor.kt` (`setupForwardedFor()`, which every service calls). It duplicates util's code, so keep both in sync or consolidate them.
- **phoehnlix-api**: multiplatform `@Serializable` DTOs shared by server and browser (`api/model/*`: `MeasurementData`, `Profile`, `ProfileDraft`, auth tokens, Google login types).
- **phoehnlix-apiclient**: multiplatform Ktor-client `ApiClient` for the REST API. The dataservice uses it on the JVM and the frontend uses it in JS.
- **phoehnlix-dataservice**: emulates `bridge1.soehnle.de`. The bridge sends `GET /devicedataservice/dataservice?data=<68 hex chars>`, sometimes with an absolute proxy-style URL, which is why the routes are registered twice. `WebConnectProtocol` validates the CRC and decodes request type `0x24` measurements (bridge/scale id, timestamp since 2010-01-01, weight, imp50/imp5 impedances). The reading is POSTed to the apiservice through `ApiClient`. Other request types get canned, signed hex responses.
- **phoehnlix-apiservice**: the REST API under `/api`.
  - `apiservice.kt` holds the routes:
    - `/profile/{id|me}`, with `/measurements`, `/import` (CSV) and `/recalculate`
    - `POST /measurement`, which is unauthenticated (TODO: API key)
    - `/login/google`
    - `/login/shibboleth`, a fake dev login that issues a JWT for any profile id
  - Auth uses JWTs signed with `jwtSecret` (`auth/jwt.kt`) and Google OAuth (`auth/google.kt`).
  - Persistence uses the Exposed DAO in `data/schema.kt`: Scales, Users, GoogleAccounts, Profiles, ProfileScales, Measurements.
  - `data/dataservice.kt` `insertNewMeasurement` finds or creates the Scale by serial and picks the matching connected profile by weight and time (`findMatchingProfile`). It then calculates the BIA results (`bia.kt`, `BodyCompositionHelper.kt`) and stores a snapshot of the profile data with the measurement.
- **phoehnlix-frontend**: multiplatform.
  - `jsMain` is the React app (kotlin-wrappers React, React Router, MUI, Chart.js through hand-written/dukat `externals/`). Its entry point is `main.kt`, its routes are in `routes.kt`, and the pages are `LoginPage`, `IndexPage` and `dashboard/*`.
  - `jvmMain` is a Ktor module that serves an HTML shell. The shell passes `apiUrl` and `googleClientId` to the JS through `data-*` attributes on `#root`.
  - Deep links redirect to `/#!/path`.
  - `jvmProcessResources` bundles the `jsBrowserProductionWebpack` output into the jar under `de/esotechnik/phoehnlix/frontend/static/js`.
  - During development, `/?jsUrl=http://localhost:9000/phoehnlix-frontend.js` points the shell at the webpack dev server instead.
  - Webpack tweaks are in `webpack.config.d/`.

## Conventions

- Package root: `de.esotechnik.phoehnlix`.
- Commit messages are Conventional Commits (`feat:`, `chore:`, …).
- Kotlin code style is `official`, with 2-space indentation.
