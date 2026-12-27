//! Black-box tests: a real server, real HTTP and WebSocket clients.

mod common;

use std::collections::HashSet;
use std::time::Duration;

use common::*;
use futures_util::future::join_all;
use hilo_protocol::{Command, DeckStrategy, Phase, PlayerView, RoomStatus, ServerMessage};

fn dir() -> tempfile::TempDir {
    tempfile::tempdir().unwrap()
}

/// Bring every client up to the newest version any of them has seen.
async fn sync(clients: &mut [Client]) {
    let target = clients.iter().map(|c| c.snap().version).max().unwrap();
    for c in clients.iter_mut() {
        c.wait_for(|s| s.version >= target).await;
    }
}

/// A simple policy: play every playable card of the lowest playable rank,
/// otherwise pick up / flip.
fn choose(v: &PlayerView) -> Command {
    let playable = v.playable_cards.clone().unwrap_or_default();
    if let Some(first) = playable.iter().min_by_key(|c| c.rank) {
        let ids = playable.iter().filter(|c| c.rank == first.rank).map(|c| c.id).collect();
        return Command::Play { card_ids: ids };
    }
    if !v.my_hand.is_empty() {
        return Command::PickUp { face_up_card_ids: vec![] };
    }
    if let Some(first) = v.my_face_up.first() {
        let ids = v.my_face_up.iter().filter(|c| c.rank == first.rank).map(|c| c.id).collect();
        return Command::PickUp { face_up_card_ids: ids };
    }
    let slot = v.my_face_down_played.iter().position(|played| !played).expect("has a face-down card");
    Command::PlayFaceDown { slot: slot as u8 }
}

fn visible_ids(v: &PlayerView) -> HashSet<u16> {
    let mut ids: HashSet<u16> = v.my_hand.iter().chain(&v.my_face_up).chain(&v.pile).map(|c| c.id).collect();
    for o in &v.other_players {
        ids.extend(o.face_up.iter().map(|c| c.id));
    }
    ids
}

/// Choose face-up cards for everyone at the same moment.
async fn concurrent_setup(clients: &mut [Client]) {
    let results = join_all(clients.iter_mut().map(|c| async {
        let ids = c.game().my_hand.iter().take(3).map(|c| c.id).collect();
        c.cmd(Command::SelectFaceUp { card_ids: ids }).await
    }))
    .await;
    for r in results {
        r.expect("face-up selection accepted");
    }
    sync(clients).await;
    for c in clients.iter_mut() {
        let s = c.wait_for(|s| s.game.as_ref().is_some_and(|g| g.phase == Phase::Playing)).await;
        assert_eq!(s.game.unwrap().my_face_up.len(), 3);
    }
}

/// Play to the end. Returns the winner's player id.
async fn play_out(clients: &mut [Client]) -> String {
    for _ in 0..20_000 {
        sync(clients).await;
        // Nobody can see anyone else's hand.
        for (i, a) in clients.iter().enumerate() {
            let hand: HashSet<u16> = a.game().my_hand.iter().map(|c| c.id).collect();
            for (j, b) in clients.iter().enumerate() {
                if i != j {
                    assert!(hand.is_disjoint(&visible_ids(b.game())), "hand leaked to another player");
                }
            }
        }
        let g = clients[0].game().clone();
        if g.phase == Phase::Ended {
            return g.winner.expect("winner set");
        }
        let idx = clients.iter().position(|c| c.player_id == g.active_player_id).unwrap();
        let cmd = choose(clients[idx].game());
        clients[idx].cmd(cmd.clone()).await.unwrap_or_else(|e| panic!("{cmd:?} rejected: {e:?}"));
    }
    panic!("game did not finish");
}

async fn lobby_of(server: &TestServer, room: &str, n: usize) -> Vec<Client> {
    let mut clients = Vec::new();
    for i in 0..n {
        let (_, c) = server.player(room, &format!("P{i}")).await;
        clients.push(c);
    }
    sync(&mut clients).await;
    clients
}

async fn start_game(clients: &mut [Client], deck: DeckStrategy) {
    for c in clients.iter_mut().skip(1) {
        c.cmd(Command::SetReady { ready: true }).await.unwrap();
    }
    sync(clients).await;
    clients[0].cmd(Command::Start { deck_strategy: deck }).await.unwrap();
    sync(clients).await;
}

