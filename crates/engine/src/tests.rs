use rand::SeedableRng;
use rand::rngs::StdRng;

use crate::cards::Suit;
use crate::*;

fn rng() -> StdRng {
    StdRng::seed_from_u64(7)
}

/// Test cards get ids >= 1000 so they never collide with dealt cards.
fn c(id: u16, rank: Rank) -> Card {
    Card { id: 1000 + id, rank, suit: Suit::Hearts }
}

fn seat(hand: Vec<Card>, face_up: Vec<Card>, face_down: Vec<Card>) -> PlayerCards {
    PlayerCards { hand, face_up, face_down: face_down.into_iter().map(Some).collect(), face_up_chosen: true }
}

/// A two-player game in the playing phase with seat 0 to act.
fn playing(p0: PlayerCards, p1: PlayerCards, pile: Vec<Card>, deck: Vec<Card>) -> Game {
    Game {
        players: vec![p0, p1],
        deck,
        pile,
        discard: vec![],
        phase: Phase::Playing,
        active: 0,
        opening_rank: None,
        winner: None,
    }
}

fn filler() -> PlayerCards {
    seat(vec![c(900, Rank::King)], vec![c(901, Rank::King)], vec![c(902, Rank::King)])
}

fn ids(cards: &[Card]) -> Vec<CardId> {
    cards.iter().map(|c| c.id).collect()
}

// ---------------------------------------------------------------- playability

#[test]
fn everything_is_playable_on_an_empty_pile() {
    for rank in Rank::ALL {
        assert!(is_playable(rank, &[]));
    }
}

#[test]
fn higher_or_equal_rank_is_playable() {
    let pile = [c(1, Rank::Nine)];
    assert!(is_playable(Rank::Nine, &pile));
    assert!(is_playable(Rank::Ace, &pile));
    assert!(!is_playable(Rank::Six, &pile));
}

#[test]
fn seven_requires_lower_or_equal() {
    let pile = [c(1, Rank::Seven)];
    assert!(is_playable(Rank::Three, &pile));
    assert!(is_playable(Rank::Seven, &pile));
    assert!(!is_playable(Rank::Nine, &pile));
    assert!(!is_playable(Rank::Ace, &pile));
}

#[test]
fn specials_are_always_playable() {
    let pile = [c(1, Rank::Ace)];
    for rank in [Rank::Two, Rank::Eight, Rank::Ten] {
        assert!(is_playable(rank, &pile));
    }
}

#[test]
fn eights_are_invisible() {
    assert!(!is_playable(Rank::Five, &[c(1, Rank::Jack), c(2, Rank::Eight)]));
    assert!(is_playable(Rank::Queen, &[c(1, Rank::Jack), c(2, Rank::Eight), c(3, Rank::Eight)]));
    assert!(is_playable(Rank::Three, &[c(1, Rank::Eight)]));
    // 7 under an 8 still applies the "lower or equal" rule.
    assert!(!is_playable(Rank::King, &[c(1, Rank::Seven), c(2, Rank::Eight)]));
}

#[test]
fn two_resets_the_pile() {
    assert!(is_playable(Rank::Three, &[c(1, Rank::King), c(2, Rank::Two)]));
}

// ---------------------------------------------------------------- setup

#[test]
fn deal_gives_nine_cards_each() {
    let g = Game::new(3, DeckStrategy::Standard, &mut rng());
    for p in &g.players {
        assert_eq!(p.hand.len(), 6);
        assert_eq!(p.face_down_remaining(), 3);
        assert!(p.face_up.is_empty());
    }
    assert_eq!(g.deck.len(), 52 - 27);
    assert_eq!(g.phase, Phase::Setup);
}

#[test]
fn face_up_selection_validates_input() {
    let mut g = Game::new(2, DeckStrategy::Standard, &mut rng());
    let hand = ids(&g.players[0].hand);
    let before = g.clone();
    assert_eq!(g.apply(0, Action::SelectFaceUp { cards: hand[..2].to_vec() }, &mut rng()), Err(RuleError::MustChooseThree));
    assert_eq!(
        g.apply(0, Action::SelectFaceUp { cards: vec![hand[0], hand[0], hand[1]] }, &mut rng()),
        Err(RuleError::DuplicateCard)
    );
    let other = g.players[1].hand[0].id;
    assert_eq!(
        g.apply(0, Action::SelectFaceUp { cards: vec![hand[0], hand[1], other] }, &mut rng()),
        Err(RuleError::CardNotYours)
    );
    assert_eq!(g, before, "failed actions must not change the game");
}

