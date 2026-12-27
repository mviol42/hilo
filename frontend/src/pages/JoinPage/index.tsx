import { useState, useEffect } from 'react'
import { useSearchParams, useNavigate } from 'react-router-dom'
import { apiClient, ApiError } from '@/services/api'
import { getSession } from '@/services/sessions'
import { ROOM_CLOSED_MESSAGE } from '@/hooks/useRoomSession'
import { usePlayer, useUI } from '@/context'
import { Button, Input } from '@/components'

export function JoinPage() {
  const navigate = useNavigate()
  const [searchParams] = useSearchParams()
  const lobbyId = searchParams.get('id')

  const { playerName, setPlayerName } = usePlayer()
  const { showToast, setIsLoading } = useUI()

  const [nameInput, setNameInput] = useState(playerName || '')
  const [joinError, setJoinError] = useState<string | null>(null)

  useEffect(() => {
    if (!lobbyId) {
      navigate('/')
      return
    }
    if (getSession(lobbyId)) {
      // Already have a seat in this room (e.g. reopened the invite link).
      navigate(`/lobby?id=${lobbyId}`, { replace: true })
      return
    }
    // Say up front if the room is gone or can't be joined, instead of after
    // the player has typed their name.
    let cancelled = false
    apiClient
      .getRoomStatus(lobbyId)
      .then((room) => {
        if (cancelled) return
        if (!room.exists) {
          showToast(ROOM_CLOSED_MESSAGE, 'info')
          navigate('/', { replace: true })
        } else if (room.status === 'in_game') {
          setJoinError('This game has already started. You can join when they start the next one.')
        } else if (!room.joinable) {
          setJoinError('This lobby is full.')
        }
      })
      .catch(() => {
        // Offline or server error: let the Join button report it.
      })
    return () => {
      cancelled = true
    }
  }, [lobbyId, navigate, showToast])

  const handleJoinLobby = async () => {
    if (!lobbyId) return

    try {
      setIsLoading(true)
      setJoinError(null)
      if (nameInput.trim()) {
        setPlayerName(nameInput.trim())
      }
      await apiClient.joinRoom(lobbyId.trim(), nameInput.trim())
      navigate(`/lobby?id=${lobbyId.trim()}`)
      showToast('Joined lobby successfully!', 'success')
    } catch (error) {
      const e = error as ApiError
      if (e.status === 404) {
        setJoinError('This lobby no longer exists.')
      } else if (e.code === 'game_in_progress') {
        setJoinError('This game has already started. You cannot join an in-progress game.')
      } else if (e.code === 'room_full') {
        setJoinError('This lobby is full.')
      } else if (e.status === null) {
        setJoinError('Unable to connect to server. Please check your internet connection.')
      } else {
        setJoinError('Failed to join lobby. Please try again.')
      }
    } finally {
      setIsLoading(false)
    }
  }

  const handleKeyPress = (e: React.KeyboardEvent) => {
    if (e.key === 'Enter') {
      handleJoinLobby()
    }
  }

  if (!lobbyId) {
    return null
  }

  return (
    <div className="min-h-screen flex items-center justify-center bg-gradient-to-br from-purple-600 to-indigo-700 p-4">
      <div className="bg-white rounded-2xl shadow-2xl p-8 max-w-md w-full">
        <h1 className="text-4xl font-bold text-center mb-8 text-gray-900">
          Join Game
        </h1>

        <div className="space-y-6">
          {/* Lobby ID Display */}
          <div>
            <label className="block text-sm font-medium text-gray-700 mb-2">
              Lobby ID
            </label>
            <div className="px-4 py-2 bg-gray-100 rounded-lg text-gray-700 font-mono text-center">
              {lobbyId.substring(0, 8)}...
            </div>
          </div>

          {/* Player Name Input */}
          <div>
            <label className="block text-sm font-medium text-gray-700 mb-2">
              Your Name
            </label>
            <Input
              type="text"
              placeholder="Enter your name (optional)"
              value={nameInput}
              onChange={(e) => setNameInput(e.target.value)}
              onKeyPress={handleKeyPress}
              maxLength={20}
            />
          </div>

          {/* Join Button */}
          <div>
            <Button
              onClick={handleJoinLobby}
              variant="primary"
              size="large"
              fullWidth
            >
              Join Lobby
            </Button>
          </div>

          {/* Error Message */}
          {joinError && (
            <p className="text-red-600 text-sm text-center">{joinError}</p>
          )}

          {/* Back Link */}
          <div className="text-center">
            <button
              onClick={() => navigate('/')}
              className="text-purple-600 hover:text-purple-700 text-sm font-medium"
            >
              ← Back to Home
            </button>
          </div>
        </div>
      </div>
    </div>
  )
}
