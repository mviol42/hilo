import { useNavigate } from 'react-router-dom'
import type { ErrorBody } from '@/types'
import { Button } from './Button'
import { LoadingSpinner } from './LoadingSpinner'

export function RoomLoading({ message, dark = false }: { message: string; dark?: boolean }) {
  return (
    <div
      className={`min-h-screen flex items-center justify-center p-4 ${
        dark ? 'bg-gradient-to-br from-gray-900 to-gray-800' : 'bg-gradient-to-br from-purple-600 to-indigo-700'
      }`}
    >
      <div className={`${dark ? 'bg-gray-800' : 'bg-white'} rounded-2xl shadow-2xl p-8 max-w-md w-full text-center`}>
        <LoadingSpinner />
        <p className={`mt-4 ${dark ? 'text-gray-300' : 'text-gray-600'}`}>{message}</p>
      </div>
    </div>
  )
}

const MESSAGES: Record<string, string> = {
  room_not_found: 'This room no longer exists.',
  not_in_room: "You're not in this room anymore.",
  removed: 'You were removed from this room.',
}

/** The server refused our connection for good. */
export function RoomUnavailable({ error, roomId }: { error: ErrorBody | null; roomId: string }) {
  const navigate = useNavigate()
  const code = error?.code ?? ''
  const canJoin = code === 'not_in_room' || code === 'removed'
  return (
    <div className="min-h-screen flex items-center justify-center bg-gradient-to-br from-purple-600 to-indigo-700 p-4">
      <div className="bg-white rounded-2xl shadow-2xl p-8 max-w-md w-full text-center space-y-4">
        <p className="text-red-600 text-lg font-medium">{MESSAGES[code] ?? error?.message ?? 'Unable to open this room.'}</p>
        {canJoin && (
          <Button onClick={() => navigate(`/join?id=${roomId}`)} variant="primary" fullWidth>
            Join again
          </Button>
        )}
        <Button onClick={() => navigate('/')} variant={canJoin ? 'secondary' : 'primary'} fullWidth>
          Return Home
        </Button>
      </div>
    </div>
  )
}
