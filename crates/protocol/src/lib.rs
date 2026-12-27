//! Wire protocol shared by the server and (via generated TypeScript) the frontend.
//!
//! WebSocket: the client connects to `/ws?room=<id>&token=<token>`. The server
//! replies with `welcome` and a `snapshot`, then pushes a new `snapshot`
//! (with a strictly higher `version`) after every change to the room. Commands
//! are sent as `cmd` frames and answered with an `ack` carrying the same id;
//! the snapshot that results from a command is always sent before its ack.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use ts_rs::TS;

pub use hilo_engine::{BlowUpReason, Card, CardId, DeckStrategy, Phase, Rank, Suit};

// ------------------------------------------------------------------ lobby

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct Player {
    pub id: String,
    pub name: String,
    pub is_leader: bool,
    pub is_ready: bool,
    /// At least one live connection right now.
    pub connected: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
#[ts(export)]
pub enum RoomStatus {
    Waiting,
    InGame,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct LobbyState {
    pub id: String,
    pub players: Vec<Player>,
    pub leader_id: String,
    pub status: RoomStatus,
}

// ------------------------------------------------------------------ game view

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct OtherPlayerView {
    pub id: String,
    pub name: String,
    pub hand_count: u32,
    pub face_up: Vec<Card>,
    pub face_down_count: u32,
    pub face_up_chosen: bool,
    pub connected: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
#[ts(export)]
pub enum LastActionType {
    PlayCards,
    PickupPile,
    BlowUp,
    GameStarted,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct LastAction {
    /// Increments with every action in a game, so clients animate each once.
    pub seq: u32,
    #[serde(rename = "type")]
    pub kind: LastActionType,
    pub player_id: String,
    pub player_name: String,
    /// Cards played, or the face-up cards taken with a pickup, or the revealed
    /// face-down card.
    pub cards: Vec<Card>,
    #[serde(skip_serializing_if = "Option::is_none", default)]
    #[ts(optional)]
    pub blow_up_reason: Option<BlowUpReason>,
    #[serde(skip_serializing_if = "Option::is_none", default)]
    #[ts(optional)]
    pub picked_up_count: Option<u32>,
    /// The action was flipping a face-down card.
    pub from_face_down: bool,
}

/// One player's view of the game: other players' hands and everyone's
/// face-down cards are never included.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct PlayerView {
    /// Unique per game (a room can host several games in a row).
    pub id: String,
    pub phase: Phase,
    pub my_hand: Vec<Card>,
    pub my_face_up: Vec<Card>,
    pub my_face_up_chosen: bool,
    pub my_face_down_count: u32,
    /// One entry per face-down slot: true once it has been flipped.
    pub my_face_down_played: Vec<bool>,
    /// Everyone else, in turn order.
    pub other_players: Vec<OtherPlayerView>,
    pub pile: Vec<Card>,
    pub deck_count: u32,
    pub active_player_id: String,
    /// Cards this player may play now; only present on their turn.
    #[serde(skip_serializing_if = "Option::is_none", default)]
    #[ts(optional)]
    pub playable_cards: Option<Vec<Card>>,
    /// Set for the opening turn: the first player must play this rank.
    #[serde(skip_serializing_if = "Option::is_none", default)]
    #[ts(optional)]
    pub opening_rank: Option<Rank>,
    #[serde(skip_serializing_if = "Option::is_none", default)]
    #[ts(optional)]
    pub winner: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none", default)]
    #[ts(optional)]
    pub winner_name: Option<String>,
    #[ts(type = "Record<string, string>")]
    pub player_names: BTreeMap<String, String>,
    #[serde(skip_serializing_if = "Option::is_none", default)]
    #[ts(optional)]
    pub last_action: Option<LastAction>,
    pub turn_order: Vec<String>,
    #[ts(type = "number")]
    pub state_version: u64,
}

// ------------------------------------------------------------------ websocket

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(tag = "type", rename_all = "camelCase")]
#[ts(export)]
pub enum Command {
    SetReady {
        ready: bool,
    },
    Leave,
    /// Leader only, lobby only: remove another player from the room.
    Kick {
        #[serde(rename = "playerId")]
        player_id: String,
    },
    SetName {
        name: String,
    },
    Start {
        #[serde(rename = "deckStrategy", default)]
        deck_strategy: DeckStrategy,
    },
    SelectFaceUp {
        #[serde(rename = "cardIds")]
        card_ids: Vec<CardId>,
    },
    Play {
        #[serde(rename = "cardIds")]
        card_ids: Vec<CardId>,
    },
    PlayFaceDown {
        slot: u8,
    },
    PickUp {
        #[serde(rename = "faceUpCardIds", default)]
        face_up_card_ids: Vec<CardId>,
    },
    /// After a game ends: return the room to the waiting lobby.
    PlayAgain,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(tag = "t", rename_all = "camelCase")]
#[ts(export)]
pub enum ClientMessage {
    Cmd { id: u32, cmd: Command },
    Pong,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct ErrorBody {
    pub code: String,
    pub message: String,
}

impl ErrorBody {
    pub fn new(code: impl Into<String>, message: impl Into<String>) -> Self {
        ErrorBody { code: code.into(), message: message.into() }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(tag = "t", rename_all = "camelCase")]
#[ts(export)]
#[allow(clippy::large_enum_variant)]
pub enum ServerMessage {
    Welcome {
        #[serde(rename = "roomId")]
        room_id: String,
        #[serde(rename = "playerId")]
        player_id: String,
    },
    Snapshot {
        #[ts(type = "number")]
        version: u64,
        lobby: LobbyState,
        game: Option<PlayerView>,
    },
    Ack {
        id: u32,
        ok: bool,
        error: Option<ErrorBody>,
    },
    /// Liveness probe; the client must answer with `pong`.
    Ping,
    /// The connection was refused or ended for good (unknown room or token,
    /// removed from the room). The client should not reconnect.
    Rejected {
        error: ErrorBody,
    },
}

// ------------------------------------------------------------------ http

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct CreateRoomResponse {
    pub room_id: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct RoomStatusResponse {
    pub exists: bool,
    pub status: Option<RoomStatus>,
    pub player_count: u32,
    pub joinable: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct JoinRoomRequest {
    #[serde(default)]
    #[ts(optional)]
    pub name: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct JoinRoomResponse {
    pub room_id: String,
    pub player_id: String,
    /// Secret: authenticates this player. Never shown to other players.
    pub token: String,
}

pub const MAX_NAME_LEN: usize = 20;
pub const MAX_PLAYERS: usize = 12;

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn command_wire_format() {
        let m: ClientMessage =
            serde_json::from_value(json!({"t": "cmd", "id": 3, "cmd": {"type": "play", "cardIds": [4, 9]}})).unwrap();
        assert_eq!(m, ClientMessage::Cmd { id: 3, cmd: Command::Play { card_ids: vec![4, 9] } });
        let m: ClientMessage = serde_json::from_value(json!({"t": "cmd", "id": 1, "cmd": {"type": "start"}})).unwrap();
        assert_eq!(m, ClientMessage::Cmd { id: 1, cmd: Command::Start { deck_strategy: DeckStrategy::Standard } });
        let m: ClientMessage = serde_json::from_value(
            json!({"t": "cmd", "id": 1, "cmd": {"type": "start", "deckStrategy": "mega-explosion"}}),
        )
        .unwrap();
        assert_eq!(m, ClientMessage::Cmd { id: 1, cmd: Command::Start { deck_strategy: DeckStrategy::MegaExplosion } });
        let m: ClientMessage =
            serde_json::from_value(json!({"t": "cmd", "id": 2, "cmd": {"type": "playAgain"}})).unwrap();
        assert_eq!(m, ClientMessage::Cmd { id: 2, cmd: Command::PlayAgain });
        assert_eq!(serde_json::from_value::<ClientMessage>(json!({"t": "pong"})).unwrap(), ClientMessage::Pong);
    }

    #[test]
    fn server_wire_format() {
        let ack = ServerMessage::Ack { id: 5, ok: false, error: Some(ErrorBody::new("not_your_turn", "It's not your turn")) };
        assert_eq!(
            serde_json::to_value(&ack).unwrap(),
            json!({"t": "ack", "id": 5, "ok": false, "error": {"code": "not_your_turn", "message": "It's not your turn"}})
        );
        let card = Card { id: 7, rank: Rank::Ten, suit: Suit::Spades };
        assert_eq!(serde_json::to_value(card).unwrap(), json!({"id": 7, "rank": "10", "suit": "spades"}));
        assert_eq!(serde_json::to_value(RoomStatus::InGame).unwrap(), json!("in_game"));
    }
}