#[test]
fn players_choose_face_up_cards_in_any_order_then_game_starts() {
    let mut g = Game::new(3, DeckStrategy::Standard, &mut rng());
    for s in [2, 0] {
        let hand = ids(&g.players[s].hand);
        let ev = g.apply(s, Action::SelectFaceUp { cards: hand[..3].to_vec() }, &mut rng()).unwrap();
        assert_eq!(ev, vec![Event::FaceUpChosen { seat: s }]);
        assert_eq!(g.phase, Phase::Setup);
    }
    let again = ids(&g.players[0].hand);
    assert_eq!(
        g.apply(0, Action::SelectFaceUp { cards: again }, &mut rng()),
        Err(RuleError::AlreadyChoseFaceUp)
    );
    let hand = ids(&g.players[1].hand);
    let ev = g.apply(1, Action::SelectFaceUp { cards: hand[3..].to_vec() }, &mut rng()).unwrap();
    assert!(matches!(ev.last(), Some(Event::Started { .. })));
    assert_eq!(g.phase, Phase::Playing);
    for p in &g.players {
        assert_eq!(p.face_up.len(), 3);
        assert_eq!(p.hand.len(), 3);
    }
}

#[test]
fn cannot_play_during_setup() {
    let mut g = Game::new(2, DeckStrategy::Standard, &mut rng());
    let card = g.players[0].hand[0].id;
    assert_eq!(g.apply(0, Action::Play { cards: vec![card] }, &mut rng()), Err(RuleError::WrongPhase));
    assert_eq!(g.apply(0, Action::PickUp { face_up: vec![] }, &mut rng()), Err(RuleError::WrongPhase));
}

#[test]
fn lowest_non_special_card_in_hand_goes_first_and_must_open() {
    let mut g = Game::new(2, DeckStrategy::Standard, &mut rng());
    g.players[0].hand = vec![c(1, Rank::Two), c(2, Rank::Five), c(3, Rank::Five), c(4, Rank::King), c(5, Rank::King), c(6, Rank::King)];
    g.players[1].hand = vec![c(11, Rank::Four), c(12, Rank::Nine), c(13, Rank::Jack), c(14, Rank::Ace), c(15, Rank::Ace), c(16, Rank::Ace)];
    // Seat 1 keeps the 4 in hand; seat 0 keeps 2, 5, 5.
    g.apply(0, Action::SelectFaceUp { cards: vec![1004, 1005, 1006] }, &mut rng()).unwrap();
    let ev = g.apply(1, Action::SelectFaceUp { cards: vec![1014, 1015, 1016] }, &mut rng()).unwrap();
    assert_eq!(ev.last(), Some(&Event::Started { first: 1, opening_rank: Some(Rank::Four) }));
    assert_eq!(g.active, 1);
    assert_eq!(ids(&g.playable_cards(1)), vec![1011]);
    assert_eq!(
        g.apply(1, Action::Play { cards: vec![1012] }, &mut rng()),
        Err(RuleError::OpeningRankRequired(Rank::Four))
    );
    g.apply(1, Action::Play { cards: vec![1011] }, &mut rng()).unwrap();
    assert_eq!(g.opening_rank, None);
}

#[test]
fn multi_deck_duplicates_can_be_selected() {
    // Five players use two decks, so identical rank+suit cards exist.
    let mut g = Game::new(5, DeckStrategy::Standard, &mut rng());
    g.players[0].hand = vec![
        Card { id: 2000, rank: Rank::Five, suit: Suit::Clubs },
        Card { id: 2001, rank: Rank::Five, suit: Suit::Clubs },
        Card { id: 2002, rank: Rank::Six, suit: Suit::Clubs },
        Card { id: 2003, rank: Rank::Seven, suit: Suit::Clubs },
        Card { id: 2004, rank: Rank::Nine, suit: Suit::Clubs },
        Card { id: 2005, rank: Rank::Jack, suit: Suit::Clubs },
    ];
    g.apply(0, Action::SelectFaceUp { cards: vec![2000, 2001, 2002] }, &mut rng()).unwrap();
    assert_eq!(ids(&g.players[0].face_up), vec![2000, 2001, 2002]);
}

// ---------------------------------------------------------------- playing