// ---------------------------------------------------------------- races

#[tokio::test]
async fn concurrent_joins_are_never_lost() {
    let d = dir();
    let server = start(test_config(&d)).await;
    for _ in 0..5 {
        let room = server.create_room().await;
        let names: Vec<String> = (0..10).map(|i| format!("P{i}")).collect();
        let joins = join_all(names.iter().map(|n| server.join(&room, n))).await;
        let ids: HashSet<_> = joins.iter().map(|j| j.player_id.clone()).collect();
        assert_eq!(ids.len(), 10);
        assert_eq!(server.status(&room).await.player_count, 10);
    }
}

#[tokio::test]
async fn full_game_with_simultaneous_setup_and_play_again() {
    let d = dir();
    let server = start(test_config(&d)).await;
    let room = server.create_room().await;
    let mut clients = lobby_of(&server, &room, 4).await;

    // Leader cannot start until everyone is ready; only the leader can start.
    assert_eq!(clients[0].cmd(Command::Start { deck_strategy: DeckStrategy::Standard }).await.unwrap_err().code, "players_not_ready");
    assert_eq!(clients[0].cmd(Command::SetReady { ready: true }).await.unwrap_err().code, "leader_cannot_ready");
    clients[1].cmd(Command::SetReady { ready: true }).await.unwrap();
    assert_eq!(clients[1].cmd(Command::Start { deck_strategy: DeckStrategy::Standard }).await.unwrap_err().code, "not_leader");

    start_game(&mut clients, DeckStrategy::Standard).await;
    let first_game = clients[0].game().id.clone();
    assert_eq!(clients[0].snap().lobby.status, RoomStatus::InGame);
    assert_eq!(server.join_raw(&room, "late").await.status(), 409);

    // Playing during setup is rejected.
    let card = clients[0].game().my_hand[0].id;
    assert_eq!(clients[0].cmd(Command::Play { card_ids: vec![card] }).await.unwrap_err().code, "wrong_phase");

    concurrent_setup(&mut clients).await;

    // Only the active player may act.
    let active = clients[0].game().active_player_id.clone();
    let idle = clients.iter().position(|c| c.player_id != active).unwrap();
    let cmd = Command::PickUp { face_up_card_ids: vec![] };
    assert_eq!(clients[idle].cmd(cmd).await.unwrap_err().code, "not_your_turn");

    let winner = play_out(&mut clients).await;
    for c in &clients {
        assert_eq!(c.game().winner.as_deref(), Some(winner.as_str()));
        // Versions only ever increase.
        assert!(c.versions.windows(2).all(|w| w[0] < w[1]), "versions not strictly increasing: {:?}", c.versions);
    }

    // Play again: room returns to the lobby, last game stays visible, readiness resets.
    clients[2].cmd(Command::PlayAgain).await.unwrap();
    sync(&mut clients).await;
    let s = clients[0].snap().clone();
    assert_eq!(s.lobby.status, RoomStatus::Waiting);
    assert_eq!(s.game.as_ref().unwrap().phase, Phase::Ended);
    assert!(s.lobby.players.iter().skip(1).all(|p| !p.is_ready));
    clients[3].cmd(Command::PlayAgain).await.unwrap(); // idempotent

    start_game(&mut clients, DeckStrategy::Quick).await;
    assert_ne!(clients[0].game().id, first_game);
    assert_eq!(clients[0].game().phase, Phase::Setup);
}

#[tokio::test]
async fn large_multi_deck_game_finishes() {
    let d = dir();
    let server = start(test_config(&d)).await;
    let room = server.create_room().await;
    let mut clients = lobby_of(&server, &room, 7).await;
    start_game(&mut clients, DeckStrategy::MegaExplosion).await;
    concurrent_setup(&mut clients).await;
    play_out(&mut clients).await;
}

// ---------------------------------------------------------------- auth

