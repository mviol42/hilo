//! The room actor.
//!
//! Each room (a lobby plus its current or last game) is owned by one task that
//! handles messages one at a time. All changes therefore happen in order: there
//! are no read-modify-write races. After every change the actor bumps the room
//! version, queues a snapshot for the database, and pushes a personalised
//! snapshot to every live connection.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use axum::extract::ws::Utf8Bytes;
use hilo_engine::{Action, Event, Game, Phase, Seat};
use hilo_protocol::{
    Command, ErrorBody, JoinRoomResponse, LastAction, LastActionType, MAX_NAME_LEN, MAX_PLAYERS, RoomStatus,
    RoomStatusResponse, ServerMessage,
};
use rand::SeedableRng;
use rand::rngs::StdRng;
use serde::{Deserialize, Serialize};
use tokio::sync::{mpsc, oneshot};

use crate::ctx::{AppCtx, ConnId, RoomHandle, short};
use crate::db::PersistOp;
use crate::view;

const MAILBOX: usize = 256;

// ------------------------------------------------------------------ state

/// Everything about a room that is persisted.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RoomState {
    pub id: String,
    /// In join order. The first member is the leader.
    pub members: Vec<Member>,
    pub status: RoomStatus,
    /// The current game, or the last one once it has ended.
    pub game: Option<GameSession>,
    pub version: u64,
    pub updated_at: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Member {
    pub id: String,
    pub name: String,
    pub token: String,
    pub ready: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GameSession {
    pub id: String,
    pub game: Game,
    /// Player id for each seat.
    pub seats: Vec<String>,
    /// Names at game start (used if a player later leaves the room).
    pub seat_names: Vec<String>,
    pub last_action: Option<LastAction>,
    #[serde(default)]
    pub action_seq: u32,
}

impl GameSession {
    pub fn seat_of(&self, player: &str) -> Option<Seat> {
        self.seats.iter().position(|p| p == player)
    }
}

impl RoomState {
    pub fn new(id: String) -> RoomState {
        RoomState { id, members: Vec::new(), status: RoomStatus::Waiting, game: None, version: 0, updated_at: now_secs() }
    }

    /// Nobody has touched the room for `grace`. Only meaningful for a room
    /// that is not loaded (nobody can be connected to it).
    pub fn abandoned(&self, grace: Duration) -> bool {
        Duration::from_secs(now_secs().saturating_sub(self.updated_at)) >= grace
    }

    pub fn leader(&self) -> Option<&Member> {
        self.members.first()
    }

    pub fn member(&self, player: &str) -> Option<&Member> {
        self.members.iter().find(|m| m.id == player)
    }

    pub fn name_of(&self, player: &str) -> String {
        if let Some(m) = self.member(player) {
            return m.name.clone();
        }
        if let Some(s) = &self.game
            && let Some(seat) = s.seat_of(player)
        {
            return s.seat_names[seat].clone();
        }
        "Player".into()
    }
}

pub fn now_secs() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

// ------------------------------------------------------------------ messages

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum JoinError {
    GameInProgress,
    RoomFull,
}

pub enum RoomMsg {
    Join { name: Option<String>, reply: oneshot::Sender<Result<JoinRoomResponse, JoinError>> },
    Status { reply: oneshot::Sender<RoomStatusResponse> },
    Connect { conn: ConnId, token: String, tx: mpsc::Sender<Utf8Bytes>, reply: oneshot::Sender<Result<(), ErrorBody>> },
    Disconnect { conn: ConnId },
    Command { conn: ConnId, id: u32, cmd: Command },
    GraceExpired { player: String, generation: u64 },
    /// Re-check whether an offline leader should hand over (see `leader_handoff`).
    CheckLeader,
    Shutdown { done: oneshot::Sender<()> },
}

struct Conn {
    player: String,
    tx: mpsc::Sender<Utf8Bytes>,
}

struct RoomActor {
    ctx: Arc<AppCtx>,
    state: RoomState,
    conns: HashMap<ConnId, Conn>,
    /// Bumped whenever a player's lobby grace timer is (re)started or cancelled;
    /// a timer only fires if its generation is still current.
    grace: HashMap<String, u64>,
    next_generation: u64,
    /// When each member without a live connection was last seen. Members who
    /// are connected have no entry.
    offline_since: HashMap<String, tokio::time::Instant>,
    rx: mpsc::Receiver<RoomMsg>,
    me: mpsc::WeakSender<RoomMsg>,
    rng: StdRng,
    last_activity: Instant,
    /// Since when nobody has had a connection open (None while someone does).
    empty_since: Option<tokio::time::Instant>,
    /// Set when the last member left: the room is deleted at the next chance.
    closing: bool,
}

pub fn spawn_room(ctx: Arc<AppCtx>, state: RoomState) -> RoomHandle {
    let (tx, rx) = mpsc::channel(MAILBOX);
    let mut actor = RoomActor {
        ctx,
        state,
        conns: HashMap::new(),
        grace: HashMap::new(),
        next_generation: 1,
        offline_since: HashMap::new(),
        rx,
        me: tx.downgrade(),
        rng: StdRng::from_rng(&mut rand::rng()),
        last_activity: Instant::now(),
        empty_since: None,
        closing: false,
    };
    // Nobody can be connected to a room that was just created or loaded. Count
    // the time it spent unloaded too: the last change to a room with nobody
    // connected is (at the latest) when its last player went offline.
    let offline_for = Duration::from_secs(now_secs().saturating_sub(actor.state.updated_at));
    let now = tokio::time::Instant::now();
    actor.empty_since = Some(now.checked_sub(offline_for).unwrap_or(now));
    // Nobody is connected yet: lobby members must (re)connect within the grace period.
    let members: Vec<String> = actor.state.members.iter().map(|m| m.id.clone()).collect();
    for m in members {
        actor.offline_since.insert(m.clone(), now);
        actor.schedule_grace(&m);
    }
    actor.schedule_leader_check();
    tokio::spawn(actor.run());
    RoomHandle { tx }
}

type CmdResult = Result<bool, ErrorBody>;

fn err(code: &str, message: &str) -> ErrorBody {
    ErrorBody::new(code, message)
}

impl RoomActor {
    async fn run(mut self) {
        let config = &self.ctx.config;
        let tick_every = (config.idle_unload.min(config.lobby_grace) / 4).clamp(Duration::from_millis(50), Duration::from_secs(30));
        let mut tick = tokio::time::interval(tick_every);
        loop {
            if self.closing && self.close().await {
                return;
            }
            tokio::select! {
                msg = self.rx.recv() => match msg {
                    Some(RoomMsg::Shutdown { done }) => {
                        self.persist_and_wait().await;
                        let _ = done.send(());
                        return;
                    }
                    Some(msg) => self.handle(msg),
                    None => return,
                },
                _ = tick.tick() => {
                    if self.is_abandoned() {
                        tracing::info!(room = %short(&self.state.id), "everyone has been offline for the grace period; closing room");
                        self.closing = true;
                    } else if self.conns.is_empty()
                        && self.last_activity.elapsed() >= self.ctx.config.idle_unload
                        && self.try_unload().await
                    {
                        return;
                    }
                }
            }
        }
    }

    fn handle(&mut self, msg: RoomMsg) {
        self.last_activity = Instant::now();
        if self.closing {
            // The room is being deleted: answer as if it were already gone.
            // Dropped reply channels read as "room not found" to the caller.
            if let RoomMsg::Connect { reply, .. } = msg {
                let _ = reply.send(Err(err("room_not_found", "This room has closed")));
            }
            return;
        }
        match msg {
            RoomMsg::Join { name, reply } => {
                let _ = reply.send(self.join(name));
            }
            RoomMsg::Status { reply } => {
                let _ = reply.send(RoomStatusResponse {
                    exists: true,
                    status: Some(self.state.status),
                    player_count: self.state.members.len() as u32,
                    joinable: view::joinable(&self.state),
                });
            }
            RoomMsg::Connect { conn, token, tx, reply } => self.connect(conn, token, tx, reply),
            RoomMsg::Disconnect { conn } => self.drop_conns(&[conn]),
            RoomMsg::Command { conn, id, cmd } => self.command(conn, id, cmd),
            RoomMsg::GraceExpired { player, generation } => {
                if self.grace.get(&player) == Some(&generation)
                    && !self.is_connected(&player)
                    && self.state.status == RoomStatus::Waiting
                    && self.state.member(&player).is_some()
                {
                    tracing::info!(room = %short(&self.state.id), player = %short(&player), "removed after disconnect grace period");
                    self.remove_member(&player, "disconnected");
                    self.commit();
                }
            }
            RoomMsg::CheckLeader => {
                if self.maybe_hand_off_leadership() {
                    self.commit();
                }
            }
            RoomMsg::Shutdown { .. } => unreachable!("handled in run"),
        }
    }

    // ---------------------------------------------------------------- lobby

    fn join(&mut self, name: Option<String>) -> Result<JoinRoomResponse, JoinError> {
        if self.state.status != RoomStatus::Waiting {
            return Err(JoinError::GameInProgress);
        }
        if self.state.members.len() >= MAX_PLAYERS {
            return Err(JoinError::RoomFull);
        }
        let name = clean_name(name.as_deref().unwrap_or(""))
            .unwrap_or_else(|| format!("Player {}", self.state.members.len() + 1));
        let member = Member { id: uuid::Uuid::new_v4().to_string(), name, token: new_token(), ready: false };
        let resp =
            JoinRoomResponse { room_id: self.state.id.clone(), player_id: member.id.clone(), token: member.token.clone() };
        tracing::info!(room = %short(&self.state.id), player = %short(&member.id), "player joined");
        let id = member.id.clone();
        self.state.members.push(member);
        // Joined over HTTP; not connected until their socket arrives.
        self.offline_since.insert(id.clone(), tokio::time::Instant::now());
        self.schedule_grace(&id);
        self.commit();
        Ok(resp)
    }

    fn remove_member(&mut self, player: &str, reason: &str) {
        self.remove_member_with(player, reason, None);
    }

    /// Remove a member and close their connections. `first` is sent to one of
    /// those connections before it is closed (the ack of their own `leave`).
    fn remove_member_with(&mut self, player: &str, reason: &str, first: Option<(ConnId, Utf8Bytes)>) {
        self.state.members.retain(|m| m.id != player);
        self.grace.remove(player);
        self.offline_since.remove(player);
        let doomed: Vec<ConnId> = self.conns.iter().filter(|(_, c)| c.player == player).map(|(id, _)| *id).collect();
        let rejected = encode(&ServerMessage::Rejected { error: err("removed", reason) });
        for id in doomed {
            if let Some(c) = self.conns.remove(&id) {
                if let Some((first_id, msg)) = &first
                    && *first_id == id
                {
                    let _ = c.tx.try_send(msg.clone());
                }
                let _ = c.tx.try_send(rejected.clone());
            }
        }
        self.note_if_empty();
        if self.state.members.is_empty() {
            tracing::info!(room = %short(&self.state.id), "last player left; closing room");
            self.closing = true;
        }
    }

    /// Keep `empty_since` in step with whether anyone is connected.
    fn note_if_empty(&mut self) {
        if self.conns.is_empty() {
            self.empty_since.get_or_insert_with(tokio::time::Instant::now);
        } else {
            self.empty_since = None;
        }
    }

    /// Nobody has been connected for the grace period. Applies in a game too:
    /// a game everyone walked away from is over.
    fn is_abandoned(&self) -> bool {
        self.conns.is_empty() && self.empty_since.is_some_and(|t| t.elapsed() >= self.ctx.config.lobby_grace)
    }

    /// Leaving is allowed in the lobby and from the results screen of a
    /// finished game, never in the middle of one.
    fn require_can_leave(&self) -> Result<(), ErrorBody> {
        let ended = self.state.game.as_ref().is_some_and(|g| g.game.phase == Phase::Ended);
        if self.state.status == RoomStatus::Waiting || ended {
            Ok(())
        } else {
            Err(err("game_in_progress", "You can't leave in the middle of a game"))
        }
    }

    fn is_connected(&self, player: &str) -> bool {
        self.conns.values().any(|c| c.player == player)
    }

    fn connected_players(&self) -> HashSet<String> {
        self.conns.values().map(|c| c.player.clone()).collect()
    }

    fn schedule_grace(&mut self, player: &str) {
        if self.state.status != RoomStatus::Waiting || self.is_connected(player) {
            return;
        }
        let generation = self.next_generation;
        self.next_generation += 1;
        self.grace.insert(player.to_owned(), generation);
        let me = self.me.clone();
        let player = player.to_owned();
        let delay = self.ctx.config.lobby_grace;
        tokio::spawn(async move {
            tokio::time::sleep(delay).await;
            if let Some(tx) = me.upgrade() {
                let _ = tx.send(RoomMsg::GraceExpired { player, generation }).await;
            }
        });
    }

    /// Re-check the leader once the handoff delay has passed.
    fn schedule_leader_check(&mut self) {
        if self.state.status != RoomStatus::Waiting || self.state.members.len() < 2 {
            return;
        }
        let me = self.me.clone();
        let delay = self.ctx.config.leader_handoff;
        tokio::spawn(async move {
            tokio::time::sleep(delay).await;
            if let Some(tx) = me.upgrade() {
                let _ = tx.send(RoomMsg::CheckLeader).await;
            }
        });
    }

    /// In a waiting lobby, if the leader has been offline for `leader_handoff`
    /// and someone else is connected, the first connected member becomes leader
    /// (moved to the front; the old leader keeps their seat). Returns whether
    /// anything changed.
    fn maybe_hand_off_leadership(&mut self) -> bool {
        if self.state.status != RoomStatus::Waiting {
            return false;
        }
        let Some(leader) = self.state.leader().map(|m| m.id.clone()) else {
            return false;
        };
        if self.is_connected(&leader) {
            return false;
        }
        let Some(since) = self.offline_since.get(&leader) else {
            return false;
        };
        if since.elapsed() < self.ctx.config.leader_handoff {
            return false;
        }
        let Some(idx) = self.state.members.iter().position(|m| self.is_connected(&m.id)) else {
            return false;
        };
        let mut next = self.state.members.remove(idx);
        next.ready = false;
        tracing::info!(room = %short(&self.state.id), from = %short(&leader), to = %short(&next.id), "leader offline; handing over leadership");
        self.state.members.insert(0, next);
        true
    }

    // ---------------------------------------------------------------- connections

    fn connect(
        &mut self,
        conn: ConnId,
        token: String,
        tx: mpsc::Sender<Utf8Bytes>,
        reply: oneshot::Sender<Result<(), ErrorBody>>,
    ) {
        let Some(member) = self.state.members.iter().find(|m| m.token == token) else {
            let _ = reply.send(Err(err("not_in_room", "You are not in this room")));
            return;
        };
        let player = member.id.clone();
        let was_connected = self.is_connected(&player);
        // Cancel any pending removal.
        self.grace.remove(&player);
        self.offline_since.remove(&player);
        let welcome = encode(&ServerMessage::Welcome { room_id: self.state.id.clone(), player_id: player.clone() });
        if tx.try_send(welcome).is_err() || reply.send(Ok(())).is_err() {
            return;
        }
        self.conns.insert(conn, Conn { player: player.clone(), tx });
        self.note_if_empty();
        if was_connected {
            // Another tab: presence unchanged, just bring this connection up to date.
            let snapshot = self.snapshot_for(&player, &self.connected_players());
            self.send_to(&[conn], snapshot);
        } else {
            // Someone is back: an offline leader may now have someone to hand over to.
            self.maybe_hand_off_leadership();
            self.commit();
        }
    }

    fn drop_conns(&mut self, conns: &[ConnId]) {
        let before = self.connected_players();
        for id in conns {
            self.conns.remove(id);
        }
        self.note_if_empty();
        let after = self.connected_players();
        let gone: Vec<String> = before.difference(&after).cloned().collect();
        if gone.is_empty() {
            return;
        }
        let now = tokio::time::Instant::now();
        let leader = self.state.leader().map(|m| m.id.clone());
        for player in &gone {
            self.offline_since.insert(player.clone(), now);
            self.schedule_grace(player);
        }
        if leader.is_some_and(|l| gone.contains(&l)) {
            self.schedule_leader_check();
        }
        self.commit();
    }

    // ---------------------------------------------------------------- commands

    fn command(&mut self, conn: ConnId, id: u32, cmd: Command) {
        let Some(player) = self.conns.get(&conn).map(|c| c.player.clone()) else {
            return;
        };
        tracing::debug!(room = %short(&self.state.id), player = %short(&player), ?cmd, "command");
        if matches!(cmd, Command::Leave) {
            // The ack has to reach the client before its connection is closed.
            match self.require_can_leave() {
                Ok(()) => {
                    tracing::info!(room = %short(&self.state.id), player = %short(&player), "player left");
                    let ack = encode(&ServerMessage::Ack { id, ok: true, error: None });
                    self.remove_member_with(&player, "You left the room", Some((conn, ack)));
                    self.commit();
                }
                Err(e) => self.send_to(&[conn], encode(&ServerMessage::Ack { id, ok: false, error: Some(e) })),
            }
            return;
        }
        let result = self.apply_command(&player, cmd);
        let ack = match result {
            Ok(changed) => {
                if changed {
                    self.commit();
                }
                ServerMessage::Ack { id, ok: true, error: None }
            }
            Err(e) => ServerMessage::Ack { id, ok: false, error: Some(e) },
        };
        // The connection may have been removed by the command (leave).
        if self.conns.contains_key(&conn) {
            self.send_to(&[conn], encode(&ack));
        }
    }

    /// Returns whether the state changed.
    fn apply_command(&mut self, player: &str, cmd: Command) -> CmdResult {
        let is_leader = self.state.leader().is_some_and(|l| l.id == player);
        match cmd {
            Command::SetReady { ready } => {
                self.require_waiting()?;
                if is_leader {
                    return Err(err("leader_cannot_ready", "The leader starts the game instead"));
                }
                let m = self.member_mut(player)?;
                let changed = m.ready != ready;
                m.ready = ready;
                Ok(changed)
            }
            Command::SetName { name } => {
                let name = clean_name(&name).ok_or_else(|| err("invalid_name", "Names must be 1-20 characters"))?;
                let m = self.member_mut(player)?;
                let changed = m.name != name;
                m.name = name;
                Ok(changed)
            }
            Command::Leave => unreachable!("handled in command()"),
            Command::Kick { player_id } => {
                self.require_waiting()?;
                if !is_leader {
                    return Err(err("not_leader", "Only the leader can remove players"));
                }
                if player_id == player {
                    return Err(err("invalid_target", "Use leave to leave the room yourself"));
                }
                if !self.state.members.iter().any(|m| m.id == player_id) {
                    return Err(err("not_in_room", "That player is not in this room"));
                }
                tracing::info!(room = %short(&self.state.id), player = %short(&player_id), by = %short(player), "player removed by leader");
                self.remove_member(&player_id, "The leader removed you from the room");
                Ok(true)
            }
            Command::Start { deck_strategy } => {
                self.require_waiting()?;
                if !is_leader {
                    return Err(err("not_leader", "Only the leader can start the game"));
                }
                // Everyone must be ready, online or not. Anyone holding things
                // up can be removed by the leader (`kick`).
                if self.state.members.iter().skip(1).any(|m| !m.ready) {
                    return Err(err("players_not_ready", "Players are not ready"));
                }
                let n = self.state.members.len();
                if n < 2 {
                    return Err(err("not_enough_players", "Need at least 2 players to start"));
                }
                let game = Game::new(n, deck_strategy, &mut self.rng);
                let session = GameSession {
                    id: uuid::Uuid::new_v4().to_string(),
                    game,
                    seats: self.state.members.iter().map(|m| m.id.clone()).collect(),
                    seat_names: self.state.members.iter().map(|m| m.name.clone()).collect(),
                    last_action: None,
                    action_seq: 0,
                };
                tracing::info!(room = %short(&self.state.id), game = %short(&session.id), players = n, ?deck_strategy, "game started");
                self.state.game = Some(session);
                self.state.status = RoomStatus::InGame;
                self.grace.clear();
                Ok(true)
            }
            Command::SelectFaceUp { card_ids } => self.game_action(player, Action::SelectFaceUp { cards: card_ids }),
            Command::Play { card_ids } => self.game_action(player, Action::Play { cards: card_ids }),
            Command::PlayFaceDown { slot } => self.game_action(player, Action::PlayFaceDown { slot: slot as usize }),
            Command::PickUp { face_up_card_ids } => {
                self.game_action(player, Action::PickUp { face_up: face_up_card_ids })
            }
            Command::PlayAgain => {
                let ended = self.state.game.as_ref().is_some_and(|s| s.game.phase == Phase::Ended);
                if !ended {
                    return Err(err("game_not_ended", "The game has not ended yet"));
                }
                if self.state.status == RoomStatus::Waiting {
                    return Ok(false);
                }
                self.state.status = RoomStatus::Waiting;
                for m in &mut self.state.members {
                    m.ready = false;
                }
                let idle: Vec<String> = self.state.members.iter().map(|m| m.id.clone()).collect();
                for p in idle {
                    self.schedule_grace(&p);
                }
                // A leader who went away during the game may hand over now or later.
                self.maybe_hand_off_leadership();
                self.schedule_leader_check();
                Ok(true)
            }
        }
    }

    fn require_waiting(&self) -> Result<(), ErrorBody> {
        if self.state.status != RoomStatus::Waiting {
            return Err(err("game_in_progress", "A game is in progress"));
        }
        Ok(())
    }

    fn member_mut(&mut self, player: &str) -> Result<&mut Member, ErrorBody> {
        self.state.members.iter_mut().find(|m| m.id == player).ok_or_else(|| err("not_in_room", "You are not in this room"))
    }

    fn game_action(&mut self, player: &str, action: Action) -> CmdResult {
        if self.state.status != RoomStatus::InGame {
            return Err(err("no_game", "There is no game in progress"));
        }
        let events = {
            let session = self.state.game.as_mut().ok_or_else(|| err("no_game", "There is no game in progress"))?;
            let seat = session.seat_of(player).ok_or_else(|| err("not_in_game", "You are not in this game"))?;
            session.game.apply(seat, action, &mut self.rng).map_err(|e| err(e.code(), &e.to_string()))?
        };
        let seats = self.state.game.as_ref().expect("game exists").seats.clone();
        if let Some(mut action) = last_action(&events, &seats, |p| self.state.name_of(p)) {
            let session = self.state.game.as_mut().expect("game exists");
            session.action_seq += 1;
            action.seq = session.action_seq;
            session.last_action = Some(action);
        }
        if events.iter().any(|e| matches!(e, Event::Won { .. })) {
            tracing::info!(room = %short(&self.state.id), "game ended");
        }
        Ok(true)
    }

    // ---------------------------------------------------------------- output

    /// Record a change: bump the version, persist, and push snapshots.
    fn commit(&mut self) {
        self.state.version += 1;
        self.state.updated_at = now_secs();
        let _ = self.ctx.persist.send(PersistOp::Save { state: Box::new(self.state.clone()), done: None });
        self.broadcast();
    }

    fn snapshot_for(&self, player: &str, connected: &HashSet<String>) -> Utf8Bytes {
        encode(&ServerMessage::Snapshot {
            version: self.state.version,
            lobby: view::lobby_state(&self.state, connected),
            game: view::player_view(&self.state, player, connected),
        })
    }

    fn broadcast(&mut self) {
        let connected = self.connected_players();
        let mut by_player: HashMap<&str, Vec<ConnId>> = HashMap::new();
        for (id, c) in &self.conns {
            by_player.entry(c.player.as_str()).or_default().push(*id);
        }
        let mut dead = Vec::new();
        for (player, conns) in by_player {
            let snapshot = self.snapshot_for(player, &connected);
            for id in conns {
                if self.conns[&id].tx.try_send(snapshot.clone()).is_err() {
                    dead.push(id);
                }
            }
        }
        if !dead.is_empty() {
            // Slow or closed connections are dropped; the client reconnects and
            // receives a fresh snapshot.
            tracing::debug!(room = %short(&self.state.id), count = dead.len(), "dropping unresponsive connections");
            self.drop_conns(&dead);
        }
    }

    fn send_to(&mut self, conns: &[ConnId], msg: Utf8Bytes) {
        let mut dead = Vec::new();
        for id in conns {
            if let Some(c) = self.conns.get(id)
                && c.tx.try_send(msg.clone()).is_err()
            {
                dead.push(*id);
            }
        }
        if !dead.is_empty() {
            self.drop_conns(&dead);
        }
    }

    // ---------------------------------------------------------------- lifecycle

    async fn persist_and_wait(&self) {
        let (done, wait) = oneshot::channel();
        let op = if self.state.members.is_empty() {
            PersistOp::Delete { id: self.state.id.clone(), done: Some(done) }
        } else {
            PersistOp::Save { state: Box::new(self.state.clone()), done: Some(done) }
        };
        if self.ctx.persist.send(op).is_ok() {
            let _ = wait.await;
        }
    }

    /// Delete the room. Messages that raced with closing reach a room that no
    /// longer exists (`room_not_found`).
    async fn close(&mut self) -> bool {
        self.state.members.clear();
        let leftover: Vec<ConnId> = self.conns.keys().copied().collect();
        let closed = encode(&ServerMessage::Rejected { error: err("room_not_found", "This room has closed") });
        for id in leftover {
            if let Some(c) = self.conns.remove(&id) {
                let _ = c.tx.try_send(closed.clone());
            }
        }
        self.try_unload().await
    }

    /// Write the room to the database and remove it from memory. Messages that
    /// raced with the unload are forwarded to a freshly loaded instance.
    async fn try_unload(&mut self) -> bool {
        self.persist_and_wait().await;
        let mut rooms = self.ctx.rooms.lock().await;
        if !self.rx.is_empty() {
            return false;
        }
        rooms.remove(&self.state.id);
        self.rx.close();
        drop(rooms);
        tracing::info!(room = %short(&self.state.id), "room unloaded");
        while let Some(msg) = self.rx.recv().await {
            if let RoomMsg::Shutdown { done } = msg {
                let _ = done.send(());
                continue;
            }
            let _ = self.ctx.send(&self.state.id, msg).await;
        }
        true
    }
}

pub fn encode(msg: &ServerMessage) -> Utf8Bytes {
    Utf8Bytes::from(serde_json::to_string(msg).expect("server message serializes"))
}

fn clean_name(name: &str) -> Option<String> {
    let name: String = name.trim().chars().filter(|c| !c.is_control()).collect();
    if name.is_empty() || name.chars().count() > MAX_NAME_LEN { None } else { Some(name) }
}

fn new_token() -> String {
    use rand::Rng;
    let mut bytes = [0u8; 32];
    rand::rng().fill_bytes(&mut bytes);
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// Summarise one command's engine events for the UI.
fn last_action(events: &[Event], seats: &[String], name_of: impl Fn(&str) -> String) -> Option<LastAction> {
    let mk = |kind, seat: Seat| LastAction {
        seq: 0,
        kind,
        player_id: seats[seat].clone(),
        player_name: name_of(&seats[seat]),
        cards: Vec::new(),
        blow_up_reason: None,
        picked_up_count: None,
        from_face_down: false,
    };
    let blown = events.iter().find_map(|e| match e {
        Event::PileBlown { reason, .. } => Some(*reason),
        _ => None,
    });
    for e in events {
        match e {
            Event::Started { first, .. } => return Some(mk(LastActionType::GameStarted, *first)),
            Event::Played { seat, cards, from_face_down } => {
                let mut a = mk(if blown.is_some() { LastActionType::BlowUp } else { LastActionType::PlayCards }, *seat);
                a.cards = cards.clone();
                a.blow_up_reason = blown;
                a.from_face_down = *from_face_down;
                return Some(a);
            }
            Event::FaceDownFailed { seat, card, picked_up } => {
                let mut a = mk(LastActionType::PickupPile, *seat);
                a.cards = vec![*card];
                a.picked_up_count = Some(*picked_up as u32);
                a.from_face_down = true;
                return Some(a);
            }
            Event::PickedUp { seat, pile_count, face_up } => {
                let mut a = mk(LastActionType::PickupPile, *seat);
                a.cards = face_up.clone();
                a.picked_up_count = Some((pile_count + face_up.len()) as u32);
                return Some(a);
            }
            _ => {}
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_are_cleaned() {
        assert_eq!(clean_name("  Ann  ").as_deref(), Some("Ann"));
        assert_eq!(clean_name("   "), None);
        assert_eq!(clean_name(&"x".repeat(21)), None);
        assert_eq!(clean_name("a\u{0007}b").as_deref(), Some("ab"));
    }

    #[test]
    fn tokens_are_long_and_random() {
        let a = new_token();
        assert_eq!(a.len(), 64);
        assert_ne!(a, new_token());
    }
}
