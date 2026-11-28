# syntax=docker/dockerfile:1.7
# Image de production du backend Rust (multi-étapes).

# --- Compilation -------------------------------------------------------------
FROM rust:1-slim-bookworm AS builder
WORKDIR /build
# Dossiers copiés avec leur propriétaire dans l'image finale (sans shell) : les
# volumes montés dessus en héritent. Copies des vidéos des favoris ; comptes et
# pont du broker MQTT intégré, lisibles par le groupe (conteneur Mosquitto).
RUN mkdir -p /out/videos /out/mosquitto && chmod 750 /out/mosquitto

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

# --- FFmpeg minimal (détection de mouvement) ---------------------------------
# Binaire statique (musl) limité au nécessaire : lecture RTSP du flux relayé
# par MediaMTX, décodage H.264 / H.265 / MJPEG, mise à l'échelle et sortie
# d'images PPM. Quelques Mo au lieu d'une distribution FFmpeg complète.
FROM alpine:3.24 AS ffmpeg
ARG FFMPEG_VERSION=9.0.2
# Somme de contrôle de l'archive officielle (signature GPG vérifiée à l'ajout).
ARG FFMPEG_SHA256=8c3850283eb25fa026482078a04051e0be17347b09ef81a0849bec15a96e002e
RUN apk add --no-cache build-base nasm curl xz
WORKDIR /src
RUN curl -fsSL -o ffmpeg.tar.xz "https://ffmpeg.org/releases/ffmpeg-${FFMPEG_VERSION}.tar.xz" \
    && echo "${FFMPEG_SHA256}  ffmpeg.tar.xz" | sha256sum -c - \
    && tar -xJf ffmpeg.tar.xz --strip-components=1 && rm ffmpeg.tar.xz
RUN ./configure --prefix=/opt/ffmpeg \
        --enable-static --disable-shared --extra-ldflags=-static --pkg-config-flags=--static \
        --disable-autodetect --disable-everything --disable-doc --disable-debug \
        --disable-ffplay --disable-ffprobe --disable-avdevice \
        --enable-protocol=file,pipe,tcp,udp,rtp \
        --enable-demuxer=rtsp,rtp,sdp \
        --enable-parser=h264,hevc,mjpeg \
        --enable-decoder=h264,hevc,mjpeg \
        --enable-filter=fps,scale,format,null \
        --enable-encoder=ppm \
        --enable-muxer=image2pipe \
    && make -j"$(nproc)" && make install && strip /opt/ffmpeg/bin/ffmpeg

# --- Exécution ---------------------------------------------------------------
# Distroless : glibc + certificats, sans shell ni gestionnaire de paquets,
# exécution sous un utilisateur non privilégié.
FROM gcr.io/distroless/cc-debian12:nonroot
WORKDIR /app
COPY --from=builder /build/target/release/smart-home-backend /app/smart-home-backend
COPY --from=ffmpeg /opt/ffmpeg/bin/ffmpeg /usr/local/bin/ffmpeg
COPY seed /app/seed
COPY --from=builder --chown=65532:65532 /out/videos /data/videos
COPY --from=builder --chown=65532:65532 /out/mosquitto /data/mosquitto
ENV BIND_ADDR=0.0.0.0:8080 \
    SEED_FILE=/app/seed/initial-setup.json \
    SAVED_VIDEOS_DIR=/data/videos \
    MQTT_BROKER_CONFIG_DIR=/data/mosquitto \
    LOG_FORMAT=json
EXPOSE 8080
USER nonroot
HEALTHCHECK --interval=15s --timeout=5s --start-period=30s --retries=3 CMD ["/app/smart-home-backend", "healthcheck"]
ENTRYPOINT ["/app/smart-home-backend"]
