import type { Player, PlayerId } from '@/types'

interface PlayerListProps {
  players: Player[]
  leaderId: PlayerId
  currentPlayerId: PlayerId
  /** When given (leader only), shows a Remove button next to every other player. */
  onRemove?: (player: Player) => void
}

export function PlayerList({ players, leaderId, currentPlayerId, onRemove }: PlayerListProps) {
  return (
    <div className="space-y-2">
      {players.map((player) => (
        <div
          key={player.id}
          className={`flex justify-between items-center p-4 border-2 rounded-lg ${
            player.id === currentPlayerId
              ? 'bg-blue-50 border-blue-500'
              : 'bg-gray-50 border-gray-200'
          }`}
        >
          <div className="flex items-center gap-2">
            <span className="font-medium text-gray-900">
              {player.name}
            </span>
            {player.id === leaderId && (
              <span className="bg-yellow-400 text-gray-900 text-xs px-2 py-1 rounded font-semibold">
                Leader
              </span>
            )}
            {!player.connected && (
              <span className="text-orange-500 text-xs font-medium">offline</span>
            )}
            {player.id === currentPlayerId && (
              <span className="bg-blue-600 text-white text-xs px-2 py-1 rounded font-semibold">
                You
              </span>
            )}
          </div>
          <div className="text-sm flex items-center gap-3">
            {player.id === leaderId ? (
              <span className="text-gray-600">Host</span>
            ) : player.isReady ? (
              <span className="text-green-600 font-semibold">✓ Ready</span>
            ) : (
              <span className="text-gray-400">Waiting...</span>
            )}
            {onRemove && player.id !== currentPlayerId && (
              <button
                type="button"
                onClick={() => onRemove(player)}
                className="p-1 -m-1 rounded text-gray-400 hover:text-red-600 hover:bg-red-50 transition-colors"
                aria-label={`Remove ${player.name}`}
                title={`Remove ${player.name}`}
              >
                <svg
                  xmlns="http://www.w3.org/2000/svg"
                  fill="none"
                  viewBox="0 0 24 24"
                  strokeWidth={1.5}
                  stroke="currentColor"
                  className="size-5"
                  aria-hidden="true"
                >
                  <path strokeLinecap="round" strokeLinejoin="round" d="M6 18 18 6M6 6l12 12" />
                </svg>
              </button>
            )}
          </div>
        </div>
      ))}
    </div>
  )
}
