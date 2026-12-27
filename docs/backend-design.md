# Hi-Lo Backend

A single Rust binary (`hilo-server`) that serves the SPA, a small HTTP API and one WebSocket per
browser tab.

## Crates

- **hilo-engine**: the rules. `Game::new(players, deck_strategy, rng)` deals; `Game::apply(seat,
  action)` either returns events and commits, or returns a `RuleError` and changes nothing. No I/O,
  so it is tested exhaustively, including property tests over random games.
- **hilo-protocol**: every type that crosses the wire. `ts-rs` exports them to
  `frontend/src/generated/`, so the frontend can't drift from the server.
- **hilo-server**: axum, room actors and SQLite.

## Rooms are actors

Every room is one tokio task that owns its state (`RoomState`: members, lobby status, current game).
HTTP handlers and WebSocket connections send it messages, which it handles one at a time.
Concurrent joins, simultaneous face-up selection and so on can't race, which was the main
source of bugs in the old Redis read-modify-write design.

After every change the actor:

1. bumps `version`,
2. queues a snapshot for the persister (one background task, one SQLite transaction per batch,
   latest write per room wins, never overwrites a newer version),
3. sends each connection its own `snapshot` (lobby + that player's view of the game).

Rooms with no connections are unloaded after `ROOM_IDLE_UNLOAD_SECS` and transparently reloaded
from SQLite on the next request. Rooms survive restarts; graceful shutdown flushes every room.

## Identity

`POST /api/rooms/{id}/join` returns `{roomId, playerId, token}`. The token (32 random bytes) is the
only credential; it is never broadcast. The browser keeps it in `localStorage`
(`hilo:session:<roomId>`) and presents it when opening the socket.

## Presence

A player may have several sockets (tabs). They are *connected* while at least one is open.

Mobile browsers close the socket (or freeze the page) as soon as the tab is in the background,
for example while the player switches to a messaging app to send the invite link. Being offline
for a few minutes must therefore never cost anyone their seat:

- **Lobby seats.** A player whose last socket closes keeps their seat, and their ready flag, for
  `LOBBY_GRACE_SECS` (15 minutes). Each disconnect starts a numbered grace timer, so a stale
  timer can never remove someone who came back.
- **Games.** Nobody is ever removed for disconnecting: they are marked offline and can return.
  Leaving is allowed in the lobby and from the results screen of a finished game ("Back to
  Menu"), never mid-game.
- **Closing.** A room is deleted as soon as its last member leaves (leave, removed, or seat
  expired), and when nobody has had a connection open for `LOBBY_GRACE_SECS`, in a game too.
  The latter also holds for a room that was unloaded from memory: one whose last change is older
  than the grace period is deleted instead of loaded. Afterwards the room id answers 404 /
  `rejected {code: "room_not_found"}`, and the client goes to the home page with "That room has
  closed." The server acks a `leave` before closing that player's sockets.
- **Starting.** Every non-leader must be ready, online or not, and there must be at least two
  players. Offline players who are ready are dealt in. Players are assumed to be talking to each
  other, so instead of automatic rules the leader can remove anyone holding things up (`kick`,
  lobby only); the removed player's sockets get `rejected {code: "removed"}`.
- **Leadership.** If the leader has been offline for `LEADER_HANDOFF_SECS` (3 minutes) while the
  lobby is waiting, the first connected member becomes leader (moved to the front of the list,
  ready flag cleared); the old leader keeps their seat as an ordinary player. If nobody else is
  connected at that moment, the handoff happens as soon as someone connects. Explicitly leaving
  hands over at once.

The keepalive (`PING_INTERVAL_SECS` / `CLIENT_TIMEOUT_SECS`) only detects dead sockets. The
client reconnects forever with backoff, and immediately when the tab becomes visible again
(`visibilitychange`, `pageshow`, `online`); a socket that looks open but has been silent for
longer than a ping interval at that point is replaced straight away.

## HTTP

| Method | Path | Result |
|---|---|---|
| `POST` | `/api/rooms` | `{roomId}` |
| `GET` | `/api/rooms/{id}` | `{exists, status, playerCount, joinable}` |
| `POST` | `/api/rooms/{id}/join` | body `{name?}` → `{roomId, playerId, token}`; 404 `room_not_found`, 409 `game_in_progress` / `room_full` |
| `GET` | `/health` | `{status: "ok"}` (also checks the database) |

Everything else falls back to the SPA's `index.html`.

## WebSocket protocol

`GET /ws?room=<id>&token=<token>`. JSON text frames, tagged by `t`.

Server → client:

- `welcome {roomId, playerId}`: first message on a good connection.
- `snapshot {version, lobby, game}`: full state for this player. Sent on connect and after
  every change. Versions only increase within a room; the client ignores anything older than
  what it has.
- `ack {id, ok, error}`: the result of a command. The snapshot reflecting a successful command is
  always sent **before** its ack.
- `ping`: every `PING_INTERVAL_SECS`; reply `pong`. Clients silent for `CLIENT_TIMEOUT_SECS` are
  dropped.
- `rejected {error}`: bad room or token; the socket then closes with code 4001 and the client
  must not retry.

Client → server: `cmd {id, cmd}` and `pong`. Commands: `setReady`, `setName`, `leave`, `kick
{playerId}` and `start {deckStrategy}` (leader only, lobby only), `selectFaceUp {cardIds}`, `play {cardIds}`, `playFaceDown {slot}`,
`pickUp {faceUpCardIds}`, `playAgain`.

There is no "rejoin" step: reconnecting is just opening the socket again, and the first snapshot
is the complete state.

## Persistence

SQLite (WAL) table `rooms(id, version, updated_at, data)`, where `data` is the serialized
`RoomState`. Rooms untouched for `ROOM_RETENTION_SECS` are purged hourly.
