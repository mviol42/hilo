# Feature plan: push notification when someone joins your room

Status: proposed (not started). Written 2026-12-25.

## Problem

The room creator shares the join link by text message, then waits. That usually takes a minute or
more, and meanwhile the creator's phone is locked or in the messaging app. On Android and iOS a
backgrounded browser tab loses its WebSocket and its timers stop, so the page can't tell them
anything. They have to keep coming back to check whether friends have joined.

Goal: when someone joins your room, your phone shows a system notification ("Bob joined your Hi-Lo
room"). Tapping it opens the lobby. Users are on Android and iOS, mostly in the browser.

Non-goal: a native app-store app. The Matchslip Expo app is a separate product and isn't involved.

## Approach: standard Web Push (VAPID) + service worker + installable PWA

Web Push is the only way to reach a browser user whose page is suspended, without building a
native app.

| Platform | Support |
|---|---|
| Android (Chrome, Firefox, Samsung Internet, Edge) | Works in a normal browser tab once the user allows notifications |
| iOS / iPadOS 16.4+ (Safari) | Works **only** after the user adds the site to the Home Screen and opens it from there. Plain Safari tabs can't receive web push |
| Desktop browsers | Works |

The iOS requirement is the main UX cost. The plan below makes "Add to Home Screen" a guided step on
iOS.

**Alternative considered:** wrapping the SPA in Capacitor/Expo and sending native pushes via
FCM/APNs. More reliable on iOS, but it means app-store releases, signing and two native builds.
Revisit only if Web Push adoption on iOS turns out too low.

## Prerequisites

1. **HTTPS in production.** Service workers and push need a secure origin (localhost is exempt).
   Confirm the `hilo` VM is served over HTTPS (reverse proxy with a TLS certificate). If not, that
   comes first.
2. **VAPID key pair**, generated once and kept stable (changing it invalidates every subscription).
   Store as env vars: `VAPID_PUBLIC_KEY`, `VAPID_PRIVATE_KEY`, `VAPID_SUBJECT` (a `mailto:` or https
   contact URL). Push is disabled when unset, so dev and tests work without keys.

## Design

### Frontend

1. **Make the app installable (PWA).**
   - Add `manifest.webmanifest`: name, icons (192/512 PNG plus a maskable icon, generated from the
     existing heart icon), `display: standalone`, `start_url: /`, theme colours.
   - Link it from `index.html`, along with `apple-touch-icon` and
     `apple-mobile-web-app-capable` meta tags.
2. **Service worker** (`/sw.js`, served from the root so its scope covers the whole app).
   - `push` event: show a notification from the JSON payload `{title, body, url, tag}`. Use `tag` =
     room id so several joins collapse into one notification, with `renotify: true`.
   - Skip the notification if a focused client for that room is already open (the page shows
     joins itself).
   - `notificationclick`: focus an existing tab for that room, else `clients.openWindow(url)`.
   - Keep it hand-written and tiny (no Workbox) unless offline caching is also wanted later.
3. **Opt-in UI in the lobby**, shown while you're waiting for players:
   - "🔔 Notify me when friends join" button. Permission must be requested from a user tap,
     never on page load.
   - Android / desktop: tap → `Notification.requestPermission()` →
     `registration.pushManager.subscribe({userVisibleOnly: true, applicationServerKey})` → send
     the subscription to the server.
   - iOS Safari, not installed (detect with `display-mode: standalone` and `navigator.standalone`):
     show short "Share → Add to Home Screen, then open Hi-Lo from your Home Screen" instructions
     instead.
   - Hide the button where push is unsupported or denied; give a one-line explanation if denied.
   - Show "Notifications on" once subscribed, with a way to turn them off (unsubscribe).
4. **Make sharing faster too** (cheap, and helps whether or not push is used): add a "Share link"
   button using `navigator.share({url})` next to "Copy link". This opens the phone's share sheet
   straight into Messages/WhatsApp.
5. **Installed-PWA session note:** on iOS the Home Screen app has its own storage, separate from
   Safari. A player who joined in Safari and then opens the installed app has no saved session for
   the room. Mitigation: offer the opt-in *before* or *right after* creating the room, inside
   whichever context the user is in. If they install, they create or join the room from the
   installed app. Document this in the instructions copy.

### Server (Rust)

1. **Storage:** new SQLite table

   ```sql
   CREATE TABLE push_subscriptions (
     room_id    TEXT NOT NULL,
     player_id  TEXT NOT NULL,
     endpoint   TEXT NOT NULL,
     p256dh     TEXT NOT NULL,
     auth       TEXT NOT NULL,
     created_at INTEGER NOT NULL,
     PRIMARY KEY (room_id, player_id, endpoint)
   );
   ```

   Delete a room's rows when it's purged or the player leaves.
2. **Endpoints** (authenticated with the player's existing room token; never trust a bare player
   id):
   - `GET /api/push/key` → `{publicKey}`, or 404 when push isn't configured.
   - `POST /api/rooms/{id}/push` with body `{token, subscription}` saves it.
   - `DELETE /api/rooms/{id}/push` with body `{token, endpoint}` removes it.
   - Alternative: add `subscribePush` / `unsubscribePush` as WebSocket commands. That reuses the
     socket's existing auth, which fits the rest of the protocol. Pick one during implementation;
     the WS command is probably simpler.
3. **Trigger:** in the room actor, when `Join` succeeds, enqueue a push for every *other* member
   who has a subscription. Payload: `{title: "Hi-Lo", body: "Bob joined your room (3 players)",
   url: "/lobby?id=<room>", tag: "<room>"}`.
   - Send even if the member looks connected: a backgrounded tab can look connected for up to the
     client timeout. The service worker suppresses it when the page is focused.
   - Throttle per recipient (e.g. at most one push per 10 s per room, coalescing joins) so a
     party of 8 doesn't buzz the host 7 times.
4. **Sender task:** one background tokio task, fed by a bounded channel, so the room actor never
   waits on the network.
   - Encrypt and sign with a Web Push library. Evaluate the maintained Rust crates: `web-push`
     (bring-your-own HTTP client) or `web-push-native`, and check their current versions and
     maintenance status when starting. Use `reqwest` (already a dev-dependency) for sending.
   - Set the `TTL` header to about 5 minutes; a "Bob joined" notice is useless an hour later.
   - Set `Urgency: high`.
   - On HTTP 404 or 410 from the push service, delete the subscription. Log other failures and
     drop them; no retries beyond one.
5. **Config:** `VAPID_*` env vars, documented in the README config table, `docker-compose.yml` and
   DOCKER.md. Push is off when they're missing.

### Possible follow-ups (same plumbing, later)

- "Everyone's ready, start the game" push to the leader.
- "Game started" push to players still in the lobby or backgrounded.
- "It's your turn" push during a game: high value on mobile, but needs a careful throttle.

## Privacy and safety

- A subscription is tied to a (room, player) pair and only usable by someone holding that
  player's token.
- Payloads contain only display names and the room link, which room members already see.
- Subscriptions are deleted with the room (retention purge) and on leave or unsubscribe.

## Testing

- **Rust unit tests:** payload building, throttling and coalescing, and 404/410 cleanup (inject
  a fake sender trait in place of the HTTP client).
- **Rust integration test:** start the server with a fake push sender, have A create a room and
  subscribe, B joins, assert one push for A and none for B.
- **Frontend (vitest):** opt-in button states (unsupported, iOS not installed, default, granted,
  denied) with a mocked `Notification` / `PushManager`.
- **Manual, on real devices** (required; push can't be fully emulated):
  - Android Chrome: tab backgrounded, then screen locked.
  - iPhone: installed to the Home Screen, app closed.
  - Check that tapping the notification opens the right lobby with the session intact.

## Rough phases

1. HTTPS confirmed, VAPID keys generated, manifest and icons, "Share link" button (small, ships
   value alone).
2. Service worker, opt-in UI, subscribe endpoint/command, SQLite table.
3. Sender task and join trigger with throttle, plus tests.
4. Real-device check on Android and iOS, then docs.

## Open questions

- Is production already behind HTTPS, and on which domain?
- Should the opt-in also be offered to joiners (for the "game started" follow-up), or just the
  room creator to start?
- How much iOS friction is acceptable? If most hosts are on iPhones and won't install the PWA,
  the native-wrapper alternative may be worth it sooner.
