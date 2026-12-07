# A static binary with the frontend embedded, on distroless/static (CA certs, tzdata, /tmp).
# Build:  docker build -t phoehnlix .
# Run:    the config is read from /etc/phoehnlix/config.toml, see config.example.toml.

FROM node:24-alpine AS frontend
WORKDIR /build/frontend
COPY frontend/package.json frontend/package-lock.json ./
RUN npm ci
COPY frontend ./
RUN npm run build

FROM rust:1-alpine AS backend
RUN apk add --no-cache musl-dev
WORKDIR /build
COPY Cargo.toml Cargo.lock ./
COPY src src
COPY tests tests
COPY --from=frontend /build/frontend/dist frontend/dist
RUN --mount=type=cache,target=/usr/local/cargo/registry \
    --mount=type=cache,target=/build/target \
    cargo build --release --locked && cp target/release/phoehnlix /phoehnlix

FROM gcr.io/distroless/static-debian12
COPY --from=backend /phoehnlix /usr/local/bin/phoehnlix
# Runs as root inside the container, like the Kotlin image did: the mounted
# /var/lib/phoehnlix and its SQLite files belong to the container's root.
EXPOSE 8080 8081
ENTRYPOINT ["/usr/local/bin/phoehnlix", "--config", "/etc/phoehnlix/config.toml"]
