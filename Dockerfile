# Hi-Lo game server: Rust backend serving the built React frontend.
# Build with: docker build --platform linux/amd64 -t hilo .

# Stage 1: frontend static assets
FROM node:22-alpine AS frontend
WORKDIR /app/frontend
COPY frontend/package.json frontend/package-lock.json ./
RUN npm ci
COPY frontend/ ./
RUN npm run build

# Stage 2: server binary
FROM rust:1-bookworm AS server
WORKDIR /app
COPY Cargo.toml Cargo.lock ./
COPY crates/ ./crates/
RUN --mount=type=cache,target=/usr/local/cargo/registry \
    --mount=type=cache,target=/app/target \
    cargo build --release --locked -p hilo-server && \
    cp target/release/hilo-server /usr/local/bin/hilo-server

# Stage 3: runtime
FROM debian:bookworm-slim
RUN useradd --system --uid 1001 --create-home --home-dir /home/hilo hilo && \
    mkdir -p /data && chown hilo /data
COPY --from=server /usr/local/bin/hilo-server /usr/local/bin/hilo-server
COPY --from=frontend /app/frontend/dist /app/public

ENV PORT=3000 \
    STATIC_DIR=/app/public \
    DATABASE_PATH=/data/hilo.db

USER hilo
VOLUME /data
EXPOSE 3000

HEALTHCHECK --interval=30s --timeout=3s --start-period=5s --retries=3 \
  CMD ["hilo-server", "healthcheck"]

CMD ["hilo-server"]
