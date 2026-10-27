# syntax=docker/dockerfile:1.7
# Image de production du backend Rust (multi-étapes).

# --- Compilation -------------------------------------------------------------
FROM rust:1-slim-bookworm AS builder
WORKDIR /build

# Dépendances compilées dans une couche dédiée (cache Docker).
COPY Cargo.toml Cargo.lock ./
RUN mkdir src && echo 'fn main() {}' > src/main.rs && echo '' > src/lib.rs \
    && cargo build --release --locked \
    && rm -rf src target/release/deps/smart_home* target/release/deps/libsmart_home* \
              target/release/smart-home-backend* target/release/.fingerprint/smart-home-backend-*

COPY src ./src
COPY migrations ./migrations
# touch : les horodatages des sources copiées peuvent précéder ceux du stub.
RUN touch src/lib.rs src/main.rs && cargo build --release --locked && strip target/release/smart-home-backend

# --- Exécution ---------------------------------------------------------------
# Distroless : glibc + certificats, sans shell ni gestionnaire de paquets,
# exécution sous un utilisateur non privilégié.
FROM gcr.io/distroless/cc-debian12:nonroot
WORKDIR /app
COPY --from=builder /build/target/release/smart-home-backend /app/smart-home-backend
COPY seed /app/seed
ENV BIND_ADDR=0.0.0.0:8080 \
    SEED_FILE=/app/seed/initial-setup.json \
    LOG_FORMAT=json
EXPOSE 8080
USER nonroot
HEALTHCHECK --interval=15s --timeout=5s --start-period=30s --retries=3 CMD ["/app/smart-home-backend", "healthcheck"]
ENTRYPOINT ["/app/smart-home-backend"]
