//! The Hi-Lo rules (see docs/game-rules.md).
//!
//! [`Game::apply`] is atomic: it works on a copy and only commits when the whole
//! action is valid, so a rejected action never leaves partial changes behind.

use std::collections::HashSet;
use std::fmt;

use rand::seq::IndexedRandom;
use rand::{Rng, RngExt};
use serde::{Deserialize, Serialize};

use crate::cards::{CARDS_DEALT_PER_PLAYER, Card, CardId, DeckStrategy, Rank, shuffled_deck, sort_cards};

/// Index of a player in the game (their position in turn order).
pub type Seat = usize;

pub const FACE_UP_COUNT: usize = 3;
pub const FACE_DOWN_COUNT: usize = 3;
pub const HAND_TARGET: usize = 3;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
#[cfg_attr(feature = "ts", derive(ts_rs::TS), ts(export))]
pub enum Phase {
    /// Players are choosing their face-up cards (all at the same time).
    Setup,
    Playing,
    Ended,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlayerCards {
    pub hand: Vec<Card>,
    pub face_up: Vec<Card>,
    /// Fixed slots; `None` once that face-down card has been flipped.
    pub face_down: Vec<Option<Card>>,
    pub face_up_chosen: bool,
}

impl PlayerCards {
    pub fn face_down_remaining(&self) -> usize {
        self.face_down.iter().flatten().count()
    }

