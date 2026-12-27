# Hi-Lo: Audit and Rust Rewrite Plan

_Audit date: 2026-12-24, at commit a3553d7._

## 1. What exists today

| Part | Stack | Size | Notes |
|---|---|---|---|
| `backend/` | Express 4, Socket.IO 4, node-redis 4, winston | ~2.4k LOC | HTTP handles every change; Socket.IO only sends updates ("read-only") |
| `shared/` | TS types | ~400 LOC | Imported by backend and frontend |
| `frontend/` | React + Vite + Tailwind, socket.io-client | ~3k LOC | Context and reducers, `useSessionRejoin` hook |
| `client/` | TS CLI | ~1.2k LOC | Not in the npm workspaces and appears unmaintained |
| Deploy | Single Docker container plus Redis (docker-compose) | | One instance, so in-memory authority is an option |

Tests: 289 backend unit, 82 backend integration and 136 frontend tests, all passing. The integration tests use `redis-mock`. That mock runs every operation serially in one process, so **none of the concurrency bugs below can appear in the test suite**.

## 2. Findings

Severity: **P0** breaks the game for real users. **P1** is a correctness or security issue. **P2** is a robustness or quality issue.

### 2.1 State and concurrency (root cause of most "flaky" behaviour)

**P0: Every change is a read-modify-write on Redis with no locking.** `lobbyService.*`, `gameService.*` and the routes call `get`, mutate a JS object, then `set` the whole JSON blob. Concurrent requests overwrite each other.
I reproduced this against a real Redis 7 on 2026-12-24 by running the actual server and firing concurrent requests:
- **10 of 10** lobbies lost players when 6 players joined at once. Every join returned HTTP 200, but the lobby kept only some of them.
- **10 of 10** games stayed in `setup` forever when 3 players confirmed face-up cards at the same moment. Every request returned 200, but selections were overwritten, so `allPlayersReady` never became true.
- The same race applies to play/pickup (a double-click, or a heartbeat racing a request), ready/leave, and `allPlayersReady` followed by `startGamePlay`. That last pair can run twice and return 500 to a player whose selection had succeeded.

**P1: The game engine claims to be immutable but changes state in place.** It uses a shallow `{...state}` and `{...playerState}`, then `splice` and `push` on shared arrays (`gameEngine.ts:222-233, 377-404`). A validation error thrown partway through leaves the object half-changed. Today this only works because every request reloads from Redis.

**P2: Players are stored as a `Map` and serialized as an object.** Turn order comes from `Object.entries` and insertion order (`routes/game.ts:68`). It works, but only by accident.

### 2.2 WebSocket layer, server side

**P0: Stale `disconnect` events remove players who are still connected.** `handleDisconnect` (`lobbyHandlers.ts:142`) schedules removal after 30 s for whichever socket disconnects. It does not check whether that socket is still the player's current socket, or whether the player has other live sockets. Socket.IO detects a dead transport only after `pingInterval + pingTimeout`, about 45 s by default. A phone that reconnects quickly gets its new socket joined, then the old socket's `disconnect` fires and schedules removal 30 s later. Nothing cancels it, and the player is kicked from a lobby they are actively in. Closing one of two tabs does the same thing.

**P0: The heartbeat and recovery service is dead code.** `gameHeartbeat.ts` is never `initialize()`d or `startHeartbeat()`ed (grep shows no callers). It has 268 lines of unit tests, but recovery from dropped messages, which commit 23fd4bf claims to add, does not happen in production.

**P1: Broadcasts reach only one socket per player.** `broadcastGameState` (`routes/game.ts:504`) uses `break` after the first matching socket. A second tab, or a new socket while a stale one is still in the room, can miss every update. It also does 3 Redis reads per player per broadcast, one after another, inside the HTTP request.

**P1: The ordering of HTTP responses and WS pushes is undefined.** A change returns state over HTTP and also pushes `game:stateUpdate`, `game:turnChange` and `game:playerWon` as separate events. `turnChange` and `playerWon` duplicate data already in `stateUpdate`, and nothing orders them relative to each other.

**P1: No WebSocket auth.** `lobby:join` and `game:requestState` take `playerId` from the payload. All player IDs are public (they appear in `lobby.players` and as `otherPlayers` keys). **Any client can request any player's hand** with `game:requestState`, or play cards as another player over HTTP. One socket can also join any number of rooms, while `socket.data` keeps only the last one.

