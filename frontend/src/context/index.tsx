import type { ReactNode } from 'react'
import { PlayerProvider } from './PlayerContext'
import { RoomProvider } from './RoomContext'
import type { ConnectionFactory } from './RoomContext'
import { GameProvider } from './GameContext'
import { UIProvider } from './UIContext'

export function AppProviders({
  children,
  createConnection,
}: {
  children: ReactNode
  createConnection?: ConnectionFactory
}) {
  return (
    <PlayerProvider>
      <UIProvider>
        <RoomProvider createConnection={createConnection}>
          <GameProvider>{children}</GameProvider>
        </RoomProvider>
      </UIProvider>
    </PlayerProvider>
  )
}

// Re-export hooks
export { usePlayer } from './PlayerContext'
export { useRoom } from './RoomContext'
export { useGame } from './GameContext'
export { useUI } from './UIContext'