#[test]
fn turn_order_and_basic_play() {
    let mut g = playing(
        seat(vec![c(1, Rank::Five), c(2, Rank::Nine), c(3, Rank::King)], vec![c(4, Rank::Ace)], vec![c(5, Rank::Ace)]),
        filler(),
        vec![],
        vec![c(20, Rank::Three)],
    );
    assert_eq!(g.apply(1, Action::Play { cards: vec![900] }, &mut rng()), Err(RuleError::NotYourTurn));
    let ev = g.apply(0, Action::Play { cards: vec![1001] }, &mut rng()).unwrap();
    assert_eq!(ev, vec![Event::Played { seat: 0, cards: vec![c(1, Rank::Five)], from_face_down: false }]);
    assert_eq!(g.active, 1);
    // Drew back up to three from the deck.
    assert_eq!(ids(&g.players[0].hand), vec![1020, 1002, 1003]);
}

#[test]
fn rejects_unplayable_and_mixed_ranks() {
    let mut g = playing(
        seat(vec![c(1, Rank::Five), c(2, Rank::Nine), c(3, Rank::Nine)], vec![], vec![c(5, Rank::Ace)]),
        filler(),
        vec![c(10, Rank::Six)],
        vec![],
    );
    assert_eq!(g.apply(0, Action::Play { cards: vec![1001] }, &mut rng()), Err(RuleError::NotPlayable));
    assert_eq!(g.apply(0, Action::Play { cards: vec![1001, 1002] }, &mut rng()), Err(RuleError::MixedRanks));
    assert_eq!(g.apply(0, Action::Play { cards: vec![] }, &mut rng()), Err(RuleError::NoCardsSelected));
    assert_eq!(g.apply(0, Action::Play { cards: vec![1002, 1002] }, &mut rng()), Err(RuleError::DuplicateCard));
    assert_eq!(g.apply(0, Action::Play { cards: vec![900] }, &mut rng()), Err(RuleError::CardNotYours));
    g.apply(0, Action::Play { cards: vec![1002, 1003] }, &mut rng()).unwrap();
    assert_eq!(g.pile.len(), 3);
}

#[test]
fn must_play_hand_before_face_up() {
    let mut g = playing(
        seat(vec![c(1, Rank::Five), c(2, Rank::Six)], vec![c(3, Rank::Nine)], vec![c(5, Rank::Ace)]),
        filler(),
        vec![],
        vec![],
    );
    assert_eq!(g.apply(0, Action::Play { cards: vec![1003] }, &mut rng()), Err(RuleError::MustPlayHandFirst));
}

#[test]
fn bonus_play_adds_face_up_cards_when_hand_empties() {
    let mut g = playing(
        seat(vec![c(1, Rank::Nine), c(2, Rank::Nine)], vec![c(3, Rank::Nine), c(4, Rank::King)], vec![c(5, Rank::Ace)]),
        filler(),
        vec![],
        vec![],
    );
    // Not the whole hand: no bonus allowed.
    assert_eq!(
        g.apply(0, Action::Play { cards: vec![1001, 1003] }, &mut rng()),
        Err(RuleError::BonusRequiresWholeHand)
    );
    g.apply(0, Action::Play { cards: vec![1001, 1002, 1003] }, &mut rng()).unwrap();
    assert!(g.players[0].hand.is_empty());
    assert_eq!(ids(&g.players[0].face_up), vec![1004]);
    assert_eq!(g.pile.len(), 3);
}

#[test]
fn ten_blows_up_even_an_empty_pile_and_player_goes_again() {
    let mut g = playing(
        seat(vec![c(1, Rank::Ten), c(2, Rank::Five)], vec![c(3, Rank::Nine)], vec![c(5, Rank::Ace)]),
        filler(),
        vec![],
        vec![],
    );
    let ev = g.apply(0, Action::Play { cards: vec![1001] }, &mut rng()).unwrap();
    assert!(ev.contains(&Event::PileBlown { seat: 0, reason: BlowUpReason::Ten }));
    assert_eq!(g.active, 0);
    assert_eq!(g.discard.len(), 1);
}

#[test]
fn four_of_a_kind_blows_up_but_eights_are_not_invisible_for_it() {
    let pile = vec![c(10, Rank::Five), c(11, Rank::Five), c(12, Rank::Five)];
    let mut g = playing(
        seat(vec![c(1, Rank::Five), c(2, Rank::King)], vec![], vec![c(5, Rank::Ace)]),
        filler(),
        pile.clone(),
        vec![],
    );
    let ev = g.apply(0, Action::Play { cards: vec![1001] }, &mut rng()).unwrap();
    assert!(ev.contains(&Event::PileBlown { seat: 0, reason: BlowUpReason::FourOfAKind }));
    assert!(g.pile.is_empty());

    let mut g = playing(
        seat(vec![c(1, Rank::Five), c(2, Rank::King)], vec![], vec![c(5, Rank::Ace)]),
        filler(),
        vec![c(10, Rank::Five), c(11, Rank::Five), c(13, Rank::Eight), c(12, Rank::Five)],
        vec![],
    );
    let ev = g.apply(0, Action::Play { cards: vec![1001] }, &mut rng()).unwrap();
    assert!(!ev.iter().any(|e| matches!(e, Event::PileBlown { .. })));
    assert_eq!(g.active, 1);
}

