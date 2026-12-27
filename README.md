# Hi-Lo Card Game

A real-time multiplayer card game: a Rust server (axum + WebSockets + SQLite) and a React frontend.

## Layout

```
hilo/
├── crates/
│   ├── engine/      # hilo-engine: pure game rules (no I/O), heavily tested
│   ├── protocol/    # hilo-protocol: wire types; generates frontend/src/generated/*.ts
│   └── server/      # hilo-server: HTTP + WebSocket server, room actors, SQLite persistence
├── frontend/        # React + Vite + Tailwind SPA
├── docs/            # Design notes and game rules
├── Dockerfile       # Builds frontend + server into one small image
└── docker-compose.yml
```

## Development

Prerequisites: Rust (stable, via `rustup`) and Node 22+.

```bash
# Server on :3000 (creates data/hilo.db)
cargo run -p hilo-server

# Frontend dev server on :5173, proxying /api and /ws to :3000
cd frontend && npm install && npm run dev
```

To serve the built frontend from the Rust server instead: `cd frontend && npm run build`, then
`cargo run -p hilo-server` serves `frontend/dist` automatically.

### Configuration (environment variables)

| Variable | Default | Meaning |
|---|---|---|
| `PORT` | `3000` | Listen port |
| `DATABASE_PATH` | `data/hilo.db` | SQLite file |
| `STATIC_DIR` | `frontend/dist` if present | Built SPA to serve |
| `LOBBY_GRACE_SECS` | `900` | How long a disconnected player keeps their lobby seat (in a game, seats are never lost), and how long a room with nobody connected stays open |
| `LEADER_HANDOFF_SECS` | `180` | How long the leader may be disconnected from the lobby before the first connected player becomes leader |
| `ROOM_IDLE_UNLOAD_SECS` | `600` | Unload rooms from memory after this long without connections |
| `ROOM_RETENTION_SECS` | `86400` | Delete rooms untouched for this long |
| `PING_INTERVAL_SECS` / `CLIENT_TIMEOUT_SECS` | `15` / `45` | WebSocket keepalive (dead-socket detection only; a dropped socket does not cost the player their seat) |
| `RUST_LOG` | `hilo_server=info,tower_http=warn` | Log filter |

### Tests

```bash
cargo test --workspace          # engine rules + property tests, protocol, server integration tests
cargo clippy --workspace --all-targets

cd frontend
npx vitest run                  # components, reducer, connection, page flows
npm run lint && npm run build
```

`cargo test -p hilo-protocol` regenerates the TypeScript types in `frontend/src/generated/`;
commit them when the protocol changes.

## How it works

See [docs/backend-design.md](docs/backend-design.md) for the architecture and wire protocol and
[docs/game-rules.md](docs/game-rules.md) for the rules.

## Deployment

`./app.sh push` builds the image and pushes it to Docker Hub. On the server (the `hilo` VM):
`docker compose pull && docker compose up -d`. Data lives in `HILO_DATA_PATH` (default
`/var/usr/hilo`), mounted at `/data`. See [DOCKER.md](DOCKER.md).
