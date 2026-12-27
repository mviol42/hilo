//! Pure Hi-Lo game rules: no I/O, no clocks; randomness is injected.

pub mod cards;
pub mod game;

pub use cards::{Card, CardId, DeckStrategy, Rank, Suit, build_deck, decks_needed, sort_cards};
pub use game::{Action, BlowUpReason, Event, Game, Phase, PlayerCards, RuleError, Seat, is_playable};

#[cfg(test)]
mod tests;
