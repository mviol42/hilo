import { render, screen, renderHook } from '@testing-library/react'
import userEvent from '@testing-library/user-event'
import { describe, it, expect, beforeEach, vi } from 'vitest'
import '@testing-library/jest-dom'
import { PlayerProvider, usePlayer } from './PlayerContext'

describe('PlayerContext', () => {
  beforeEach(() => {
    localStorage.clear()
  })

  function TestComponent() {
    const { playerName, setPlayerName } = usePlayer()
    return (
      <div>
        <p data-testid="player-name">{playerName || 'No name'}</p>
        <button onClick={() => setPlayerName('Alice')}>Set Name</button>
      </div>
    )
  }

  it('updates player name', async () => {
    const user = userEvent.setup()

    render(
      <PlayerProvider>
        <TestComponent />
      </PlayerProvider>
    )

    expect(screen.getByTestId('player-name')).toHaveTextContent('No name')

    await user.click(screen.getByText('Set Name'))

    expect(screen.getByTestId('player-name')).toHaveTextContent('Alice')
  })

  it('persists player name in localStorage', async () => {
    const user = userEvent.setup()

    render(
      <PlayerProvider>
        <TestComponent />
      </PlayerProvider>
    )

    await user.click(screen.getByText('Set Name'))

    expect(localStorage.getItem('hilo:playerName')).toBe('Alice')
  })

  it('loads existing player name from localStorage', () => {
    localStorage.setItem('hilo:playerName', 'Bob')

    render(
      <PlayerProvider>
        <TestComponent />
      </PlayerProvider>
    )

    expect(screen.getByTestId('player-name')).toHaveTextContent('Bob')
  })

  it('throws error when usePlayer is used outside provider', () => {
    // Suppress console.error for this test
    const originalError = console.error
    console.error = vi.fn()

    expect(() => {
      renderHook(() => usePlayer())
    }).toThrow('usePlayer must be used within PlayerProvider')

    console.error = originalError
  })
})
