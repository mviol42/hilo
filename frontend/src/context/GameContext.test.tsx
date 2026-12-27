import { describe, expect, it } from 'vitest'
import { gameReducer, initialGameState } from './GameContext'
import type { GameContextState } from './GameContext'
import type { LastAction, PlayerView } from '@/types'
import { card, view } from '@/tests/fakeSocket'

function apply(state: GameContextState, v: PlayerView, me = 'me') {
  return gameReducer(state, { type: 'SET_GAME_STATE', payload: v, me })
}

function action(seq: number, overrides: Partial<LastAction> = {}): LastAction {
  return {
    seq,
    type: 'play_cards',
    playerId: 'bob',
    playerName: 'Bob',
    cards: [card(20, '9')],
    fromFaceDown: false,
    ...overrides,
  }
}

describe('gameReducer', () => {
  it('does not replay the last action on first load', () => {
    const s = apply(initialGameState, view({ lastAction: action(5) }))
    expect(s.gameState?.id).toBe('game-1')
    expect(s.lastPlayedCards).toBeNull()
  })

  it('animates each new action exactly once', () => {
    let s = apply(initialGameState, view({ stateVersion: 1 }))
    s = apply(s, view({ stateVersion: 2, lastAction: action(1) }))
    expect(s.lastPlayedCards).toEqual({ cards: [card(20, '9')], playerName: 'Bob' })

    s = gameReducer(s, { type: 'CLEAR_LAST_PLAYED' })
    // A later snapshot (e.g. someone reconnected) with the same action: no replay.
    s = apply(s, view({ stateVersion: 3, lastAction: action(1) }))
    expect(s.lastPlayedCards).toBeNull()
  })

  it('records blow-ups and pickups', () => {
    let s = apply(initialGameState, view({ stateVersion: 1 }))
    s = apply(s, view({ stateVersion: 2, lastAction: action(1, { type: 'blow_up', blowUpReason: 'ten', cards: [card(21, '10')] }) }))
    expect(s.pileBlownInfo).toEqual({ playerId: 'bob', reason: 'ten' })
    s = apply(s, view({ stateVersion: 3, lastAction: action(2, { type: 'pickup_pile', pickedUpCount: 6, cards: [] }) }))
    expect(s.pilePickupInfo).toEqual({ playerId: 'bob', playerName: 'Bob', cardCount: 6, cards: [] })
    expect(s.lastPlayedCards).toBeNull()
    expect(s.pileBlownInfo).toBeNull()
  })

  it('shows the reveal for my own face-down flip', () => {
    let s = apply(initialGameState, view({ stateVersion: 1 }))
    const flip = action(1, { playerId: 'me', type: 'pickup_pile', fromFaceDown: true, cards: [card(30, '4')], pickedUpCount: 4 })
    s = apply(s, view({ stateVersion: 2, lastAction: flip }))
    expect(s.faceDownReveal).toEqual({ card: card(30, '4'), outcome: 'pickup' })
    expect(s.pilePickupInfo).toBeNull()

    // Somebody else's flip is a normal animation.
    s = apply(s, view({ stateVersion: 3, lastAction: { ...flip, seq: 2, playerId: 'bob' } }))
    expect(s.pilePickupInfo?.cardCount).toBe(4)
  })

  it('ignores stale versions of the same game', () => {
    let s = apply(initialGameState, view({ stateVersion: 5, deckCount: 10 }))
    s = apply(s, view({ stateVersion: 4, deckCount: 99 }))
    expect(s.gameState?.deckCount).toBe(10)
  })

  it('resets for a different game even with a lower version', () => {
    let s = apply(initialGameState, view({ stateVersion: 50 }))
    s = gameReducer(s, { type: 'TOGGLE_CARD_SELECTION', payload: card(1, '5') })
    s = apply(s, view({ id: 'game-2', stateVersion: 2, phase: 'setup' }))
    expect(s.gameState?.id).toBe('game-2')
    expect(s.selectedCards).toEqual([])
  })

  it('selects by card id, so identical cards from two decks are distinct', () => {
    const a = card(1, '5', 'clubs')
    const b = card(2, '5', 'clubs')
    let s = apply(initialGameState, view({ myHand: [a, b] }))
    s = gameReducer(s, { type: 'TOGGLE_CARD_SELECTION', payload: a })
    s = gameReducer(s, { type: 'TOGGLE_CARD_SELECTION', payload: b })
    expect(s.selectedCards.map((c) => c.id)).toEqual([1, 2])
    s = gameReducer(s, { type: 'TOGGLE_CARD_SELECTION', payload: a })
    expect(s.selectedCards.map((c) => c.id)).toEqual([2])
  })

  it('switching rank starts a new selection', () => {
    let s = apply(initialGameState, view())
    s = gameReducer(s, { type: 'TOGGLE_CARD_SELECTION', payload: card(1, '5') })
    s = gameReducer(s, { type: 'TOGGLE_CARD_SELECTION', payload: card(2, '9') })
    expect(s.selectedCards.map((c) => c.id)).toEqual([2])
  })

  it('drops selected cards that are no longer ours', () => {
    let s = apply(initialGameState, view({ stateVersion: 1 }))
    s = gameReducer(s, { type: 'TOGGLE_CARD_SELECTION', payload: card(1, '5') })
    s = apply(s, view({ stateVersion: 2, myHand: [card(2, '9'), card(3, 'K')] }))
    expect(s.selectedCards).toEqual([])
  })

  it('clears everything', () => {
    const s = apply(initialGameState, view())
    expect(gameReducer(s, { type: 'CLEAR_GAME_STATE' })).toEqual(initialGameState)
  })
})
