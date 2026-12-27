import { useEffect } from 'react'
import { useNavigate } from 'react-router-dom'
import { useRoom, useUI } from '@/context'
import { clearSession, getSession } from '@/services/sessions'

/** Shown on the home page when a room we were in has closed. */
export const ROOM_CLOSED_MESSAGE = 'That room has closed.'

/**
 * Keep this page connected to `roomId` using the stored credentials.
 * Redirects to the join page when we have no seat in the room, and to the
 * home page when the room no longer exists.
 */
export function useRoomSession(roomId: string | null) {
  const navigate = useNavigate()
  const { showToast } = useUI()
  const { connection, state, connect, send } = useRoom()
  const session = roomId ? getSession(roomId) : null

  // Only on arriving at a room: losing the seat later (left, removed) must not
  // bounce the page to the join form.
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
  }, [roomId, connect, navigate])

  const mine = connection && connection.roomId === roomId ? state : null
  const rejection = mine?.status === 'rejected' ? (mine.error?.code ?? 'rejected') : null

  // Our seat or the room is gone: forget the credentials. A closed room has
  // nothing left to show, so go home.
  useEffect(() => {
    if (!roomId || !rejection) return
    clearSession(roomId)
    if (rejection === 'room_not_found') {
      showToast(ROOM_CLOSED_MESSAGE, 'info')
      navigate('/', { replace: true })
    }
  }, [roomId, rejection, navigate, showToast])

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