    pub fn has_no_cards(&self) -> bool {
        self.hand.is_empty() && self.face_up.is_empty() && self.face_down_remaining() == 0
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Game {
    pub players: Vec<PlayerCards>,
    pub deck: Vec<Card>,
    pub pile: Vec<Card>,
    pub discard: Vec<Card>,
    pub phase: Phase,
    pub active: Seat,
    /// Set for the opening turn: the first player must play this rank.
    pub opening_rank: Option<Rank>,
    pub winner: Option<Seat>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum Action {
    SelectFaceUp { cards: Vec<CardId> },
    /// Play cards of one rank from hand, or from face-up once the hand is empty.
    /// If the play empties the hand, face-up cards of the same rank may be added
    /// (the "bonus play").
    Play { cards: Vec<CardId> },
    PlayFaceDown { slot: usize },
    /// Pick up the pile. When playing from face-up cards, the player also takes
    /// one or more face-up cards of a single rank (`face_up`).
    PickUp { face_up: Vec<CardId> },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[cfg_attr(feature = "ts", derive(ts_rs::TS), ts(export))]
pub enum BlowUpReason {
    Ten,
    FourOfAKind,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum Event {
    FaceUpChosen { seat: Seat },
    Started { first: Seat, opening_rank: Option<Rank> },
    Played { seat: Seat, cards: Vec<Card>, from_face_down: bool },
    PileBlown { seat: Seat, reason: BlowUpReason },
    FaceDownFailed { seat: Seat, card: Card, picked_up: usize },
    PickedUp { seat: Seat, pile_count: usize, face_up: Vec<Card> },
    Won { seat: Seat },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RuleError {
    UnknownSeat,
    WrongPhase,
    NotYourTurn,
    AlreadyChoseFaceUp,
    MustChooseThree,
    NoCardsSelected,
    DuplicateCard,
    CardNotYours,
    MixedRanks,
    NotPlayable,
    MustPlayHandFirst,
    BonusRequiresWholeHand,
    OpeningRankRequired(Rank),
    MustPlayIfPossible,
    PickUpFaceUpNotAllowed,
    PickUpNeedsFaceUp,
    UseFaceDown,
    FaceDownNotAvailable,
    InvalidSlot,
    SlotAlreadyPlayed,
}

impl RuleError {
    /// Stable machine-readable code, used by the wire protocol.
    pub fn code(&self) -> &'static str {
        match self {
            RuleError::UnknownSeat => "unknown_player",
            RuleError::WrongPhase => "wrong_phase",
            RuleError::NotYourTurn => "not_your_turn",
            RuleError::AlreadyChoseFaceUp => "already_chose_face_up",
            RuleError::MustChooseThree => "must_choose_three",
            RuleError::NoCardsSelected => "no_cards_selected",
            RuleError::DuplicateCard => "duplicate_card",
            RuleError::CardNotYours => "card_not_yours",
            RuleError::MixedRanks => "mixed_ranks",
            RuleError::NotPlayable => "not_playable",
            RuleError::MustPlayHandFirst => "must_play_hand_first",
            RuleError::BonusRequiresWholeHand => "bonus_requires_whole_hand",
            RuleError::OpeningRankRequired(_) => "opening_rank_required",
            RuleError::MustPlayIfPossible => "must_play_if_possible",
            RuleError::PickUpFaceUpNotAllowed => "pick_up_face_up_not_allowed",
            RuleError::PickUpNeedsFaceUp => "pick_up_needs_face_up",
            RuleError::UseFaceDown => "use_face_down",
            RuleError::FaceDownNotAvailable => "face_down_not_available",
            RuleError::InvalidSlot => "invalid_slot",
            RuleError::SlotAlreadyPlayed => "slot_already_played",
        }
    }
}

impl fmt::Display for RuleError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let msg = match self {
            RuleError::UnknownSeat => "You are not in this game",
            RuleError::WrongPhase => "That can't be done right now",
            RuleError::NotYourTurn => "It's not your turn",
            RuleError::AlreadyChoseFaceUp => "You already chose your face-up cards",
            RuleError::MustChooseThree => "Choose exactly 3 cards from your hand",
            RuleError::NoCardsSelected => "Select at least one card",
            RuleError::DuplicateCard => "A card was selected twice",
            RuleError::CardNotYours => "You don't have that card",
            RuleError::MixedRanks => "All cards played together must be the same rank",
            RuleError::NotPlayable => "That card can't be played on the pile",
            RuleError::MustPlayHandFirst => "Play from your hand first",
            RuleError::BonusRequiresWholeHand => {
                "Face-up cards can only be added when the play empties your hand"
            }
            RuleError::OpeningRankRequired(rank) => {
                return write!(f, "The opening play must be your lowest card ({})", rank_label(*rank));
            }
            RuleError::MustPlayIfPossible => "You have a playable card, so you must play",
            RuleError::PickUpFaceUpNotAllowed => "Face-up cards are only picked up when playing from them",
            RuleError::PickUpNeedsFaceUp => "Choose face-up cards of one rank to pick up with the pile",
            RuleError::UseFaceDown => "Flip one of your face-down cards",
            RuleError::FaceDownNotAvailable => "Face-down cards are played after your hand and face-up cards",
            RuleError::InvalidSlot => "There is no such face-down card",
            RuleError::SlotAlreadyPlayed => "That face-down card was already played",
        };
        f.write_str(msg)
    }
}

impl std::error::Error for RuleError {}

fn rank_label(rank: Rank) -> &'static str {
    match rank {
        Rank::Two => "2",
        Rank::Three => "3",
        Rank::Four => "4",
        Rank::Five => "5",
        Rank::Six => "6",
        Rank::Seven => "7",
        Rank::Eight => "8",
        Rank::Nine => "9",
        Rank::Ten => "10",
        Rank::Jack => "J",
        Rank::Queen => "Q",
        Rank::King => "K",
        Rank::Ace => "A",
    }
}

/// Can a card of `rank` be played on `pile`?
pub fn is_playable(rank: Rank, pile: &[Card]) -> bool {
    if rank.is_special() {
        return true;
    }
    // 8s are invisible: compare against the first non-8 card from the top.
    let Some(top) = pile.iter().rev().find(|c| c.rank != Rank::Eight) else {
        return true;
    };
    if top.rank == Rank::Seven {
        rank.value() <= Rank::Seven.value()
    } else {
        rank.value() >= top.rank.value()
    }
}

/// The top four cards share a rank (8s count here).
fn top_four_match(pile: &[Card]) -> bool {
    pile.len() >= 4 && {
        let top = &pile[pile.len() - 4..];
        top.iter().all(|c| c.rank == top[0].rank)
    }
}

impl Game {
    /// Shuffle and deal a new game.
    pub fn new<R: Rng + ?Sized>(players: usize, strategy: DeckStrategy, rng: &mut R) -> Game {
        assert!(players >= 2, "a game needs at least two players");
        let mut deck = shuffled_deck(players, strategy, rng);
        let mut seats = Vec::with_capacity(players);
        for _ in 0..players {
            let dealt: Vec<Card> = deck.split_off(deck.len() - CARDS_DEALT_PER_PLAYER);
            let mut hand = dealt[FACE_DOWN_COUNT..].to_vec();
            sort_cards(&mut hand);
            seats.push(PlayerCards {
                face_down: dealt[..FACE_DOWN_COUNT].iter().copied().map(Some).collect(),
                hand,
                face_up: Vec::new(),
                face_up_chosen: false,
            });
        }
        Game {
            players: seats,
            deck,
            pile: Vec::new(),
            discard: Vec::new(),
            phase: Phase::Setup,
            active: 0,
            opening_rank: None,
            winner: None,
        }
    }

    /// Apply `action` for `seat`. On error the game is unchanged.
    pub fn apply<R: Rng + ?Sized>(
        &mut self,
        seat: Seat,
        action: Action,
        rng: &mut R,
    ) -> Result<Vec<Event>, RuleError> {
        if seat >= self.players.len() {
            return Err(RuleError::UnknownSeat);
        }
        let mut next = self.clone();
        let mut events = Vec::new();
        match action {
            Action::SelectFaceUp { cards } => next.select_face_up(seat, &cards, rng, &mut events)?,
            Action::Play { cards } => next.play(seat, &cards, &mut events)?,
            Action::PlayFaceDown { slot } => next.play_face_down(seat, slot, &mut events)?,
            Action::PickUp { face_up } => next.pick_up(seat, &face_up, &mut events)?,
        }
        *self = next;
        Ok(events)
    }

    pub fn next_seat(&self, seat: Seat) -> Seat {
        (seat + 1) % self.players.len()
    }

    /// Cards `seat` could legally play right now (respecting the opening rank).
    /// Empty when it's not their turn or when they are on face-down cards.
    pub fn playable_cards(&self, seat: Seat) -> Vec<Card> {
        if self.phase != Phase::Playing || seat != self.active {
            return Vec::new();
        }
        let p = &self.players[seat];
        let source = if !p.hand.is_empty() { &p.hand } else { &p.face_up };
        source
            .iter()
            .filter(|c| is_playable(c.rank, &self.pile))
            .filter(|c| self.opening_rank.is_none_or(|r| r == c.rank))
            .copied()
            .collect()
    }

    /// Every card in the game, wherever it is (for invariant checks).
    pub fn all_cards(&self) -> Vec<Card> {
        let mut all: Vec<Card> = self.deck.iter().chain(&self.pile).chain(&self.discard).copied().collect();
        for p in &self.players {
            all.extend(p.hand.iter().chain(&p.face_up).copied());
            all.extend(p.face_down.iter().flatten().copied());
        }
        all
    }

    /// A representative set of legal actions for `seat` (used by tests and bots).
    pub fn legal_actions(&self, seat: Seat) -> Vec<Action> {
        let p = &self.players[seat];
        match self.phase {
            Phase::Ended => Vec::new(),
            Phase::Setup if p.face_up_chosen => Vec::new(),
            Phase::Setup => {
                let ids: Vec<CardId> = p.hand.iter().map(|c| c.id).collect();
                vec![
                    Action::SelectFaceUp { cards: ids[..3].to_vec() },
                    Action::SelectFaceUp { cards: ids[ids.len() - 3..].to_vec() },
                ]
            }
            Phase::Playing if seat != self.active => Vec::new(),
            Phase::Playing => {
                let playable = self.playable_cards(seat);
                let mut actions = Vec::new();
                if !p.hand.is_empty() || !p.face_up.is_empty() {
                    let mut ranks: Vec<Rank> = playable.iter().map(|c| c.rank).collect();
                    ranks.sort();
                    ranks.dedup();
                    for rank in ranks {
                        let of_rank: Vec<CardId> =
                            playable.iter().filter(|c| c.rank == rank).map(|c| c.id).collect();
                        actions.push(Action::Play { cards: vec![of_rank[0]] });
                        if of_rank.len() > 1 {
                            actions.push(Action::Play { cards: of_rank.clone() });
                        }
                        // Bonus: the whole hand is this rank, so add matching face-up cards.
                        if !p.hand.is_empty() && of_rank.len() == p.hand.len() {
                            let bonus: Vec<CardId> =
                                p.face_up.iter().filter(|c| c.rank == rank).map(|c| c.id).collect();
                            if !bonus.is_empty() {
                                actions.push(Action::Play { cards: [of_rank, bonus].concat() });
                            }
                        }
                    }
                    if actions.is_empty() {
                        let face_up = if p.hand.is_empty() {
                            let rank = p.face_up[0].rank;
                            p.face_up.iter().filter(|c| c.rank == rank).map(|c| c.id).collect()
                        } else {
                            Vec::new()
                        };
                        actions.push(Action::PickUp { face_up });
                    }
                } else {
                    for (slot, card) in p.face_down.iter().enumerate() {
                        if card.is_some() {
                            actions.push(Action::PlayFaceDown { slot });
                        }
                    }
                }
                actions
            }
        }
    }

    fn select_face_up<R: Rng + ?Sized>(
        &mut self,
        seat: Seat,
        ids: &[CardId],
        rng: &mut R,
        events: &mut Vec<Event>,
    ) -> Result<(), RuleError> {
        if self.phase != Phase::Setup {
            return Err(RuleError::WrongPhase);
        }
        let p = &mut self.players[seat];
        if p.face_up_chosen {
            return Err(RuleError::AlreadyChoseFaceUp);
        }
        if ids.len() != FACE_UP_COUNT {
            return Err(RuleError::MustChooseThree);
        }
        ensure_unique(ids)?;
        if !ids.iter().all(|id| p.hand.iter().any(|c| c.id == *id)) {
            return Err(RuleError::CardNotYours);
        }
        let (chosen, rest): (Vec<Card>, Vec<Card>) = p.hand.iter().partition(|c| ids.contains(&c.id));
        p.face_up = chosen;
        p.hand = rest;
        p.face_up_chosen = true;
        events.push(Event::FaceUpChosen { seat });

        if self.players.iter().all(|p| p.face_up_chosen) {
            self.start(rng, events);
        }
        Ok(())
    }

    /// The player holding the lowest non-special card in hand goes first
    /// (ties broken at random) and must open with that rank.
    fn start<R: Rng + ?Sized>(&mut self, rng: &mut R, events: &mut Vec<Event>) {
        let lowest: Vec<Option<Rank>> = self
            .players
            .iter()
            .map(|p| p.hand.iter().map(|c| c.rank).filter(|r| !r.is_special()).min())
            .collect();
        let best = lowest.iter().flatten().min().copied();
        let (first, opening_rank) = match best {
            Some(rank) => {
                let candidates: Vec<Seat> = (0..self.players.len()).filter(|s| lowest[*s] == Some(rank)).collect();
                (*candidates.choose(rng).expect("at least one candidate"), Some(rank))
            }
            None => (rng.random_range(0..self.players.len()), None),
        };
        self.phase = Phase::Playing;
        self.active = first;
        self.opening_rank = opening_rank;
        events.push(Event::Started { first, opening_rank });
    }

    fn require_turn(&self, seat: Seat) -> Result<(), RuleError> {
        if self.phase != Phase::Playing {
            return Err(RuleError::WrongPhase);
        }
        if seat != self.active {
            return Err(RuleError::NotYourTurn);
        }
        Ok(())
    }

    fn play(&mut self, seat: Seat, ids: &[CardId], events: &mut Vec<Event>) -> Result<(), RuleError> {
        self.require_turn(seat)?;
        if ids.is_empty() {
            return Err(RuleError::NoCardsSelected);
        }
        ensure_unique(ids)?;
        let p = &self.players[seat];
        let mut played = Vec::with_capacity(ids.len());
        let mut from_hand = 0;
        for id in ids {
            if let Some(c) = p.hand.iter().find(|c| c.id == *id) {
                from_hand += 1;
                played.push(*c);
            } else if let Some(c) = p.face_up.iter().find(|c| c.id == *id) {
                played.push(*c);
            } else {
                return Err(RuleError::CardNotYours);
            }
        }
        let rank = played[0].rank;
        if played.iter().any(|c| c.rank != rank) {
            return Err(RuleError::MixedRanks);
        }
        let from_face_up = played.len() - from_hand;
        if !p.hand.is_empty() {
            if from_hand == 0 {
                return Err(RuleError::MustPlayHandFirst);
            }
            if from_face_up > 0 && from_hand != p.hand.len() {
                return Err(RuleError::BonusRequiresWholeHand);
            }
        }
        if let Some(required) = self.opening_rank
            && rank != required
        {
            return Err(RuleError::OpeningRankRequired(required));
        }
        if !is_playable(rank, &self.pile) {
            return Err(RuleError::NotPlayable);
        }

        let p = &mut self.players[seat];
        p.hand.retain(|c| !ids.contains(&c.id));
        p.face_up.retain(|c| !ids.contains(&c.id));
        self.pile.extend(&played);
        self.opening_rank = None;
        events.push(Event::Played { seat, cards: played, from_face_down: false });
        self.finish_play(seat, rank, events);
        Ok(())
    }

    fn play_face_down(&mut self, seat: Seat, slot: usize, events: &mut Vec<Event>) -> Result<(), RuleError> {
        self.require_turn(seat)?;
        let p = &mut self.players[seat];
        if !p.hand.is_empty() || !p.face_up.is_empty() {
            return Err(RuleError::FaceDownNotAvailable);
        }
        let card = p
            .face_down
            .get_mut(slot)
            .ok_or(RuleError::InvalidSlot)?
            .take()
            .ok_or(RuleError::SlotAlreadyPlayed)?;
        self.opening_rank = None;

        if is_playable(card.rank, &self.pile) {
            self.pile.push(card);
            events.push(Event::Played { seat, cards: vec![card], from_face_down: true });
            self.finish_play(seat, card.rank, events);
        } else {
            let picked_up = self.pile.len() + 1;
            let p = &mut self.players[seat];
            p.hand.append(&mut self.pile);
            p.hand.push(card);
            sort_cards(&mut p.hand);
            events.push(Event::FaceDownFailed { seat, card, picked_up });
            self.active = self.next_seat(seat);
        }
        Ok(())
    }

    fn pick_up(&mut self, seat: Seat, face_up_ids: &[CardId], events: &mut Vec<Event>) -> Result<(), RuleError> {
        self.require_turn(seat)?;
        let has_playable = !self.playable_cards(seat).is_empty();
        let p = &self.players[seat];
        let mut taken = Vec::new();
        if !p.hand.is_empty() {
            if has_playable {
                return Err(RuleError::MustPlayIfPossible);
            }
            if !face_up_ids.is_empty() {
                return Err(RuleError::PickUpFaceUpNotAllowed);
            }
        } else if !p.face_up.is_empty() {
            if has_playable {
                return Err(RuleError::MustPlayIfPossible);
            }
            if face_up_ids.is_empty() {
                return Err(RuleError::PickUpNeedsFaceUp);
            }
            ensure_unique(face_up_ids)?;
            for id in face_up_ids {
                taken.push(*p.face_up.iter().find(|c| c.id == *id).ok_or(RuleError::CardNotYours)?);
            }
            if taken.iter().any(|c| c.rank != taken[0].rank) {
                return Err(RuleError::MixedRanks);
            }
        } else {
            return Err(RuleError::UseFaceDown);
        }

        let pile_count = self.pile.len();
        let p = &mut self.players[seat];
        p.face_up.retain(|c| !face_up_ids.contains(&c.id));
        p.hand.append(&mut self.pile);
        p.hand.extend(&taken);
        sort_cards(&mut p.hand);
        events.push(Event::PickedUp { seat, pile_count, face_up: taken });
        self.active = self.next_seat(seat);
        Ok(())
    }

    /// Post-play: blow-up check, draw back up to three, win check, next turn.
    fn finish_play(&mut self, seat: Seat, played_rank: Rank, events: &mut Vec<Event>) {
        let reason = if played_rank == Rank::Ten {
            Some(BlowUpReason::Ten)
        } else if top_four_match(&self.pile) {
            Some(BlowUpReason::FourOfAKind)
        } else {
            None
        };
        if let Some(reason) = reason {
            self.discard.append(&mut self.pile);
            events.push(Event::PileBlown { seat, reason });
        }

        let p = &mut self.players[seat];
        while p.hand.len() < HAND_TARGET {
            match self.deck.pop() {
                Some(card) => p.hand.push(card),
                None => break,
            }
        }
        sort_cards(&mut p.hand);

        if p.has_no_cards() {
            self.phase = Phase::Ended;
            self.winner = Some(seat);
            events.push(Event::Won { seat });
            return;
        }
        if reason.is_none() {
            self.active = self.next_seat(seat);
        }
    }
}

fn ensure_unique(ids: &[CardId]) -> Result<(), RuleError> {
    let set: HashSet<_> = ids.iter().collect();
    if set.len() != ids.len() { Err(RuleError::DuplicateCard) } else { Ok(()) }
}
