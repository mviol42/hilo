//! Cards, ranks, suits and deck construction.

use rand::Rng;
use rand::seq::SliceRandom;
use serde::{Deserialize, Serialize};

/// Unique id of one physical card in a game. Multi-deck games contain several
/// cards with the same rank and suit, so cards are always addressed by id.
pub type CardId = u16;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
#[cfg_attr(feature = "ts", derive(ts_rs::TS), ts(export))]
pub enum Suit {
    Clubs,
    Diamonds,
    Hearts,
    Spades,
}

impl Suit {
    pub const ALL: [Suit; 4] = [Suit::Hearts, Suit::Diamonds, Suit::Clubs, Suit::Spades];
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS), ts(export))]
pub enum Rank {
    #[serde(rename = "2")]
    Two,
    #[serde(rename = "3")]
    Three,
    #[serde(rename = "4")]
    Four,
    #[serde(rename = "5")]
    Five,
    #[serde(rename = "6")]
    Six,
    #[serde(rename = "7")]
    Seven,
    #[serde(rename = "8")]
    Eight,
    #[serde(rename = "9")]
    Nine,
    #[serde(rename = "10")]
    Ten,
    #[serde(rename = "J")]
    Jack,
    #[serde(rename = "Q")]
    Queen,
    #[serde(rename = "K")]
    King,
    #[serde(rename = "A")]
    Ace,
}

impl Rank {
    pub const ALL: [Rank; 13] = [
        Rank::Two,
        Rank::Three,
        Rank::Four,
        Rank::Five,
        Rank::Six,
        Rank::Seven,
        Rank::Eight,
        Rank::Nine,
        Rank::Ten,
        Rank::Jack,
        Rank::Queen,
        Rank::King,
        Rank::Ace,
    ];

    /// Comparison value, ace high (2..=14).
    pub fn value(self) -> u8 {
        self as u8 + 2
    }

    /// 2 (reset), 8 (invisible) and 10 (blow up) can always be played.
    pub fn is_special(self) -> bool {
        matches!(self, Rank::Two | Rank::Eight | Rank::Ten)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS), ts(export))]
pub struct Card {
    pub id: CardId,
    pub rank: Rank,
    pub suit: Suit,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
#[cfg_attr(feature = "ts", derive(ts_rs::TS), ts(export))]
pub enum DeckStrategy {
    #[default]
    Standard,
    /// Every other card of each deck, for shorter games.
    Quick,
    /// A standard deck plus one extra 10 of each suit.
    MegaExplosion,
}

impl DeckStrategy {
    fn cards_per_deck(self) -> usize {
        match self {
            DeckStrategy::Standard => 52,
            DeckStrategy::Quick => 26,
            DeckStrategy::MegaExplosion => 56,
        }
    }
}

pub const CARDS_DEALT_PER_PLAYER: usize = 9;

/// Number of decks for a game: one per four players, and always enough to deal
/// every player nine cards (the quick strategy needs more decks for that).
pub fn decks_needed(players: usize, strategy: DeckStrategy) -> usize {
    let by_players = players.div_ceil(4);
    let by_cards = (players * CARDS_DEALT_PER_PLAYER).div_ceil(strategy.cards_per_deck());
    by_players.max(by_cards).max(1)
}

/// Build an unshuffled deck. Card ids are 0..n in build order.
pub fn build_deck(players: usize, strategy: DeckStrategy) -> Vec<Card> {
    let mut ranks_suits = Vec::new();
    for _ in 0..decks_needed(players, strategy) {
        let mut one = Vec::with_capacity(56);
        for suit in Suit::ALL {
            for rank in Rank::ALL {
                one.push((rank, suit));
            }
        }
        match strategy {
            DeckStrategy::Standard => {}
            DeckStrategy::Quick => {
                one = one.into_iter().step_by(2).collect();
            }
            DeckStrategy::MegaExplosion => {
                for suit in Suit::ALL {
                    one.push((Rank::Ten, suit));
                }
            }
        }
        ranks_suits.extend(one);
    }
    ranks_suits
        .into_iter()
        .enumerate()
        .map(|(i, (rank, suit))| Card { id: i as CardId, rank, suit })
        .collect()
}

pub fn shuffled_deck<R: Rng + ?Sized>(players: usize, strategy: DeckStrategy, rng: &mut R) -> Vec<Card> {
    let mut deck = build_deck(players, strategy);
    deck.shuffle(rng);
    deck
}

/// Sort by rank, then suit, then id (stable display order).
pub fn sort_cards(cards: &mut [Card]) {
    cards.sort_by_key(|c| (c.rank, c.suit, c.id));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn standard_deck_sizes() {
        assert_eq!(build_deck(2, DeckStrategy::Standard).len(), 52);
        assert_eq!(build_deck(4, DeckStrategy::Standard).len(), 52);
        assert_eq!(build_deck(5, DeckStrategy::Standard).len(), 104);
        assert_eq!(build_deck(9, DeckStrategy::Standard).len(), 156);
    }

    #[test]
    fn quick_deck_always_has_enough_cards_to_deal() {
        for players in 2..=12 {
            let deck = build_deck(players, DeckStrategy::Quick);
            assert!(deck.len() >= players * CARDS_DEALT_PER_PLAYER, "{players} players");
        }
        assert_eq!(build_deck(2, DeckStrategy::Quick).len(), 26);
    }

    #[test]
    fn mega_explosion_adds_four_tens_per_deck() {
        let deck = build_deck(4, DeckStrategy::MegaExplosion);
        assert_eq!(deck.len(), 56);
        assert_eq!(deck.iter().filter(|c| c.rank == Rank::Ten).count(), 8);
    }

    #[test]
    fn ids_are_unique() {
        let deck = build_deck(12, DeckStrategy::MegaExplosion);
        let mut ids: Vec<_> = deck.iter().map(|c| c.id).collect();
        ids.sort();
        ids.dedup();
        assert_eq!(ids.len(), deck.len());
    }

    #[test]
    fn rank_values() {
        assert_eq!(Rank::Two.value(), 2);
        assert_eq!(Rank::Ten.value(), 10);
        assert_eq!(Rank::Ace.value(), 14);
        assert!(Rank::Two.is_special() && Rank::Eight.is_special() && Rank::Ten.is_special());
        assert!(!Rank::Seven.is_special());
    }
}
