import { useEffect, useState } from 'react'
import { useSearchParams, useNavigate } from 'react-router-dom'
import type { Card as CardType, Command } from '@/types'
import { CommandError } from '@/services/connection'
import { clearSession } from '@/services/sessions'
import { useGame, useUI } from '@/context'
import { useRoomSession } from '@/hooks'
import {
  Card,
  Hand,
  StackedCards,
  PlayAnimation,
  Button,
  TurnIndicator,
  RoomLoading,
  RoomUnavailable,
} from '@/components'

const WINNING_PHRASES = [
  'The final blow:',
  'The winning card:',
  'Victory was sealed by:',
  'The card that ended it all:',
  'The knockout punch:',
  'This card sealed the deal:',
  'The finishing move:',
  'The card that made history:',
  'The game-ender:',
  'The coup de grâce:',
  'This card clinched the win:',
  'The death blow:',
  'The card that brought the house down:',
  'The nail in the coffin:',
  'The winning strike:',
  'This card closed the show:',
]

export function GamePage() {
  const navigate = useNavigate()
  const [searchParams] = useSearchParams()
  const roomId = searchParams.get('id')

  const { status, error, playerId, lobby, game, send } = useRoomSession(roomId)
  const {
    gameState: contextGame,
    selectedCards,
    showFaceUp,
    lastPlayedCards,
    pileBlownInfo,
    pilePickupInfo,
    faceDownReveal,
    dispatch: gameDispatch,
  } = useGame()
  const { showToast, setIsLoading } = useUI()

  // Only trust the UI state if it belongs to this room's current game.
  const gameState = contextGame && game && contextGame.id === game.id ? contextGame : null

  const [setupSelectedCards, setSetupSelectedCards] = useState<CardType[]>([])
  const [slideAnimation, setSlideAnimation] = useState<'top' | 'bottom' | null>(null)
  const [expandedOpponents, setExpandedOpponents] = useState<Set<string>>(new Set())
  const [winningCardPhrase] = useState(() => WINNING_PHRASES[Math.floor(Math.random() * WINNING_PHRASES.length)])

  // Back to the lobby when the room is waiting and there is no finished game to show.
  useEffect(() => {
    if (roomId && lobby?.status === 'waiting' && (!game || game.phase !== 'ended')) {
      navigate(`/lobby?id=${roomId}`, { replace: true })
    }
  }, [roomId, lobby?.status, game, navigate])

  // A new game in the same room starts with a clean setup selection.
  const gameId = gameState?.id
  useEffect(() => setSetupSelectedCards([]), [gameId])

  // Auto-dismiss animations that have no completion callback.
  useEffect(() => {
    if (pileBlownInfo && !lastPlayedCards) {
      const timer = setTimeout(() => gameDispatch({ type: 'CLEAR_PILE_BLOWN' }), 1000)
      return () => clearTimeout(timer)
    }
  }, [pileBlownInfo, lastPlayedCards, gameDispatch])

  useEffect(() => {
    if (faceDownReveal) {
      const timer = setTimeout(() => gameDispatch({ type: 'CLEAR_FACE_DOWN_REVEAL' }), 1200)
      return () => clearTimeout(timer)
    }
  }, [faceDownReveal, gameDispatch])

  const run = async (cmd: Command, failure: string): Promise<boolean> => {
    try {
      setIsLoading(true)
      await send(cmd)
      return true
    } catch (e) {
      showToast((e as CommandError).message || failure, 'error')
      return false
    } finally {
      setIsLoading(false)
    }
  }

  if (!roomId) {
    return null
  }
  if (status === 'rejected' || status === 'closed') {
    return <RoomUnavailable error={error} roomId={roomId} />
  }
  if (!gameState || !playerId) {
    return <RoomLoading message="Connecting to game..." dark />
  }

  const isMyTurn = gameState.activePlayerId === playerId
  const playableCards = isMyTurn ? gameState.playableCards || [] : []
  const isPlayingFaceDown = gameState.myHand.length === 0 && gameState.myFaceUp.length === 0
  const isPlayingFaceUp = gameState.myHand.length === 0 && gameState.myFaceUp.length > 0
  const mustPickUp = isMyTurn && gameState.phase === 'playing' && !isPlayingFaceDown && playableCards.length === 0
  const nameOf = (id: string) => gameState.playerNames[id] || 'Opponent'

  // ---------------------------------------------------------------- handlers

  const handleSetupCardClick = (card: CardType) => {
    if (setupSelectedCards.some((c) => c.id === card.id)) {
      setSetupSelectedCards((prev) => prev.filter((c) => c.id !== card.id))
    } else if (setupSelectedCards.length < 3) {
      setSetupSelectedCards((prev) => [...prev, card])
    }
  }

  const handleSetupConfirm = async () => {
    if (setupSelectedCards.length !== 3) return
    const ok = await run({ type: 'selectFaceUp', cardIds: setupSelectedCards.map((c) => c.id) }, 'Failed to select face-up cards')
    if (ok) {
      setSetupSelectedCards([])
      showToast('Face-up cards selected!', 'success')
    }
  }

  const handleCardClick = (card: CardType) => {
    gameDispatch({ type: 'TOGGLE_CARD_SELECTION', payload: card })
  }

  // Selected hand cards; face-up cards only count as a bonus when the whole hand is played.
  const handIds = new Set(gameState.myHand.map((c) => c.id))
  const selectedFromHand = selectedCards.filter((c) => handIds.has(c.id))
  const playsWholeHand = gameState.myHand.length > 0 && selectedFromHand.length === gameState.myHand.length
  const bonusCards =
    isMyTurn && playsWholeHand
      ? gameState.myFaceUp.filter((c) => c.rank === selectedFromHand[0].rank)
      : []
  const cardsToPlay = gameState.myHand.length > 0 && !playsWholeHand ? selectedFromHand : selectedCards

  const handleSubmitPlay = async () => {
    if (cardsToPlay.length === 0) return
    if (await run({ type: 'play', cardIds: cardsToPlay.map((c) => c.id) }, 'Failed to play cards')) {
      gameDispatch({ type: 'CLEAR_SELECTION' })
    }
  }

  const handlePickUpPile = async () => {
    const faceUpCardIds = isPlayingFaceUp ? selectedCards.map((c) => c.id) : []
    if (await run({ type: 'pickUp', faceUpCardIds }, 'Failed to pick up pile')) {
      gameDispatch({ type: 'CLEAR_SELECTION' })
    }
  }

  const handleFaceDownCardClick = (slot: number) => {
    run({ type: 'playFaceDown', slot }, 'Failed to play card')
  }

  const handleToggleFaceUp = () => {
    setSlideAnimation(showFaceUp ? 'bottom' : 'top')
    gameDispatch({ type: 'TOGGLE_FACE_UP' })
    setTimeout(() => setSlideAnimation(null), 400)
  }

  const toggleOpponentExpand = (opponentId: string) => {
    setExpandedOpponents((prev) => {
      const next = new Set(prev)
      if (next.has(opponentId)) next.delete(opponentId)
      else next.add(opponentId)
      return next
    })
  }

  const handlePlayAgain = async () => {
    if (await run({ type: 'playAgain' }, 'Failed to start a new game')) {
      navigate(`/lobby?id=${roomId}`)
    }
  }

  const handleBackToMenu = async () => {
    // Give up our seat (allowed once the game is over); the last one out
    // closes the room.
    await send({ type: 'leave' }).catch(() => {})
    clearSession(roomId)
    navigate('/')
  }

  // ---------------------------------------------------------------- game over

  if (gameState.phase === 'ended') {
    const winningCard = gameState.lastAction?.cards?.[0]
    return (
      <div className="min-h-screen bg-gradient-to-br from-gray-900 to-gray-800 text-white flex items-center justify-center">
        <div className="text-center">
          <h1 className="text-5xl font-bold mb-4">{gameState.winner === playerId ? '🎉 You Won!' : 'Game Over'}</h1>
          {gameState.winner && gameState.winner !== playerId && (
            <p className="text-2xl text-gray-300 mb-4">{gameState.winnerName || 'Another player'} won!</p>
          )}
          {winningCard && (
            <div className="my-8">
              <p className="text-gray-400 mb-4">{winningCardPhrase}</p>
              <div className="flex justify-center" style={{ perspective: '1000px' }}>
                <div className="animate-card-spin-slow" style={{ transformStyle: 'preserve-3d' }}>
                  <Card card={winningCard} size="large" />
                </div>
              </div>
            </div>
          )}
          <div className="flex flex-col gap-3">
            <Button onClick={handlePlayAgain} variant="success" size="large">
              Play Again
            </Button>
            <Button onClick={handleBackToMenu} variant="primary" size="large">
              Back to Menu
            </Button>
          </div>
        </div>
      </div>
    )
  }

  // ---------------------------------------------------------------- setup

  if (gameState.phase === 'setup') {
    if (gameState.myFaceUpChosen) {
      const waitingOn = gameState.otherPlayers.filter((p) => !p.faceUpChosen).map((p) => p.name)
      return (
        <div className="min-h-screen bg-gradient-to-br from-gray-900 to-gray-800 text-white flex items-center justify-center">
          <div className="text-center">
            <h1 className="text-3xl font-bold mb-4">Setup Phase</h1>
            <p className="text-gray-300">Waiting for other players to select their face-up cards...</p>
            {waitingOn.length > 0 && <p className="text-gray-400 mt-2 text-sm">Still choosing: {waitingOn.join(', ')}</p>}
          </div>
        </div>
      )
    }

    return (
      <div className="min-h-screen bg-gradient-to-br from-gray-900 to-gray-800 text-white p-4">
        <div className="max-w-6xl mx-auto">
          <div className="text-center mb-8">
            <h1 className="text-3xl font-bold mb-2">Setup Phase</h1>
            <p className="text-gray-300">Select 3 cards for your face-up pile</p>
          </div>

          <div className="flex justify-center gap-4 mb-8">
            {[0, 1, 2].map((index) => (
              <div
                key={index}
                className="w-24 h-32 border-2 border-dashed border-gray-500 rounded-lg flex items-center justify-center bg-gray-800/50"
              >
                {setupSelectedCards[index] ? (
                  <Card
                    card={setupSelectedCards[index]}
                    size="large"
                    selectable
                    onClick={() => handleSetupCardClick(setupSelectedCards[index])}
                  />
                ) : (
                  <span className="text-gray-500 text-4xl">?</span>
                )}
              </div>
            ))}
          </div>

          <div className="flex justify-center mb-8">
            <Button
              onClick={handleSetupConfirm}
              variant="primary"
              size="large"
              disabled={setupSelectedCards.length !== 3}
            >
              Confirm Selection
            </Button>
          </div>

          <Hand
            cards={gameState.myHand}
            selectedCards={setupSelectedCards}
            playableCards={gameState.myHand}
            onCardClick={handleSetupCardClick}
            title="Your Hand - Select any 3 cards"
            size="medium"
            className="bg-gray-800/50 rounded-lg p-4"
            allowMixedRanks={true}
          />
        </div>
      </div>
    )
  }

  // ---------------------------------------------------------------- playing

  const nextTurnMessage = isMyTurn ? 'Your turn!' : `${nameOf(gameState.activePlayerId)}'s turn`

  return (
    <div className="min-h-screen bg-gradient-to-br from-gray-900 to-gray-800 text-white p-4">
      {/* Our own face-down flip */}
      {faceDownReveal && (
        <div className="fixed inset-0 flex flex-col items-center justify-center pointer-events-none z-50 bg-black/50">
          <div className="flex flex-col items-center gap-4">
            <div className="text-2xl font-bold text-white mb-4">You played:</div>
            <div className="animate-card-reveal">
              <Card card={faceDownReveal.card} size="large" />
            </div>
            <div
              className={`text-xl font-semibold mt-4 ${
                faceDownReveal.outcome === 'pile' ? 'text-green-400' : 'text-orange-400'
              }`}
            >
              {faceDownReveal.outcome === 'pile' ? 'Added to pile!' : 'Pick up the pile!'}
            </div>
          </div>
        </div>
      )}

      {!faceDownReveal && pilePickupInfo && (
        <PlayAnimation
          key={`pickup-${gameState.lastAction?.seq}`}
          cards={pilePickupInfo.cards}
          playerName={pilePickupInfo.playerName}
          resultMessage={`${pilePickupInfo.playerId === playerId ? 'You' : pilePickupInfo.playerName} picked up ${pilePickupInfo.cardCount} cards`}
          resultType="info"
          nextTurnMessage={nextTurnMessage}
          isPickup={true}
          onComplete={() => gameDispatch({ type: 'CLEAR_PILE_PICKUP' })}
        />
      )}

      {!faceDownReveal && lastPlayedCards && lastPlayedCards.cards.length > 0 && (
        <PlayAnimation
          key={`play-${gameState.lastAction?.seq}`}
          cards={lastPlayedCards.cards}
          playerName={lastPlayedCards.playerName}
          resultMessage={pileBlownInfo ? (pileBlownInfo.playerId === playerId ? 'Go again!' : 'Pile blown up!') : undefined}
          resultType={pileBlownInfo ? 'success' : 'info'}
          nextTurnMessage={pileBlownInfo ? undefined : nextTurnMessage}
          isPickup={false}
          onComplete={() => {
            gameDispatch({ type: 'CLEAR_LAST_PLAYED' })
            if (pileBlownInfo) gameDispatch({ type: 'CLEAR_PILE_BLOWN' })
          }}
        />
      )}

      {!faceDownReveal && !lastPlayedCards && pileBlownInfo && (
        <div className="fixed inset-0 flex flex-col items-center justify-center pointer-events-none z-50 bg-black/50">
          <div className="text-4xl font-bold text-green-400 animate-card-reveal">
            {pileBlownInfo.playerId === playerId ? 'Go again!' : 'Pile blown up!'}
          </div>
        </div>
      )}

      <div className="max-w-6xl mx-auto space-y-4">
        <div className="text-center">
          <TurnIndicator
            activePlayerId={gameState.activePlayerId}
            turnOrder={gameState.turnOrder}
            playerNames={gameState.playerNames}
            currentPlayerId={playerId}
          />
          {isMyTurn && gameState.openingRank && (
            <p className="text-sm text-yellow-300 mt-1">
              Opening play: you must play your lowest card ({gameState.openingRank})
            </p>
          )}
        </div>

        {/* Pile */}
        <div className="bg-gray-800/50 rounded-lg p-4">
          <div className="flex justify-between items-center">
            <div>
              <p className="text-sm text-gray-400">Deck: {gameState.deckCount} cards</p>
              <p className="text-sm text-gray-400">Pile: {gameState.pile.length} cards</p>
            </div>
            <div className="flex gap-2">
              {gameState.pile.slice(-3).map((card) => (
                <Card key={card.id} card={card} size="small" />
              ))}
            </div>
          </div>
        </div>

        {/* Other players */}
        <div className="bg-gray-800/50 rounded-lg p-4">
          <h2 className="text-lg font-semibold mb-2">Other Players</h2>
          {gameState.otherPlayers.map((player) => (
            <div key={player.id} className="mb-3">
              <div
                className="flex justify-between items-center cursor-pointer hover:bg-gray-700/50 rounded p-2 -mx-2"
                onClick={() => toggleOpponentExpand(player.id)}
              >
                <span className="text-gray-300 flex items-center gap-2">
                  {player.name}
                  {!player.connected && <span className="text-xs text-orange-400">(offline)</span>}
                  <span className={`text-xs transition-transform ${expandedOpponents.has(player.id) ? 'rotate-180' : ''}`}>
                    ▼
                  </span>
                </span>
                <span className="text-sm text-gray-400">{player.handCount} cards in hand</span>
              </div>
              {expandedOpponents.has(player.id) && (
                <div className="mt-2 animate-slide-in-from-top">
                  <StackedCards faceUpCards={player.faceUp} faceDownCount={player.faceDownCount} size="small" />
                </div>
              )}
            </div>
          ))}
        </div>

        {/* Hand */}
        {gameState.myHand.length > 0 && !showFaceUp && (
          <Hand
            cards={gameState.myHand}
            selectedCards={selectedCards}
            playableCards={playableCards}
            onCardClick={isMyTurn ? handleCardClick : undefined}
            title={`Your Hand - ${gameState.myHand.length} Card${gameState.myHand.length !== 1 ? 's' : ''}`}
            headerAction={
              gameState.myFaceUp.length > 0 || gameState.myFaceDownCount > 0 ? (
                <button onClick={handleToggleFaceUp} className="text-sm text-gray-400 hover:text-white transition-colors">
                  Show piles ↑
                </button>
              ) : undefined
            }
            size="medium"
            className={`bg-gray-800/50 rounded-lg p-4 ${slideAnimation === 'bottom' ? 'animate-slide-in-from-bottom' : ''}`}
          />
        )}

        {/* Bonus play: emptying the hand lets you add matching face-up cards */}
        {bonusCards.length > 0 && !showFaceUp && (
          <Hand
            cards={bonusCards}
            selectedCards={selectedCards}
            playableCards={bonusCards}
            onCardClick={handleCardClick}
            title="Bonus: add matching face-up cards"
            size="medium"
            className="bg-green-900/40 rounded-lg p-4"
          />
        )}

        {/* Face-up and face-down piles */}
        {((gameState.myHand.length > 0 && showFaceUp) || isPlayingFaceUp) && (
          <div className={`bg-gray-800/50 rounded-lg p-4 ${slideAnimation === 'top' ? 'animate-slide-in-from-top' : ''}`}>
            <div className="flex items-center justify-between mb-2">
              <h3 className="text-lg font-semibold text-white">
                {!isPlayingFaceUp
                  ? 'Your piles'
                  : mustPickUp
                    ? 'No playable cards: choose face-up cards to take with the pile'
                    : 'Your face up cards (play from these)'}
              </h3>
              {!isPlayingFaceUp && gameState.myHand.length > 0 && (
                <button onClick={handleToggleFaceUp} className="text-sm text-gray-400 hover:text-white transition-colors">
                  Show hand ↓
                </button>
              )}
            </div>
            {isPlayingFaceUp ? (
              <Hand
                cards={gameState.myFaceUp}
                selectedCards={selectedCards}
                playableCards={mustPickUp ? gameState.myFaceUp : playableCards}
                onCardClick={isMyTurn ? handleCardClick : undefined}
                size="medium"
              />
            ) : (
              <StackedCards
                faceUpCards={gameState.myFaceUp}
                faceDownCount={gameState.myFaceDownCount}
                faceDownPlayed={gameState.myFaceDownPlayed}
              />
            )}
          </div>
        )}

        {isPlayingFaceDown && gameState.myFaceDownCount > 0 && (
          <StackedCards
            faceUpCards={[]}
            faceDownCount={gameState.myFaceDownCount}
            faceDownPlayed={gameState.myFaceDownPlayed}
            onFaceDownClick={handleFaceDownCardClick}
            isMyTurn={isMyTurn}
            isPlayingFromFaceDown={true}
          />
        )}

        {isMyTurn && !isPlayingFaceDown && (
          <div className="flex justify-center gap-4">
            {mustPickUp ? (
              <Button
                onClick={handlePickUpPile}
                variant="danger"
                size="large"
                disabled={isPlayingFaceUp && selectedCards.length === 0}
              >
                {isPlayingFaceUp ? 'Pick Up Pile + Selected' : 'Pick Up Pile (No valid plays)'}
              </Button>
            ) : (
              <Button onClick={handleSubmitPlay} variant="primary" size="large" disabled={cardsToPlay.length === 0}>
                Play Selected Cards
              </Button>
            )}
          </div>
        )}
      </div>
    </div>
  )
}
