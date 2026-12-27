# Docker Deployment

One container: the Rust `hilo-server` binary serving the built frontend, with its SQLite database
on a mounted volume. No Redis.

## Quick start

```bash
./app.sh up        # build the image and start it on http://localhost:3000
./app.sh logs      # follow logs
./app.sh down      # stop
```

## Publishing

```bash
docker login
./app.sh push      # builds linux/amd64, tags :latest and :<server crate version>, pushes
```

Then on the host: `docker compose pull && docker compose up -d`.

## Configuration

`app.sh` / `docker-compose.yml`:

- `HILO_DATA_PATH`: host directory for `hilo.db` (default `/var/usr/hilo`, mounted at `/data`).
  The container runs as uid 1001, which must be able to write it; `./app.sh up` sets that up.
- `HILO_PORT`: host port (default `3000`).
- `RUST_LOG`: log filter (default `hilo_server=info,tower_http=warn`).
- `DOCKER_USER`: Docker Hub account for the image name (auto-detected from `docker info`).

The server's own settings (grace periods, retention, keepalive) are listed in the README and can be
added under `environment:` in `docker-compose.yml`.

## Commands

| Command | Description |
|---------|-------------|
| `./app.sh up` | Build and start (default) |
| `./app.sh down` | Stop and remove the container |
| `./app.sh restart` | Restart |
| `./app.sh rebuild` | Rebuild and recreate |
| `./app.sh logs` | Follow logs |
| `./app.sh status` | Container status |
| `./app.sh shell` | Shell in the container |
| `./app.sh push` | Build, tag and push to Docker Hub |
| `./app.sh clean` | Remove container and images |

## Health check

The image's `HEALTHCHECK` runs `hilo-server healthcheck`, which requests `/health`; that endpoint
also checks the database.

## Upgrading from the Node/Redis version

The Rust server doesn't read the old Redis data. Rooms and games in progress at the time of the
switch are lost; that's expected. The old `redis` container and its data can be removed.

## Backups

Rooms are short-lived, but if wanted: `sqlite3 /var/usr/hilo/hilo.db ".backup hilo-backup.db"`
works while the server is running (WAL mode).