#[tokio::test]
async fn unknown_token_or_room_is_rejected() {
    let d = dir();
    let server = start(test_config(&d)).await;
    let room = server.create_room().await;
    for url in [
        format!("{}/ws?room={room}&token=nope", server.ws_base),
        format!("{}/ws?room=00000000-0000-4000-8000-000000000000&token=nope", server.ws_base),
    ] {
        let (mut ws, _) = tokio_tungstenite::connect_async(url).await.unwrap();
        use futures_util::StreamExt;
        let msg = ws.next().await.unwrap().unwrap();
        let parsed: ServerMessage = serde_json::from_str(msg.to_text().unwrap()).unwrap();
        assert!(matches!(parsed, ServerMessage::Rejected { .. }), "{parsed:?}");
    }
    assert_eq!(server.join_raw("00000000-0000-4000-8000-000000000000", "x").await.status(), 404);
    assert_eq!(server.join_raw("not-a-uuid", "x").await.status(), 404);
    assert!(!server.status("00000000-0000-4000-8000-000000000000").await.exists);
}

#[tokio::test]
async fn room_is_capped_at_twelve() {
    let d = dir();
    let server = start(test_config(&d)).await;
    let room = server.create_room().await;
    for i in 0..12 {
        server.join(&room, &format!("P{i}")).await;
    }
    let resp = server.join_raw(&room, "13th").await;
    assert_eq!(resp.status(), 409);
    let body: serde_json::Value = resp.json().await.unwrap();
    assert_eq!(body["code"], "room_full");
}

// ---------------------------------------------------------------- presence

#[tokio::test]
async fn closing_one_tab_keeps_the_player() {
    let d = dir();
    let server = start(test_config(&d)).await;
    let room = server.create_room().await;
    let (_, mut host) = server.player(&room, "host").await;
    let (guest, tab1) = server.player(&room, "guest").await;
    let mut tab2 = server.connect(&room, &guest.token).await;

    // Both tabs receive updates.
    host.cmd(Command::SetName { name: "Hostess".into() }).await.unwrap();
    tab2.wait_for(|s| s.lobby.players[0].name == "Hostess").await;

    // Old tab goes away (like a stale socket after a reconnect).
    tab1.close().await;
    tokio::time::sleep(Duration::from_millis(800)).await; // well past the 300ms grace
    let s = server.status(&room).await;
    assert_eq!(s.player_count, 2, "player removed while another tab is connected");
    tab2.cmd(Command::SetReady { ready: true }).await.unwrap();
    let snap = host.wait_for(|s| s.lobby.players.len() == 2 && s.lobby.players[1].is_ready).await;
    assert!(snap.lobby.players[1].connected);

    // Last tab closes: removed after the grace period, and others are told.
    tab2.close().await;
    host.wait_for(|s| s.lobby.players.len() == 1).await;
}

#[tokio::test]
async fn reconnecting_within_grace_keeps_the_player_and_resyncs() {
    let d = dir();
    let server = start(test_config(&d)).await;
    let room = server.create_room().await;
    let (_, mut host) = server.player(&room, "host").await;
    let (guest, c) = server.player(&room, "guest").await;
    c.close().await;
    host.wait_for(|s| s.lobby.players.iter().any(|p| p.id == guest.player_id && !p.connected)).await;
    // Something changes while the guest is away.
    host.cmd(Command::SetName { name: "Changed".into() }).await.unwrap();
    tokio::time::sleep(Duration::from_millis(100)).await;
    let c = server.connect(&room, &guest.token).await;
    assert_eq!(c.snap().lobby.players[0].name, "Changed");
    assert!(c.snap().lobby.players[1].connected);
    tokio::time::sleep(Duration::from_millis(600)).await;
    assert_eq!(server.status(&room).await.player_count, 2);
}

#[tokio::test]
async fn in_game_players_are_never_removed_for_disconnecting() {
    let d = dir();
    let server = start(test_config(&d)).await;
    let room = server.create_room().await;
    let mut clients = lobby_of(&server, &room, 2).await;
    start_game(&mut clients, DeckStrategy::Standard).await;
    let guest = clients.pop().unwrap();
    guest.close().await;
    tokio::time::sleep(Duration::from_millis(800)).await;
    let s = clients[0].wait_for(|s| !s.lobby.players[1].connected).await;
    assert_eq!(s.lobby.players.len(), 2);
}