**P2: Every inbound and outbound socket payload is logged at `info`** (`socketLogger.ts`). That includes every player's full hand on each update. Socket CORS is `origin: '*'`.

**P2: Every `lobby:join` re-broadcasts `lobby:playerJoined`,** including every reconnect.

### 2.3 WebSocket layer, client side (`frontend/src/services/socket.ts` and friends)

**P0: Rooms are not rejoined after a reconnect on a cold page load.** The reconnect effect in `useSessionRejoin.ts:174-191` returns early when `resolvedLobbyId.current` is null. On a fresh load it is always null when the effect runs, because `performRejoin` is async. The effect depends only on `[playerId]`, so it never runs again. After any network blip the new socket is in no room and the client silently stops receiving updates. Server-side room membership does not survive a reconnect, and the client never re-emits `lobby:join`.

**P0: `SocketManager.connect()` can create duplicate sockets.** It returns early only when `socket.connected` is true. A call while the socket is still connecting or reconnecting calls `io()` again, and with a cached namespace that creates a **new Manager and socket**. Listeners registered by `LobbyProvider` and `GameProvider` stay on the old socket, while `joinSession` runs on the new one. Several code paths call `connect()` back to back: LobbyProvider on mount, LandingPage, JoinPage and `useSessionRejoin`.

**P1: Unsubscribe uses the wrong socket.** Every `onX()` returns `() => this.socket?.off(...)`, which unsubscribes from whatever socket is current at cleanup time, not the one the handler was added to. That leaks handlers.

**P1: `GameProvider`'s retry loop leaks listeners.** `setupListeners` re-schedules itself with `setTimeout` while disconnected and throws away the cleanup function returned by each retry. The effect's cleanup only clears the first timeout.

**P2: `connected` fires twice on reconnect** (`connect` plus manager `reconnect`), so the client joins twice.

**P2: `reconnect_failed` after 10 attempts leaves the user stuck** unless something calls `retryConnection()`.

### 2.4 Game rules versus `docs/game-rules.md`

**P1: No phase checks.** `playCards` and `pickupPile` never check `phase === 'playing'`, so a player can play during `setup`. `selectFaceUpCards` also changes `activePlayerId` during setup.

**P1: The bonus play rule is not implemented.** The rule: when a hand play empties your hand, you may add same-rank cards from face-up.

**P1: The face-up pickup is chosen automatically.** The rules let the player choose a rank. The engine always takes `faceUp[0]`'s rank (`gameEngine.ts:543`).

**P1: The first-turn rule is not enforced.** The first player must play their lowest non-special rank.

**P1: Duplicate cards in multi-deck games (5 or more players) break face-up selection.** The route maps cards to indices with `findIndex`, so two identical cards give the same index and the selection is rejected as "indices must be unique" (`routes/game.ts:217`). Cards need unique IDs.

**P1: A 10 played on an empty pile is reported as `play_cards`, not `blow_up`.** `gameService.ts:379` detects a blow-up by "pile went from non-empty to empty". The engine still grants the extra turn, so the UI and the state disagree.

**P2: `pickedUpPile` is inferred from hand size** (`gameService.ts:376`) instead of being returned by the engine.

### 2.5 Persistence and lifecycle

**P1: Active games have no TTL** (`REDIS_TTL_ACTIVE_GAME = 0`), and neither do the room↔game mappings. Lobbies expire after 2 h, after which their games lose player names and leak forever.

**P2: `cleanupStaleLobbies()` is a stub** that logs a warning every minute.

**P2: Redis is published on host port 6380 with no password** (docker-compose).

**P2: If Redis is down, every write silently does nothing.** The service "degrades gracefully" into a server that forgets everything.

### 2.6 Code quality

- Errors are matched on message strings to choose HTTP status codes. Any typo turns into a 500.
- UUID checks are duplicated, `console.*` is mixed with winston, and services are dynamically `import()`ed to dodge circular imports.
- Socket.IO room and socket data are typed as `any`.
- The CLI client is outside the workspaces and is probably broken.

## 3. Rewrite: target architecture

