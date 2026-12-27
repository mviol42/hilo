import { createContext, useContext, useState } from 'react'
import type { ReactNode } from 'react'
import { getPlayerName, savePlayerName } from '@/services/sessions'

/** The display name this browser uses when joining rooms. */
interface PlayerContextValue {
  playerName: string | null
  setPlayerName: (name: string) => void
}

const PlayerContext = createContext<PlayerContextValue | undefined>(undefined)

export function PlayerProvider({ children }: { children: ReactNode }) {
  const [playerName, setPlayerNameState] = useState<string | null>(() => getPlayerName())

  const setPlayerName = (name: string) => {
    savePlayerName(name)
    setPlayerNameState(name)
  }

  return <PlayerContext.Provider value={{ playerName, setPlayerName }}>{children}</PlayerContext.Provider>
}

export function usePlayer() {
  const context = useContext(PlayerContext)
  if (!context) {
    throw new Error('usePlayer must be used within PlayerProvider')
  }
  return context
}
