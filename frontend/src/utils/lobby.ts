import type { LobbyState } from '@/types'

export interface StartCheck {
  /** Whether the server will accept `start` from the leader right now. */
  canStart: boolean
  /** Why not, for the leader. */
  reason: string | null
}

/**
 * Mirrors the server's start rule: at least two players, and every player
 * other than the leader is ready (online or not). The leader can remove
 * anyone who is holding things up.
 */
export function startCheck(lobby: LobbyState): StartCheck {
  if (lobby.players.length < 2) {
    return { canStart: false, reason: 'Waiting for at least 2 players...' }
  }
  const waiting = lobby.players.filter((p) => p.id !== lobby.leaderId && !p.isReady)
  if (waiting.length > 0) {
    const offline = waiting.filter((p) => !p.connected)
    const reason =
      offline.length > 0
        ? `Waiting for ${offline.map((p) => p.name).join(', ')} (offline). Remove them to start without them.`
        : 'Waiting for all players to be ready...'
    return { canStart: false, reason }
  }
  return { canStart: true, reason: null }
}
