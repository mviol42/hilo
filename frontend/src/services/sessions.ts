/**
 * Per-room credentials. The token is the player's secret for that room; it is
 * only ever sent to the server when connecting.
 */
export interface RoomSession {
  playerId: string
  token: string
}

const SESSION_PREFIX = 'hilo:session:'
const PLAYER_NAME_KEY = 'hilo:playerName'

export function getSession(roomId: string): RoomSession | null {
  const raw = localStorage.getItem(SESSION_PREFIX + roomId)
  if (!raw) return null
  try {
    const parsed = JSON.parse(raw)
    if (typeof parsed?.playerId === 'string' && typeof parsed?.token === 'string') {
      return parsed
    }
  } catch {
    // fall through
  }
  localStorage.removeItem(SESSION_PREFIX + roomId)
  return null
}

export function saveSession(roomId: string, session: RoomSession): void {
  localStorage.setItem(SESSION_PREFIX + roomId, JSON.stringify(session))
}

export function clearSession(roomId: string): void {
  localStorage.removeItem(SESSION_PREFIX + roomId)
}

export function getPlayerName(): string | null {
  return localStorage.getItem(PLAYER_NAME_KEY)
}

export function savePlayerName(name: string): void {
  localStorage.setItem(PLAYER_NAME_KEY, name)
}