#[test]
fn playing_last_card_wins() {
    let mut g = playing(seat(vec![], vec![], vec![c(5, Rank::Ace)]), filler(), vec![], vec![]);
    g.players[0].face_down = vec![None, Some(c(5, Rank::Ace)), None];
    let ev = g.apply(0, Action::PlayFaceDown { slot: 1 }, &mut rng()).unwrap();
    assert_eq!(ev.last(), Some(&Event::Won { seat: 0 }));
    assert_eq!(g.phase, Phase::Ended);
    assert_eq!(g.winner, Some(0));
    assert_eq!(g.apply(1, Action::Play { cards: vec![900] }, &mut rng()), Err(RuleError::WrongPhase));
}

#[test]
fn winning_with_a_ten_wins_rather_than_going_again() {
    let mut g = playing(seat(vec![c(1, Rank::Ten)], vec![], vec![]), filler(), vec![c(9, Rank::King)], vec![]);
    let ev = g.apply(0, Action::Play { cards: vec![1001] }, &mut rng()).unwrap();
    assert_eq!(ev.last(), Some(&Event::Won { seat: 0 }));
}

// ---------------------------------------------------------------- face down

#[test]
fn face_down_only_after_hand_and_face_up() {
    let mut g = playing(seat(vec![c(1, Rank::Five)], vec![], vec![c(5, Rank::Ace)]), filler(), vec![], vec![]);
    assert_eq!(g.apply(0, Action::PlayFaceDown { slot: 0 }, &mut rng()), Err(RuleError::FaceDownNotAvailable));
}

#[test]
fn face_down_playable_goes_on_pile() {
    let mut g = playing(seat(vec![], vec![], vec![c(5, Rank::Ace), c(6, Rank::Four)]), filler(), vec![c(9, Rank::Six)], vec![]);
    assert_eq!(g.apply(0, Action::PlayFaceDown { slot: 7 }, &mut rng()), Err(RuleError::InvalidSlot));
    let ev = g.apply(0, Action::PlayFaceDown { slot: 0 }, &mut rng()).unwrap();
    assert_eq!(ev, vec![Event::Played { seat: 0, cards: vec![c(5, Rank::Ace)], from_face_down: true }]);
    assert_eq!(g.players[0].face_down, vec![None, Some(c(6, Rank::Four))]);
    g.active = 0;
    assert_eq!(g.apply(0, Action::PlayFaceDown { slot: 0 }, &mut rng()), Err(RuleError::SlotAlreadyPlayed));
}

#[test]
fn face_down_unplayable_picks_up_pile_and_card() {
    let mut g = playing(seat(vec![], vec![], vec![c(6, Rank::Four)]), filler(), vec![c(9, Rank::Six), c(8, Rank::Jack)], vec![]);
    let ev = g.apply(0, Action::PlayFaceDown { slot: 0 }, &mut rng()).unwrap();
    assert_eq!(ev, vec![Event::FaceDownFailed { seat: 0, card: c(6, Rank::Four), picked_up: 3 }]);
    assert_eq!(ids(&g.players[0].hand), vec![1006, 1009, 1008]);
    assert!(g.pile.is_empty());
    assert_eq!(g.active, 1);
    assert_eq!(g.phase, Phase::Playing);
}

// ---------------------------------------------------------------- pick up

#[test]
fn cannot_pick_up_when_a_play_exists() {
    let mut g = playing(seat(vec![c(1, Rank::King)], vec![], vec![]), filler(), vec![c(9, Rank::Six)], vec![]);
    assert_eq!(g.apply(0, Action::PickUp { face_up: vec![] }, &mut rng()), Err(RuleError::MustPlayIfPossible));
}

