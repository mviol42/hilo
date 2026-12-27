import { createContext, useCallback, useContext, useEffect, useMemo, useRef, useState, useSyncExternalStore } from 'react'
import type { ReactNode } from 'react'
import type { Command } from '@/types'
import { CommandError, RoomConnection } from '@/services/connection'
import type { ConnectionState } from '@/services/connection'
import type { RoomSession } from '@/services/sessions'

export type ConnectionFactory = (roomId: string, session: RoomSession) => RoomConnection

interface RoomContextValue {
  connection: RoomConnection | null
  state: ConnectionState | null
  /** Connect to a room (no-op if already connected to it with this session). */
  connect: (roomId: string, session: RoomSession) => void
  disconnect: () => void
  send: (cmd: Command) => Promise<void>
}

const RoomContext = createContext<RoomContextValue | undefined>(undefined)

const defaultFactory: ConnectionFactory = (roomId, session) => new RoomConnection({ roomId, token: session.token })
const noSubscribe = () => () => {}
const noState = () => null

export function RoomProvider({
  children,
  createConnection = defaultFactory,
}: {
  children: ReactNode
  createConnection?: ConnectionFactory
}) {
  const [connection, setConnection] = useState<RoomConnection | null>(null)
  const current = useRef<RoomConnection | null>(null)

  const state = useSyncExternalStore(
    connection ? connection.subscribe : noSubscribe,
    connection ? connection.getState : noState,
  )

  const connect = useCallback(
    (roomId: string, session: RoomSession) => {
      const existing = current.current
      if (existing && existing.roomId === roomId && existing.token === session.token) {
        const status = existing.getState().status
        if (status !== 'closed') return
      }
      existing?.close()
      const next = createConnection(roomId, session)
      current.current = next
      setConnection(next)
    },
    [createConnection],
  )

  const disconnect = useCallback(() => {
    current.current?.close()
    current.current = null
    setConnection(null)
  }, [])

  const send = useCallback((cmd: Command) => {
    const conn = current.current
    if (!conn) return Promise.reject(new CommandError('offline', 'Not connected to a room'))
    return conn.send(cmd)
  }, [])

  // Close the socket when the app unmounts.
  useEffect(() => () => current.current?.close(), [])

  const value = useMemo(
    () => ({ connection, state, connect, disconnect, send }),
    [connection, state, connect, disconnect, send],
  )
  return <RoomContext.Provider value={value}>{children}</RoomContext.Provider>
}

export function useRoom() {
  const context = useContext(RoomContext)
  if (!context) {
    throw new Error('useRoom must be used within RoomProvider')
  }
  return context
}
