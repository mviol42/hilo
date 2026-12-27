//! Build the per-player views sent to clients. Hidden information (other
//! players' hands, face-down cards, the deck) never leaves this module.

use std::collections::{BTreeMap, HashSet};

use hilo_protocol::{LobbyState, OtherPlayerView, Player, PlayerView, RoomStatus};

use crate::room::RoomState;

pub fn lobby_state(state: &RoomState, connected: &HashSet<String>) -> LobbyState {
    let leader_id = state.leader().map(|m| m.id.clone()).unwrap_or_default();
    LobbyState {
        id: state.id.clone(),
        players: state
            .members
            .iter()
            .map(|m| Player {
                id: m.id.clone(),
                name: m.name.clone(),
                is_leader: m.id == leader_id,
                is_ready: m.ready || m.id == leader_id,
                connected: connected.contains(&m.id),
            })
            .collect(),
        leader_id,
        status: state.status,
    }
}

/// The game as `player` may see it, or `None` if they have no seat in it.
pub fn player_view(state: &RoomState, player: &str, connected: &HashSet<String>) -> Option<PlayerView> {
    let session = state.game.as_ref()?;
    let seat = session.seat_of(player)?;
    let game = &session.game;
    let me = &game.players[seat];
    let n = session.seats.len();

    let player_names: BTreeMap<String, String> =
        session.seats.iter().map(|p| (p.clone(), state.name_of(p))).collect();
    let other_players = (1..n)
        .map(|offset| (seat + offset) % n)
        .map(|s| {
            let p = &game.players[s];
            let id = &session.seats[s];
            OtherPlayerView {
                id: id.clone(),
                name: player_names[id].clone(),
                hand_count: p.hand.len() as u32,
                face_up: p.face_up.clone(),
                face_down_count: p.face_down_remaining() as u32,
                face_up_chosen: p.face_up_chosen,
                connected: connected.contains(id),
            }
        })
        .collect();

    let is_my_turn = game.phase == hilo_engine::Phase::Playing && game.active == seat;
    let winner = game.winner.map(|s| session.seats[s].clone());
    Some(PlayerView {
        id: session.id.clone(),
        phase: game.phase,
        my_hand: me.hand.clone(),
        my_face_up: me.face_up.clone(),
        my_face_up_chosen: me.face_up_chosen,
        my_face_down_count: me.face_down_remaining() as u32,
        my_face_down_played: me.face_down.iter().map(Option::is_none).collect(),
        other_players,
        pile: game.pile.clone(),
        deck_count: game.deck.len() as u32,
        active_player_id: session.seats[game.active].clone(),
        playable_cards: is_my_turn.then(|| game.playable_cards(seat)),
        opening_rank: if is_my_turn { game.opening_rank } else { None },
        winner_name: winner.as_ref().map(|w| player_names[w].clone()),
        winner,
        player_names,
        last_action: session.last_action.clone(),
        turn_order: session.seats.clone(),
        state_version: state.version,
    })
}

/// Whether the room is accepting new players.
pub fn joinable(state: &RoomState) -> bool {
    state.status == RoomStatus::Waiting && state.members.len() < hilo_protocol::MAX_PLAYERS
}
