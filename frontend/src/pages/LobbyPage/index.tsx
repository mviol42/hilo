import { useEffect, useState } from 'react'
import { useSearchParams, useNavigate } from 'react-router-dom'
import { CommandError } from '@/services/connection'
import { clearSession } from '@/services/sessions'
import { usePlayer, useUI } from '@/context'
import { useRoomSession } from '@/hooks'
import { Button, Input, PlayerList, RoomLoading, RoomUnavailable } from '@/components'
import { copyToClipboard, getLobbyShareLink } from '@/utils/url'
import { startCheck } from '@/utils/lobby'
import type { DeckStrategy, Player } from '@/types'

const DECK_STRATEGY_LABELS: Record<DeckStrategy, string> = {
  'standard': 'Standard',
  'quick': 'Quick',
  'mega-explosion': 'Mega Explosion'
};

export function LobbyPage() {
  const navigate = useNavigate()
  const [searchParams] = useSearchParams()
  const lobbyId = searchParams.get('id')

  const { playerName, setPlayerName } = usePlayer()
  const { showToast, setIsLoading } = useUI()
  const { status, error, playerId, lobby, send } = useRoomSession(lobbyId)

  const me = lobby?.players.find((p) => p.id === playerId)
  const [nameInput, setNameInput] = useState(playerName || '')
  const [deckStrategy, setDeckStrategy] = useState<DeckStrategy>('standard')

  const isReady = me?.isReady ?? false
  const isLeader = (id: string | null) => !!id && lobby?.leaderId === id

  // Show our name as the server knows it once connected.
  const myServerName = me?.name
  useEffect(() => {
    if (myServerName) setNameInput(myServerName)
  }, [myServerName])

  // Everyone moves to the game screen when the game starts.
  useEffect(() => {
    if (lobbyId && lobby?.status === 'in_game') {
      navigate(`/game?id=${lobbyId}`)
    }
  }, [lobbyId, lobby?.status, navigate])

  const run = async (action: () => Promise<void>, failure: string) => {
    try {
      setIsLoading(true)
      await action()
    } catch (e) {
      showToast((e as CommandError).message || failure, 'error')
    } finally {
      setIsLoading(false)
    }
  }

  const handleCopyLink = async () => {
    if (!lobbyId) return
    const success = await copyToClipboard(getLobbyShareLink(lobbyId))
    showToast(success ? 'Link copied to clipboard!' : 'Failed to copy link', success ? 'success' : 'error')
  }

  const handleCopyLobbyId = async () => {
    if (!lobbyId) return
    const success = await copyToClipboard(lobbyId)
    showToast(success ? 'Lobby ID copied to clipboard!' : 'Failed to copy lobby ID', success ? 'success' : 'error')
  }

  const handleUpdateName = async () => {
    const trimmedName = nameInput.trim()
    if (!trimmedName || trimmedName === me?.name) return
    setPlayerName(trimmedName)
    try {
      await send({ type: 'setName', name: trimmedName })
      showToast('Name updated!', 'success')
    } catch (e) {
      showToast((e as CommandError).message, 'error')
    }
  }

  const handleReady = () =>
    run(async () => {
      await send({ type: 'setReady', ready: true })
      showToast('You are ready!', 'success')
    }, 'Failed to mark as ready')

  const handleStartGame = () => run(() => send({ type: 'start', deckStrategy }), 'Failed to start game')

  const handleRemove = (player: Player) => {
    if (!window.confirm(`Remove ${player.name} from the room?`)) return
    run(async () => {
      await send({ type: 'kick', playerId: player.id })
      showToast(`${player.name} was removed`, 'info')
    }, 'Failed to remove player')
  }

  const handleLeaveLobby = async () => {
    if (!lobbyId) return
    try {
      await send({ type: 'leave' })
    } catch (e) {
      // The server confirms a leave by closing our seat ("removed").
      if ((e as CommandError).code !== 'removed') {
        showToast((e as CommandError).message || 'Failed to leave lobby', 'error')
        return
      }
    }
    clearSession(lobbyId)
    navigate('/')
  }

  if (!lobbyId) {
    return null
  }

  if (status === 'rejected' || status === 'closed') {
    return <RoomUnavailable error={error} roomId={lobbyId} />
  }

  if (!lobby) {
    return <RoomLoading message="Connecting to lobby..." />
  }

  const start = startCheck(lobby)
  const canStartGame = isLeader(playerId) && start.canStart

  return (
    <div className="min-h-screen flex items-center justify-center bg-gradient-to-br from-purple-600 to-indigo-700 p-4">
      <div className="bg-white rounded-2xl shadow-2xl p-8 max-w-2xl w-full">
        <div className="text-center mb-6">
          <h1 className="text-3xl font-bold text-gray-900 mb-2">Waiting Room</h1>
          <div className="flex items-center justify-center gap-2">
            <p className="text-gray-600 text-sm font-mono">
              Room ID: {lobbyId.substring(0, 8)}...
            </p>
            <button
              onClick={handleCopyLobbyId}
              className="text-purple-600 hover:text-purple-700 p-1 rounded hover:bg-purple-50 transition-colors"
              title="Copy lobby ID"
            >
              📋
            </button>
          </div>
        </div>

        <div className="space-y-6">
          {/* Player Name Input */}
          <div>
            <Input
              type="text"
              placeholder="Your name"
              value={nameInput}
              onChange={(e) => setNameInput(e.target.value)}
              onBlur={handleUpdateName}
              maxLength={20}
            />
          </div>

          {/* Copy Link Button */}
          <div>
            <Button
              onClick={handleCopyLink}
              variant="secondary"
              fullWidth
            >
              📋 Copy Invite Link
            </Button>
          </div>

          {/* Player List */}
          <div>
            <h2 className="text-xl font-semibold text-gray-900 mb-4">
              Players ({lobby?.players.length || 0})
            </h2>
            {lobby && (
              <PlayerList
                players={lobby.players}
                leaderId={lobby.leaderId}
                currentPlayerId={playerId ?? ''}
                onRemove={isLeader(playerId) ? handleRemove : undefined}
              />
            )}
          </div>

          {/* Action Buttons */}
          <div className="space-y-4">
            {isLeader(playerId) ? (
              <>
                {/* Deck Strategy Selector */}
                <div>
                  <label htmlFor="deck-strategy" className="block text-sm font-medium text-gray-700 mb-2">
                    Deck Strategy
                  </label>
                  <select
                    id="deck-strategy"
                    value={deckStrategy}
                    onChange={(e) => setDeckStrategy(e.target.value as DeckStrategy)}
                    className="w-full px-4 py-2 border border-gray-300 rounded-lg focus:ring-2 focus:ring-purple-500 focus:border-transparent bg-white text-gray-900"
                  >
                    <option value="standard">{DECK_STRATEGY_LABELS['standard']}</option>
                    <option value="quick">{DECK_STRATEGY_LABELS['quick']}</option>
                    <option value="mega-explosion">{DECK_STRATEGY_LABELS['mega-explosion']}</option>
                  </select>
                  <p className="text-gray-500 text-xs mt-1">
                    {deckStrategy === 'standard' && 'Full deck with 52 cards per deck'}
                    {deckStrategy === 'quick' && 'Half the standard cards for faster games'}
                    {deckStrategy === 'mega-explosion' && 'Standard deck + 1 extra 10 of each suit'}
                  </p>
                </div>
                <Button
                  onClick={handleStartGame}
                  variant="primary"
                  size="large"
                  fullWidth
                  disabled={!canStartGame}
                >
                  Begin Game
                </Button>
                {start.reason && (
                  <p className="text-gray-600 text-sm text-center">{start.reason}</p>
                )}
              </>
            ) : (
              <>
                <Button
                  onClick={handleReady}
                  variant="primary"
                  size="large"
                  fullWidth
                  disabled={isReady}
                >
                  {isReady ? '✓ Ready!' : 'Ready'}
                </Button>
                {isReady && (
                  <p className="text-gray-600 text-sm text-center">
                    Waiting for leader to start the game...
                  </p>
                )}
              </>
            )}
          </div>

          {/* Leave Button */}
          <div>
            <Button
              onClick={handleLeaveLobby}
              variant="danger"
              fullWidth
            >
              Leave Lobby
            </Button>
          </div>
        </div>
      </div>
    </div>
  )
}
