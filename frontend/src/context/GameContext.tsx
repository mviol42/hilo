import { createContext, useContext, useEffect, useReducer } from 'react'
import type { ReactNode, Dispatch } from 'react'
import type { BlowUpReason, Card, PlayerId, PlayerView } from '@/types'
import { useRoom } from './RoomContext'

/**
 * UI state for the game screen: the current view (fed from the room
 * connection), card selection, and one-shot animations derived from each new
 * `lastAction`.
 */
export interface GameContextState {
  gameState: PlayerView | null
  selectedCards: Card[]
  showFaceUp: boolean
  lastPlayedCards: { cards: Card[]; playerName: string } | null
  pileBlownInfo: { playerId: PlayerId; reason: BlowUpReason } | null
  pilePickupInfo: { playerId: PlayerId; playerName: string; cardCount: number; cards: Card[] } | null
  /** The viewing player just flipped a face-down card. */
  faceDownReveal: { card: Card; outcome: 'pile' | 'pickup' } | null
  lastStateVersion: number
}

export type GameAction =
  | { type: 'SET_GAME_STATE'; payload: PlayerView; me?: PlayerId | null }
  | { type: 'CLEAR_GAME_STATE' }
  | { type: 'TOGGLE_CARD_SELECTION'; payload: Card }
  | { type: 'CLEAR_SELECTION' }
  | { type: 'TOGGLE_FACE_UP' }
  | { type: 'SET_SHOW_FACE_UP'; payload: boolean }
  | { type: 'CLEAR_LAST_PLAYED' }
  | { type: 'CLEAR_PILE_BLOWN' }
  | { type: 'CLEAR_PILE_PICKUP' }
  | { type: 'CLEAR_FACE_DOWN_REVEAL' }

export const initialGameState: GameContextState = {
  gameState: null,
  selectedCards: [],
  showFaceUp: false,
  lastPlayedCards: null,
  pileBlownInfo: null,
  pilePickupInfo: null,
  faceDownReveal: null,
  lastStateVersion: -1,
}

const noAnimations = {
  lastPlayedCards: null,
  pileBlownInfo: null,
  pilePickupInfo: null,
  faceDownReveal: null,
}

export function gameReducer(state: GameContextState, action: GameAction): GameContextState {
  switch (action.type) {
    case 'SET_GAME_STATE': {
      const next = action.payload
      const prev = state.gameState
      const sameGame = prev !== null && prev.id === next.id
      if (sameGame && next.stateVersion <= state.lastStateVersion) {
        return state
      }

      // Keep only selected cards that are still ours.
      const owned = new Set([...next.myHand, ...next.myFaceUp].map((c) => c.id))
      const selectedCards = sameGame ? state.selectedCards.filter((c) => owned.has(c.id)) : []

      const base: GameContextState = {
        ...state,
        ...(sameGame ? {} : noAnimations),
        gameState: next,
        selectedCards,
        lastStateVersion: next.stateVersion,
      }

      // Animate a new action only once, and never on first load.
      const action_ = next.lastAction
      if (!sameGame || !action_ || action_.seq === prev.lastAction?.seq) {
        return base
      }
      const { type, playerId, playerName, cards, blowUpReason, pickedUpCount, fromFaceDown } = action_

      if (fromFaceDown && playerId === action.me && cards.length > 0) {
        return {
          ...base,
          ...noAnimations,
          faceDownReveal: { card: cards[0], outcome: type === 'pickup_pile' ? 'pickup' : 'pile' },
        }
      }
      if (type === 'play_cards' || type === 'blow_up') {
        return {
          ...base,
          lastPlayedCards: cards.length > 0 ? { cards, playerName } : null,
          pileBlownInfo: type === 'blow_up' && blowUpReason ? { playerId, reason: blowUpReason } : null,
          pilePickupInfo: null,
        }
      }
      if (type === 'pickup_pile') {
        return {
          ...base,
          lastPlayedCards: null,
          pileBlownInfo: null,
          pilePickupInfo: { playerId, playerName, cardCount: pickedUpCount ?? 0, cards },
        }
      }
      return base
    }
    case 'CLEAR_GAME_STATE':
      return initialGameState
    case 'TOGGLE_CARD_SELECTION': {
      const card = action.payload
      if (state.selectedCards.some((c) => c.id === card.id)) {
        return { ...state, selectedCards: state.selectedCards.filter((c) => c.id !== card.id) }
      }
      // Selecting a different rank starts a new selection.
      if (state.selectedCards.length > 0 && state.selectedCards[0].rank !== card.rank) {
        return { ...state, selectedCards: [card] }
      }
      return { ...state, selectedCards: [...state.selectedCards, card] }
    }
    case 'CLEAR_SELECTION':
      return { ...state, selectedCards: [] }
    case 'TOGGLE_FACE_UP':
      return { ...state, showFaceUp: !state.showFaceUp }
    case 'SET_SHOW_FACE_UP':
      return { ...state, showFaceUp: action.payload }
    case 'CLEAR_LAST_PLAYED':
      return { ...state, lastPlayedCards: null }
    case 'CLEAR_PILE_BLOWN':
      return { ...state, pileBlownInfo: null }
    case 'CLEAR_PILE_PICKUP':
      return { ...state, pilePickupInfo: null }
    case 'CLEAR_FACE_DOWN_REVEAL':
      return { ...state, faceDownReveal: null }
    default:
      return state
  }
}

interface GameContextValue extends GameContextState {
  dispatch: Dispatch<GameAction>
}

const GameContext = createContext<GameContextValue | undefined>(undefined)

export function GameProvider({ children }: { children: ReactNode }) {
  const [state, dispatch] = useReducer(gameReducer, initialGameState)
  const { state: room } = useRoom()
  const game = room?.snapshot?.game ?? null
  const me = room?.playerId ?? null
  const hasSnapshot = !!room?.snapshot

  useEffect(() => {
    if (game) {
      dispatch({ type: 'SET_GAME_STATE', payload: game, me })
    } else if (hasSnapshot) {
      dispatch({ type: 'CLEAR_GAME_STATE' })
    }
  }, [game, me, hasSnapshot])

  return <GameContext.Provider value={{ ...state, dispatch }}>{children}</GameContext.Provider>
}

export function useGame() {
  const context = useContext(GameContext)
  if (!context) {
    throw new Error('useGame must be used within GameProvider')
  }
  return context
}