#[tokio::test]
async fn silent_clients_are_timed_out() {
    let d = dir();
    let mut config = test_config(&d);
    config.ping_interval = Duration::from_millis(100);
    config.client_timeout = Duration::from_millis(400);
    let server = start(config).await;
    let room = server.create_room().await;
    let (_, mut host) = server.player(&room, "host").await;
    let (guest, mut silent) = server.player(&room, "guest").await;
    silent.auto_pong = false;
    // The host keeps answering pings and stays connected; the silent client is dropped.
    let s = host.wait_for(|s| s.lobby.players.iter().any(|p| p.id == guest.player_id && !p.connected)).await;
    assert!(s.lobby.players[0].connected);
}

#[tokio::test]
async fn leaving_hands_leadership_to_the_next_player() {
    let d = dir();
    let server = start(test_config(&d)).await;
    let room = server.create_room().await;
    let mut clients = lobby_of(&server, &room, 3).await;
    let second = clients[1].player_id.clone();
    clients[0].cmd(Command::Leave).await.unwrap();
    let s = clients[1].wait_for(|s| s.lobby.players.len() == 2).await;
    assert_eq!(s.lobby.leader_id, second);
    assert!(s.lobby.players[0].is_leader);
}

#[tokio::test]
async fn the_last_player_leaving_closes_the_room() {
    let d = dir();
    let server = start(test_config(&d)).await;
    let room = server.create_room().await;
    let (me, mut c) = server.player(&room, "alone").await;
    c.cmd(Command::Leave).await.unwrap();
    assert_eq!(rejection(&mut c).await, "removed");
    wait_until_gone(&server, &room).await;
    assert_eq!(server.join_raw(&room, "late").await.status(), 404);
    let mut again = server.connect_raw(&room, &me.token).await;
    assert_eq!(rejection(&mut again).await, "room_not_found");
}

#[tokio::test]
async fn a_lobby_everyone_walked_away_from_closes() {
    let d = dir();
    let server = start(test_config(&d)).await; // 300 ms grace
    let room = server.create_room().await;
    let mut clients = lobby_of(&server, &room, 2).await;
    for c in clients.drain(..) {
        c.close().await;
    }
    wait_until_gone(&server, &room).await;
}

#[tokio::test]
async fn a_game_everyone_walked_away_from_closes() {
    let d = dir();
    let mut config = test_config(&d);
    config.idle_unload = Duration::from_secs(600);
    let server = start(config).await;
    let room = server.create_room().await;
    let mut clients = lobby_of(&server, &room, 2).await;
    start_game(&mut clients, DeckStrategy::Standard).await;
    let mut last = clients.pop().unwrap();
    clients.pop().unwrap().close().await;
    // One player still connected keeps the game alive well past the grace period.
    tokio::time::sleep(Duration::from_millis(800)).await;
    assert!(server.status(&room).await.exists);
    last.wait_for(|s| s.game.is_some()).await;
    last.close().await;
    wait_until_gone(&server, &room).await;
}