**Scope:** rewrite `backend/` and `shared/` in Rust. Keep the React frontend, but **replace its socket layer and session hook**. That layer has the most bugs, and the wire protocol changes anyway. Drop `client/`, or port it later as a Rust TUI over the same protocol.

### 3.1 Stack

- **axum + tokio**, using axum's built-in WebSocket support. **Drop Socket.IO.** Its extra features (rooms, transport fallback, its own reconnect logic) caused most of these bugs. A plain WS connection with a small typed JSON protocol is simpler to get right. The `socketioxide` crate exists, but it would carry the same semantics forward.
- **serde** for the protocol, and **ts-rs** to generate TS types for the frontend. That makes the Rust crate the single source of truth and replaces `shared/`.
- **tracing** for logs (payloads at `debug`, never hands at `info`). **proptest** for engine invariants.
- **Persistence:** Redis (`fred` or `redis-rs`) holds snapshots only, not as the live source of truth. Write a snapshot after each command and set TTLs on everything. SQLite via `sqlx` is an option if you'd rather drop Redis.

### 3.2 Concurrency model: one actor per room

Each lobby and its game is one tokio task that owns its state and handles commands from an `mpsc` channel **one at a time**. That removes every race in section 2.1 by construction, with no locks or `WATCH`/`MULTI`.

```
           ┌──────────── RoomRegistry (DashMap<RoomId, RoomHandle>) ───────────┐
HTTP ─────►│ create / join / rejoin  ─────► RoomHandle.send(Command, oneshot)  │
WS   ─────►│ play / pickup / select  ─────►        │                          │
           └───────────────────────────────────────┼──────────────────────────┘
                                                   ▼
                                    Room actor (owns Lobby + Option<Game>)
                                     • validate → engine::apply (pure)
                                     • version += 1, persist snapshot
                                     • push per-player view to each live conn
```

- Single-instance deploy, as today. Scaling out later means routing by room (sticky) rather than sharing state, which the actor model makes easy.
- On startup, rebuild rooms from Redis snapshots so a restart doesn't kill games in progress.
- Idle rooms shut themselves down: no connections and no commands for N minutes, then write a final snapshot, set a TTL and exit. This replaces the stub cleanup.

### 3.3 Identity and auth

- `POST /api/lobby/{id}/join` returns `{ playerId, sessionToken }`. The token is 128-bit random, stored in the room, kept in the client's localStorage and **never broadcast**. `playerId` remains a public display ID.
- Every command, HTTP or WS, is authorized by the token. The server derives `playerId` and `roomId` from it and never trusts either from a payload. This fixes the hand leak and impersonation.
- Restrict CORS to the configured origin.

### 3.4 WebSocket protocol (replaces every socket event)

One connection per tab at `GET /ws?token=…`. The server knows the room from the token, so **the client never has to "join a room" or re-join after reconnecting**. That removes the whole class of bugs in section 2.3.

```jsonc
// client → server
{ "t": "hello",   "lastVersion": 41 }                  // first frame on every (re)connect
{ "t": "cmd", "id": "c-17", "cmd": { "PlayCards": { "cardIds": [12, 40] } } }
{ "t": "cmd", "id": "c-18", "cmd": "PickUpPile" }
// server → client
{ "t": "snapshot", "version": 42, "view": { … } }      // full per-player view
{ "t": "ack",  "id": "c-17", "ok": true }              // or { ok:false, error:{ code, message } }
{ "t": "event", "version": 42, "event": { "BlewUp": { "reason": "Ten" } } }   // UI animation hints only
```

Rules:
1. **Versions only go up for each room.** Every state change sends exactly one `snapshot` per connection, in order, because a single writer (the actor) sends them through each connection's bounded queue. Clients drop any `version <= current`. A new game in the same room continues the count, so the "different game ID" special case disappears.
2. On `hello`, the server always sends the current snapshot. That gives recovery without any heartbeat broadcast.
3. Game commands use the WS with ack correlation IDs. HTTP keeps only create, join, status and rejoin bootstrapping. The ack never carries state, because the snapshot already did, so there is only one source of updates.
4. **Liveness:** the server sends a WS ping every 15 s and closes after 2 missed pongs. Clients reconnect with exponential backoff plus jitter, **with no limit on attempts**, and show their status in the UI.
5. **Presence:** the room keeps `connections: HashMap<PlayerId, Vec<ConnId>>`. A "disconnected" grace timer starts only when a player's **last** connection closes. Each timer carries a generation number and is ignored if the player reconnected since. That fixes the stale-disconnect kick.
6. Slow consumers: if a connection's queue is full, drop that connection rather than block the room. The client reconnects and gets a fresh snapshot.

