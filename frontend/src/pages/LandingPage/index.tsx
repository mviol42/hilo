import { useEffect, useState } from 'react'
import { useNavigate } from 'react-router-dom'
import { apiClient, ApiError } from '@/services/api'
import { usePlayer, useUI, useRoom } from '@/context'
import { Button, Input, HowToPlayModal } from '@/components'

/** Accept a bare room id or a pasted invite link. */
function parseRoomInput(input: string): string {
  const trimmed = input.trim()
  try {
    return new URL(trimmed).searchParams.get('id') || trimmed
  } catch {
    return trimmed
  }
}

export function LandingPage() {
  const navigate = useNavigate()
  const { playerName, setPlayerName } = usePlayer()
  const { showToast, setIsLoading } = useUI()
  const { disconnect } = useRoom()

  const [lobbyIdInput, setLobbyIdInput] = useState('')
  const [joinError, setJoinError] = useState<string | null>(null)
  const [nameInput, setNameInput] = useState(playerName || '')
  const [showHowToPlay, setShowHowToPlay] = useState(false)

  // Leaving to the home screen closes any room connection.
  useEffect(() => disconnect(), [disconnect])

  const rememberName = () => {
    if (nameInput.trim()) {
      setPlayerName(nameInput.trim())
    }
  }

  const handleCreateLobby = async () => {
    try {
      setIsLoading(true)
      setJoinError(null)
      rememberName()
      const { roomId } = await apiClient.createRoom()
      await apiClient.joinRoom(roomId, nameInput.trim())
      navigate(`/lobby?id=${roomId}`)
      showToast('Lobby created successfully!', 'success')
    } catch (error) {
      console.error('Failed to create lobby:', error)
      showToast('Failed to create lobby. Please try again.', 'error')
    } finally {
      setIsLoading(false)
    }
  }

  const handleJoinLobby = async () => {
    const roomId = parseRoomInput(lobbyIdInput)
    if (!roomId) {
      setJoinError('Please enter a room ID')
      return
    }
    try {
      setIsLoading(true)
      setJoinError(null)
      rememberName()
      await apiClient.joinRoom(roomId, nameInput.trim())
      navigate(`/lobby?id=${roomId}`)
      showToast('Joined lobby successfully!', 'success')
    } catch (error) {
      const e = error as ApiError
      if (e.status === 404) {
        setJoinError("That room doesn't exist or has closed.")
      } else if (e.status === 409) {
        setJoinError(e.message || 'Cannot join lobby (game may have started)')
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

  return (
    <div className="min-h-screen flex items-center justify-center bg-gradient-to-br from-purple-600 to-indigo-700 p-4">
      <div className="bg-white rounded-2xl shadow-2xl p-8 max-w-md w-full">
        <h1 className="text-4xl font-bold text-center mb-8 text-gray-900">
          Hi-Lo Card Game
        </h1>

        <div className="space-y-6">
          {/* Player Name Input */}
          <div>
            <Input
              type="text"
              placeholder="Your name (optional)"
              value={nameInput}
              onChange={(e) => setNameInput(e.target.value)}
              maxLength={20}
            />
          </div>

          {/* Create Lobby */}
          <div>
            <Button
              onClick={handleCreateLobby}
              variant="primary"
              size="large"
              fullWidth
            >
              Create Lobby
            </Button>
          </div>

          {/* Divider */}
          <div className="relative">
            <div className="absolute inset-0 flex items-center">
              <div className="w-full border-t border-gray-300"></div>
            </div>
            <div className="relative flex justify-center text-sm">
              <span className="px-2 bg-white text-gray-500">OR</span>
            </div>
          </div>

          {/* Join Lobby */}
          <div>
            <div className="flex gap-2">
              <Input
                type="text"
                placeholder="Enter room id..."
                value={lobbyIdInput}
                onChange={(e) => {
                  setLobbyIdInput(e.target.value)
                  setJoinError(null)
                }}
                onKeyPress={handleKeyPress}
                error={!!joinError}
              />
              <Button
                onClick={handleJoinLobby}
                variant="secondary"
              >
                Join
              </Button>
            </div>
            {joinError && (
              <p className="text-red-600 text-sm mt-2">{joinError}</p>
            )}
          </div>
        </div>

        {/* Footer */}
        <div className="mt-8 text-center">
          <a
            href="#"
            onClick={(e) => {
              e.preventDefault()
              setShowHowToPlay(true)
            }}
            className="text-purple-600 hover:text-purple-700 text-sm font-medium cursor-pointer"
          >
            How to Play
          </a>
        </div>
      </div>

      <HowToPlayModal
        isOpen={showHowToPlay}
        onClose={() => setShowHowToPlay(false)}
      />
    </div>
  )
}