#[tokio::test]
async fn a_room_abandoned_while_unloaded_is_gone_when_next_opened() {
    let d = dir();
    let mut config = test_config(&d);
    config.lobby_grace = Duration::from_secs(1);
    config.idle_unload = Duration::from_millis(100);
    let server = start(config).await;
    let room = server.create_room().await;
    let (me, c) = server.player(&room, "p").await;
    c.close().await;
    while server.ctx.loaded_rooms().await > 0 {
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    tokio::time::sleep(Duration::from_millis(2100)).await; // > grace, in whole seconds
    let mut again = server.connect_raw(&room, &me.token).await;
    assert_eq!(rejection(&mut again).await, "room_not_found");
    assert!(!server.status(&room).await.exists);
}

#[tokio::test]
async fn leaving_from_the_results_screen_is_allowed_but_not_mid_game() {
    let d = dir();
    let server = start(test_config(&d)).await;
    let room = server.create_room().await;
    let mut clients = lobby_of(&server, &room, 2).await;
    start_game(&mut clients, DeckStrategy::Standard).await;
    let e = clients[1].cmd(Command::Leave).await.unwrap_err();
    assert_eq!(e.code, "game_in_progress");
    concurrent_setup(&mut clients).await;
    play_out(&mut clients).await;
    let mut leaver = clients.pop().unwrap();
    leaver.cmd(Command::Leave).await.unwrap();
    let s = clients[0].wait_for(|s| s.lobby.players.len() == 1).await;
    assert!(s.game.is_some(), "the finished game stays visible to the others");
    clients[0].cmd(Command::Leave).await.unwrap();
    wait_until_gone(&server, &room).await;
    drop(leaver);
}

async fn wait_until_gone(server: &TestServer, room: &str) {
    for _ in 0..100 {
        if !server.status(room).await.exists {
            return;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    panic!("room {room} was never closed");
}

/// Read until the server rejects this connection; returns the error code.
async fn rejection(c: &mut Client) -> String {
    loop {
        match c.recv().await {
            Some(ServerMessage::Rejected { error }) => return error.code,
            Some(_) => {}
            None => panic!("closed without a rejection"),
        }
    }
}

#[tokio::test]
async fn everyone_must_be_ready_even_if_offline() {
    let d = dir();
    let server = start(test_config(&d)).await;
    let room = server.create_room().await;
    let mut clients = lobby_of(&server, &room, 2).await;
    clients.pop().unwrap().close().await; // never said ready, then went away
    clients[0].wait_for(|s| !s.lobby.players[1].connected).await;
    let e = clients[0].cmd(Command::Start { deck_strategy: DeckStrategy::Standard }).await.unwrap_err();
    assert_eq!(e.code, "players_not_ready");
    assert_eq!(server.status(&room).await.player_count, 2, "a refused start removes nobody");
}

#[tokio::test]
async fn offline_players_who_are_ready_are_dealt_in() {
    let d = dir();
    let server = start(test_config(&d)).await;
    let room = server.create_room().await;
    let (_, mut host) = server.player(&room, "host").await;
    let (away, mut c) = server.player(&room, "away").await;
    c.cmd(Command::SetReady { ready: true }).await.unwrap();
    c.close().await;
    host.wait_for(|s| s.lobby.players.len() == 2 && !s.lobby.players[1].connected).await;
    host.cmd(Command::Start { deck_strategy: DeckStrategy::Standard }).await.unwrap();
    host.wait_for(|s| s.game.is_some()).await;
    assert_eq!(host.game().turn_order.len(), 2);
    let back = server.connect(&room, &away.token).await;
    assert!(back.snap().game.is_some(), "they come back to their seat");
}

#[tokio::test]
async fn the_leader_can_remove_a_player_and_then_start() {
    let d = dir();
    let server = start(test_config(&d)).await;
    let room = server.create_room().await;
    let (_, host) = server.player(&room, "host").await;
    let (_, here) = server.player(&room, "here").await;
    let (gone, gone_c) = server.player(&room, "gone").await;
    let (_, mut kicked_c) = server.player(&room, "kicked-online").await;
    let mut clients = vec![host, here];
    sync(&mut clients).await;
    clients[1].cmd(Command::SetReady { ready: true }).await.unwrap();
    gone_c.close().await;
    clients[0].wait_for(|s| s.lobby.players.len() == 4 && !s.lobby.players[2].connected).await;

    // Remove the offline player, and a connected one, who is told straight away.
    clients[0].cmd(Command::Kick { player_id: gone.player_id.clone() }).await.unwrap();
    let online = kicked_c.player_id.clone();
    clients[0].cmd(Command::Kick { player_id: online }).await.unwrap();
    assert_eq!(rejection(&mut kicked_c).await, "removed");
    let s = clients[1].wait_for(|s| s.lobby.players.len() == 2).await;
    assert!(s.lobby.players.iter().all(|p| p.name == "host" || p.name == "here"));

    // Their token no longer works.
    let mut again = server.connect_raw(&room, &gone.token).await;
    assert_eq!(rejection(&mut again).await, "not_in_room");

    clients[0].cmd(Command::Start { deck_strategy: DeckStrategy::Standard }).await.unwrap();
    clients[1].wait_for(|s| s.game.is_some()).await;
}

#[tokio::test]
async fn only_the_leader_can_remove_and_only_in_the_lobby() {
    let d = dir();
    let server = start(test_config(&d)).await;
    let room = server.create_room().await;
    let mut clients = lobby_of(&server, &room, 3).await;
    let host_id = clients[0].snap().lobby.leader_id.clone();
    let third = clients[0].snap().lobby.players[2].id.clone();

    let e = clients[1].cmd(Command::Kick { player_id: third.clone() }).await.unwrap_err();
    assert_eq!(e.code, "not_leader");
    let e = clients[0].cmd(Command::Kick { player_id: host_id }).await.unwrap_err();
    assert_eq!(e.code, "invalid_target");
    let e = clients[0].cmd(Command::Kick { player_id: "nobody".into() }).await.unwrap_err();
    assert_eq!(e.code, "not_in_room");

    start_game(&mut clients, DeckStrategy::Standard).await;
    let e = clients[0].cmd(Command::Kick { player_id: third }).await.unwrap_err();
    assert_eq!(e.code, "game_in_progress");
    assert_eq!(clients[0].game().turn_order.len(), 3);
}

#[tokio::test]
async fn an_offline_leader_hands_over_after_a_while() {
    let d = dir();
    let mut config = test_config(&d);
    config.lobby_grace = Duration::from_secs(30);
    config.leader_handoff = Duration::from_millis(400);
    let server = start(config).await;
    let room = server.create_room().await;
    let (host, h) = server.player(&room, "host").await;
    let (_, mut g) = server.player(&room, "guest").await;
    g.cmd(Command::SetReady { ready: true }).await.unwrap();
    h.close().await;
    // Not straight away.
    g.wait_for(|s| !s.lobby.players[0].connected).await;
    tokio::time::sleep(Duration::from_millis(150)).await;
    assert_eq!(server.status(&room).await.player_count, 2);
    let gid = g.player_id.clone();
    let s = g.wait_for(|s| s.lobby.leader_id == gid).await;
    assert_eq!(s.lobby.players[0].id, gid);
    assert!(!s.lobby.players[1].connected);

    // The old leader comes back as an ordinary player and can ready up.
    let mut h = server.connect(&room, &host.token).await;
    assert_eq!(h.snap().lobby.leader_id, g.player_id);
    h.cmd(Command::SetReady { ready: true }).await.unwrap();
    g.cmd(Command::Start { deck_strategy: DeckStrategy::Standard }).await.unwrap();
}

#[tokio::test]
async fn a_leader_who_returns_in_time_keeps_the_lead() {
    let d = dir();
    let mut config = test_config(&d);
    config.lobby_grace = Duration::from_secs(30);
    config.leader_handoff = Duration::from_millis(500);
    let server = start(config).await;
    let room = server.create_room().await;
    let (host, h) = server.player(&room, "host").await;
    let (_, mut g) = server.player(&room, "guest").await;
    h.close().await;
    g.wait_for(|s| !s.lobby.players[0].connected).await;
    tokio::time::sleep(Duration::from_millis(200)).await;
    let h = server.connect(&room, &host.token).await;
    tokio::time::sleep(Duration::from_millis(600)).await;
    assert_eq!(h.snap().lobby.leader_id, host.player_id);
    let s = g.wait_for(|s| s.lobby.players[0].connected).await;
    assert_eq!(s.lobby.leader_id, host.player_id);
}

// ---------------------------------------------------------------- timing with production defaults
//
// These drive the room actor directly on a paused clock, so they can use the
// real default timers (minutes) without the test taking minutes.

mod actor {
    use std::sync::Arc;
    use std::time::Duration;

    use axum::extract::ws::Utf8Bytes;
    use hilo_protocol::{Command, LobbyState, ServerMessage};
    use hilo_server::config::{DEFAULT_LEADER_HANDOFF_SECS, DEFAULT_LOBBY_GRACE_SECS};
    use hilo_server::room::RoomMsg;
    use hilo_server::{AppCtx, Config};
    use tokio::sync::mpsc;

    struct Sim {
        ctx: Arc<AppCtx>,
        room: String,
        _dir: tempfile::TempDir,
    }

    struct Sock {
        conn: u64,
        rx: mpsc::Receiver<Utf8Bytes>,
        lobby: Option<LobbyState>,
    }

    impl Sim {
        async fn new() -> Sim {
            let dir = tempfile::tempdir().unwrap();
            let mut config = Config::for_tests(dir.path().join("hilo.db"));
            config.lobby_grace = Duration::from_secs(DEFAULT_LOBBY_GRACE_SECS);
            config.leader_handoff = Duration::from_secs(DEFAULT_LEADER_HANDOFF_SECS);
            let ctx = AppCtx::new(config).unwrap();
            let room = ctx.create_room().await;
            Sim { ctx, room, _dir: dir }
        }

        async fn join(&self, name: &str) -> String {
            let resp = self.ctx.request(&self.room, |reply| RoomMsg::Join { name: Some(name.into()), reply }).await.unwrap();
            resp.unwrap().token
        }

        async fn connect(&self, token: &str) -> Result<Sock, String> {
            let conn = self.ctx.next_conn_id();
            let (tx, rx) = mpsc::channel(256);
            let r = self
                .ctx
                .request(&self.room, |reply| RoomMsg::Connect { conn, token: token.into(), tx, reply })
                .await
                .unwrap();
            r.map_err(|e| e.code)?;
            let mut s = Sock { conn, rx, lobby: None };
            self.barrier().await;
            s.drain();
            Ok(s)
        }

        async fn disconnect(&self, s: Sock) {
            self.ctx.send(&self.room, RoomMsg::Disconnect { conn: s.conn }).await.unwrap();
            self.barrier().await;
        }

        async fn cmd(&self, s: &mut Sock, cmd: Command) {
            self.ctx.send(&self.room, RoomMsg::Command { conn: s.conn, id: 1, cmd }).await.unwrap();
            self.barrier().await;
            s.drain();
        }

        /// Wait until the room has handled everything sent so far.
        async fn barrier(&self) {
            self.ctx.request(&self.room, |reply| RoomMsg::Status { reply }).await.unwrap();
        }

        async fn players(&self) -> u32 {
            self.ctx.request(&self.room, |reply| RoomMsg::Status { reply }).await.unwrap().player_count
        }

        /// Let `d` of (paused) time pass, then let the room catch up.
        async fn wait(&self, d: Duration) {
            tokio::time::sleep(d).await;
            self.barrier().await;
        }
    }

    impl Sock {
        fn drain(&mut self) -> &LobbyState {
            while let Ok(text) = self.rx.try_recv() {
                if let Ok(ServerMessage::Snapshot { lobby, .. }) = serde_json::from_str(&text) {
                    self.lobby = Some(lobby);
                }
            }
            self.lobby.as_ref().expect("no snapshot yet")
        }
    }

    const MIN: Duration = Duration::from_secs(60);

    /// The bug report: a player switches apps to text the invite link, the
    /// browser kills the socket, and they come back to find they were kicked.
    #[tokio::test(start_paused = true)]
    async fn backgrounded_lobby_player_keeps_their_seat_for_minutes() {
        let sim = Sim::new().await;
        let host_token = sim.join("host").await;
        let guest_token = sim.join("guest").await;
        let mut host = sim.connect(&host_token).await.unwrap();
        let mut guest = sim.connect(&guest_token).await.unwrap();
        sim.cmd(&mut guest, Command::SetReady { ready: true }).await;

        sim.disconnect(guest).await;
        sim.wait(5 * MIN).await; // the old server removed them after ~30-75s
        assert_eq!(sim.players().await, 2);
        assert!(!host.drain().players[1].connected);

        let mut guest = sim.connect(&guest_token).await.expect("still in the room");
        let lobby = guest.drain();
        assert!(lobby.players[1].connected && lobby.players[1].is_ready, "seat and ready flag kept");

        // Gone for good (longer than the grace period): the seat is freed.
        sim.disconnect(guest).await;
        sim.wait(Duration::from_secs(DEFAULT_LOBBY_GRACE_SECS) + MIN).await;
        assert_eq!(sim.players().await, 1);
        assert_eq!(sim.connect(&guest_token).await.err().as_deref(), Some("not_in_room"));
    }

    #[tokio::test(start_paused = true)]
    async fn backgrounded_leader_keeps_the_lead_for_a_few_minutes() {
        let sim = Sim::new().await;
        let host_token = sim.join("host").await;
        let guest_token = sim.join("guest").await;
        let host = sim.connect(&host_token).await.unwrap();
        let mut guest = sim.connect(&guest_token).await.unwrap();
        let host_id = guest.drain().leader_id.clone();

        sim.disconnect(host).await;
        sim.wait(2 * MIN).await;
        assert_eq!(guest.drain().leader_id, host_id, "texting the link must not cost the lead");

        let host = sim.connect(&host_token).await.unwrap();
        sim.wait(10 * MIN).await;
        assert_eq!(guest.drain().leader_id, host_id);

        // Gone for longer than the handoff delay: someone who is here takes over.
        sim.disconnect(host).await;
        sim.wait(Duration::from_secs(DEFAULT_LEADER_HANDOFF_SECS) + Duration::from_secs(1)).await;
        let lobby = guest.drain();
        assert_ne!(lobby.leader_id, host_id);
        assert_eq!(sim.players().await, 2, "the old leader keeps their seat");
        let mut host = sim.connect(&host_token).await.expect("still in the room");
        assert!(host.drain().players.iter().any(|p| p.id == host_id && !p.is_leader));
    }

    #[tokio::test(start_paused = true)]
    async fn in_game_players_keep_their_seat_indefinitely() {
        let sim = Sim::new().await;
        let host_token = sim.join("host").await;
        let guest_token = sim.join("guest").await;
        let mut host = sim.connect(&host_token).await.unwrap();
        let mut guest = sim.connect(&guest_token).await.unwrap();
        sim.cmd(&mut guest, Command::SetReady { ready: true }).await;
        sim.cmd(&mut host, Command::Start { deck_strategy: hilo_protocol::DeckStrategy::Standard }).await;
        sim.disconnect(guest).await;
        sim.wait(60 * MIN).await;
        assert_eq!(sim.players().await, 2);
        assert!(sim.connect(&guest_token).await.is_ok());
    }
}

// ---------------------------------------------------------------- persistence

#[tokio::test]
async fn rooms_survive_a_restart() {
    let d = dir();
    let config = || {
        let mut c = test_config(&d);
        c.lobby_grace = Duration::from_secs(30); // nobody is connected across the restart
        c
    };
    let server = start(config()).await;
    let room = server.create_room().await;
    let (host, h) = server.player(&room, "host").await;
    let (guest, g) = server.player(&room, "guest").await;
    let mut clients = vec![h, g];
    start_game(&mut clients, DeckStrategy::Standard).await;
    let before = clients[0].game().clone();
    for c in clients {
        c.close().await;
    }
    server.stop().await;

    let server = start(config()).await;
    let h = server.connect(&room, &host.token).await;
    let g = server.connect(&room, &guest.token).await;
    let after = h.game();
    assert_eq!(after.id, before.id);
    assert_eq!(after.my_hand, before.my_hand);
    assert_eq!(g.snap().lobby.status, RoomStatus::InGame);
    assert!(h.snap().version >= before.state_version);
}

#[tokio::test]
async fn idle_rooms_unload_and_reload_transparently() {
    let d = dir();
    let mut config = test_config(&d);
    config.idle_unload = Duration::from_millis(200);
    config.lobby_grace = Duration::from_secs(30); // unloaded, not abandoned
    let server = start(config).await;
    let room = server.create_room().await;
    let (host, h) = server.player(&room, "host").await;
    let (_, g) = server.player(&room, "guest").await;
    let mut clients = vec![h, g];
    start_game(&mut clients, DeckStrategy::Standard).await;
    let before = clients[0].game().clone();
    for c in clients {
        c.close().await;
    }
    let mut waited = 0;
    while server.ctx.loaded_rooms().await > 0 {
        tokio::time::sleep(Duration::from_millis(50)).await;
        waited += 50;
        assert!(waited < 3000, "room was never unloaded");
    }
    // Reconnecting loads it back from the database with nothing lost.
    let h = server.connect(&room, &host.token).await;
    assert_eq!(server.ctx.loaded_rooms().await, 1);
    assert_eq!(h.game().id, before.id);
    assert_eq!(h.game().my_hand, before.my_hand);
    assert_eq!(h.snap().lobby.status, RoomStatus::InGame);
}