### 3.5 Game engine (pure crate `hilo-engine`)

- `enum Rank`, `enum Suit`, and `struct Card { id: u16, rank, suit }`, where `id` is unique per physical card. That fixes multi-deck duplicates.
- `fn apply(state: &Game, player: PlayerIdx, action: Action, rng: &mut impl Rng) -> Result<(Game, Vec<Event>), RuleError>`. It is pure, and `RuleError` is a typed enum mapped to protocol error codes rather than strings.
- `Action` is one of `SelectFaceUp([CardId; 3])`, `Play { cards: Vec<CardId>, bonus_face_up: Vec<CardId> }`, `PlayFaceDown(slot)`, or `PickUp { with_face_up: Vec<CardId> }`.
- Enforce phase, first-turn lowest rank, bonus play, chosen face-up pickup, and blow-up on an empty pile, with events produced by the engine instead of inferred.
- Seeded RNG so test games are reproducible.
- Property tests:
  - The total card count never changes.
  - Each card is in exactly one place.
  - Only the active player can act.
  - The game always reaches a terminal state under a random legal policy.
  - Hidden cards never appear in another player's view.

## 4. Phased plan

Each phase ends green in CI and can be deployed on its own.

| # | Phase | Deliverables | Est. |
|---|---|---|---|
| 0 | **Stopgap fixes in the current TS app** (optional, if real users play now) | Per-room async mutex around every change in the routes; reject stale disconnects (`socket.id !== player.socketId`, plus a live-socket count); fix `useSessionRejoin`'s reconnect effect; make `connect()` reuse the socket; drop the `break` in broadcast; phase checks | 1–2 days |
| 1 | **Engine crate** | `hilo-engine` with all rules from section 2.4 fixed, unit tests ported from `tests/unit/services/gameEngine/*`, proptests | 3–4 days |
| 2 | **Protocol crate and TS types** | `hilo-protocol` (serde), ts-rs export into `frontend/src/generated/`, golden JSON fixtures | 1 day |
| 3 | **Server: rooms and HTTP** | axum app, `RoomRegistry`, room actor, token auth, create/join/status/ready/leave/start, Redis snapshots, startup restore, idle shutdown | 4–5 days |
| 4 | **Server: WebSocket** | `/ws` with hello/snapshot/cmd/ack, ping/pong, presence with generation-numbered grace timers, bounded per-connection queues | 3–4 days |
| 5 | **Server test harness** | Black-box tests with `tokio-tungstenite` clients: concurrent joins and selections (the repro from this audit), kill-and-reconnect mid-turn, two tabs, stale disconnect after reconnect, slow consumer, server restart mid-game | 3 days |
| 6 | **Frontend socket rewrite** | Replace `services/socket.ts`, `useSessionRejoin` and the socket parts of the contexts with one `useRoomConnection` store (version gating, backoff, a command promise per ack). Delete the 100 ms polling and the duplicate-event handling | 3–4 days |
| 7 | **Cutover** | Dockerfile with a Rust build stage and a small runtime image that serves `frontend/dist`. Remove the Redis host port and add auth. Delete `backend/`, `shared/` and `client/` | 1–2 days |

Total: about 3–4 focused weeks.

### Things to decide before starting

1. **Redis or SQLite for snapshots?** The actor model only needs snapshot storage, and SQLite removes a container. Recommendation: SQLite, unless Redis is used for something else.
2. **Do in-flight games need to survive the cutover?** If not, nothing has to be migrated. Recommendation: no, and announce a short maintenance window.
3. **Is Phase 0 worth doing?** Only if people are playing now. The concurrency bug currently breaks most simultaneous face-up selections.

## 5. Repro notes

Section 2.1 was reproduced on 2026-12-24 with `redis-server --port 6399` and the backend run as `PORT=3098 REDIS_PORT=6399 npx ts-node src/index.ts`, using a Node script that fires `/lobby/join` × 6 and `/game/select-faceup` × 3 concurrently over 10 trials each. That script should become the first Phase 5 test.