#[test]
fn pick_up_from_hand() {
    let mut g = playing(seat(vec![c(1, Rank::Four)], vec![c(2, Rank::Three)], vec![]), filler(), vec![c(9, Rank::Six)], vec![]);
    assert_eq!(
        g.apply(0, Action::PickUp { face_up: vec![1002] }, &mut rng()),
        Err(RuleError::PickUpFaceUpNotAllowed)
    );
    let ev = g.apply(0, Action::PickUp { face_up: vec![] }, &mut rng()).unwrap();
    assert_eq!(ev, vec![Event::PickedUp { seat: 0, pile_count: 1, face_up: vec![] }]);
    assert_eq!(ids(&g.players[0].hand), vec![1001, 1009]);
    assert_eq!(g.active, 1);
}

#[test]
fn pick_up_from_face_up_takes_the_chosen_rank() {
    let face_up = vec![c(1, Rank::Three), c(2, Rank::Four), c(3, Rank::Four)];
    let mut g = playing(seat(vec![], face_up, vec![c(5, Rank::Ace)]), filler(), vec![c(9, Rank::Jack)], vec![]);
    assert_eq!(g.apply(0, Action::PickUp { face_up: vec![] }, &mut rng()), Err(RuleError::PickUpNeedsFaceUp));
    assert_eq!(g.apply(0, Action::PickUp { face_up: vec![1001, 1002] }, &mut rng()), Err(RuleError::MixedRanks));
    // Not the first face-up card's rank: the player chooses.
    g.apply(0, Action::PickUp { face_up: vec![1002, 1003] }, &mut rng()).unwrap();
    assert_eq!(ids(&g.players[0].face_up), vec![1001]);
    assert_eq!(ids(&g.players[0].hand), vec![1002, 1003, 1009]);
}

#[test]
fn must_flip_face_down_instead_of_picking_up() {
    let mut g = playing(seat(vec![], vec![], vec![c(5, Rank::Three)]), filler(), vec![c(9, Rank::Jack)], vec![]);
    assert_eq!(g.apply(0, Action::PickUp { face_up: vec![] }, &mut rng()), Err(RuleError::UseFaceDown));
}

// ---------------------------------------------------------------- whole games

fn assert_invariants(g: &Game, total: usize) {
    let mut all: Vec<CardId> = g.all_cards().iter().map(|c| c.id).collect();
    assert_eq!(all.len(), total, "cards were created or destroyed");
    all.sort();
    all.dedup();
    assert_eq!(all.len(), total, "a card is in two places");
    if g.phase == Phase::Playing {
        assert!(g.active < g.players.len());
    }
}

/// Play a whole game with a seeded random policy. Returns true if it finished.
fn simulate(players: usize, strategy: DeckStrategy, seed: u64, max_steps: usize) -> bool {
    use rand::seq::IndexedRandom;
    let mut rng = StdRng::seed_from_u64(seed);
    let mut g = Game::new(players, strategy, &mut rng);
    let total = g.all_cards().len();
    for _ in 0..max_steps {
        assert_invariants(&g, total);
        if g.phase == Phase::Ended {
            assert!(g.players[g.winner.unwrap()].has_no_cards());
            return true;
        }
        let seat = if g.phase == Phase::Setup {
            (0..players).find(|s| !g.players[*s].face_up_chosen).unwrap()
        } else {
            g.active
        };
        let actions = g.legal_actions(seat);
        assert!(!actions.is_empty(), "no legal action for active seat");
        let action = actions.choose(&mut rng).unwrap().clone();
        g.apply(seat, action.clone(), &mut rng).unwrap_or_else(|e| panic!("legal action {action:?} rejected: {e}"));
        // Nobody else may act.
        if g.phase == Phase::Playing {
            for other in (0..players).filter(|s| *s != g.active) {
                assert!(g.legal_actions(other).is_empty());
            }
        }
    }
    false
}

#[test]
fn random_games_finish() {
    let mut finished = 0;
    for seed in 0..200 {
        let players = 2 + (seed as usize % 7);
        let strategy = [DeckStrategy::Standard, DeckStrategy::Quick, DeckStrategy::MegaExplosion][seed as usize % 3];
        if simulate(players, strategy, seed, 20_000) {
            finished += 1;
        }
    }
    assert!(finished >= 190, "only {finished}/200 random games finished");
}

proptest::proptest! {
    #![proptest_config(proptest::prelude::ProptestConfig::with_cases(64))]
    #[test]
    fn invariants_hold_for_random_games(seed in 0u64..u64::MAX, players in 2usize..=12, strategy in 0usize..3) {
        let strategy = [DeckStrategy::Standard, DeckStrategy::Quick, DeckStrategy::MegaExplosion][strategy];
        simulate(players, strategy, seed, 5_000);
    }
}
