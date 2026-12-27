import { useEffect } from 'react'
import { useNavigate } from 'react-router-dom'
import { useRoom } from '@/context'
import { clearSession, getSession } from '@/services/sessions'

/**
 * Keep this page connected to `roomId` using the stored credentials.
 * Redirects to the join page when we have no seat in the room.
 */
export function useRoomSession(roomId: string | null) {
  const navigate = useNavigate()
  const { connection, state, connect, send } = useRoom()
  const session = roomId ? getSession(roomId) : null
  const token = session?.token

  useEffect(() => {
    if (!roomId) {
      navigate('/', { replace: true })
      return
    }
    const s = getSession(roomId)
    if (!s) {
      navigate(`/join?id=${roomId}`, { replace: true })
      return
    }
    connect(roomId, s)
  }, [roomId, token, connect, navigate])

  const mine = connection && connection.roomId === roomId ? state : null

  // Our seat is gone (left, removed, or the room expired): forget the credentials.
  useEffect(() => {
    if (roomId && mine?.status === 'rejected') {
      clearSession(roomId)
    }
  }, [roomId, mine?.status])

  return {
    status: mine?.status ?? 'connecting',
    attempt: mine?.attempt ?? 0,
    error: mine?.error ?? null,
    playerId: mine?.playerId ?? session?.playerId ?? null,
    snapshot: mine?.snapshot ?? null,
    lobby: mine?.snapshot?.lobby ?? null,
    game: mine?.snapshot?.game ?? null,
    send,
  }
}
