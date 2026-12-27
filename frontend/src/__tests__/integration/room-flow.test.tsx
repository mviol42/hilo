/**
 * Page-level flows with the real RoomConnection talking to a fake socket.
 */
import { act, fireEvent, render, screen, waitFor } from '@testing-library/react'
import { createMemoryRouter, RouterProvider } from 'react-router-dom'
import { afterEach, describe, expect, it, beforeEach, vi } from 'vitest'
import { AppProviders } from '@/context'
import type { ConnectionFactory } from '@/context/RoomContext'
import { RoomConnection } from '@/services/connection'
import { getSession, saveSession } from '@/services/sessions'
import { apiClient } from '@/services/api'
import { ConnectionStatus, ToastContainer } from '@/components'
import { routes } from '@/router'
import type { LobbyState, PlayerView } from '@/types'
import { FakeSocket, card, lobby, view } from '@/tests/fakeSocket'

const ROOM = 'room-1'

function renderApp(path: string) {
  const sockets: FakeSocket[] = []
  const factory: ConnectionFactory = (roomId, session) =>
    new RoomConnection({
      roomId,
      token: session.token,
      baseUrl: 'ws://test',
      backoffBaseMs: 1,
      random: () => 0,
      createSocket: (url) => {
        const s = new FakeSocket(url)
        sockets.push(s)
        return s
      },
    })
  const router = createMemoryRouter(routes, { initialEntries: [path] })
  const utils = render(
    <AppProviders createConnection={factory}>
      <ConnectionStatus />
      <RouterProvider router={router} />
      <ToastContainer />
    </AppProviders>,
  )
  const latest = () => sockets[sockets.length - 1]
  const socketCount = async (n: number) => waitFor(() => expect(sockets.length).toBe(n))
  /** The server accepts the socket and sends the room state. */
  const serve = (s: FakeSocket, version: number, lobbyState: LobbyState, game: PlayerView | null = null) =>
    act(() => {
      s.open()
      s.receive({ t: 'welcome', roomId: ROOM, playerId: 'me' })
      s.receive({ t: 'snapshot', version, lobby: lobbyState, game })
    })
  const push = (version: number, lobbyState: LobbyState, game: PlayerView | null = null) =>
    act(() => latest().receive({ t: 'snapshot', version, lobby: lobbyState, game }))
  const clickCard = (id: number) => {
    const el = utils.container.querySelector(`[data-card-id="${id}"]`)
    if (!el) throw new Error(`card ${id} not rendered`)
    fireEvent.click(el)
  }
  return { ...utils, sockets, router, latest, socketCount, serve, push, clickCard }
}

const inGame = lobby({ status: 'in_game' })
const guestLobby = lobby({
  leaderId: 'bob',
  players: [
    { id: 'bob', name: 'Bob', isLeader: true, isReady: true, connected: true },
    { id: 'me', name: 'Me', isLeader: false, isReady: false, connected: true },
  ],
})

describe('room flows', () => {
  beforeEach(() => {
    saveSession(ROOM, { playerId: 'me', token: 'secret' })
  })

  afterEach(() => {
    vi.restoreAllMocks()
  })

  it('a room that has closed sends you home with a message', async () => {
    const app = renderApp(`/lobby?id=${ROOM}`)
    await app.socketCount(1)
    act(() => {
      app.latest().open()
      app.latest().receive({ t: 'rejected', error: { code: 'room_not_found', message: 'This room has closed' } })
    })
    await waitFor(() => expect(app.router.state.location.pathname).toBe('/'))
    expect(await screen.findByText('That room has closed.')).toBeInTheDocument()
    expect(getSession(ROOM)).toBeNull()
  })

  it('leaving the lobby goes home, not to the join page', async () => {
    vi.spyOn(window, 'confirm').mockReturnValue(true)
    const app = renderApp(`/lobby?id=${ROOM}`)
    await app.socketCount(1)
    app.serve(app.latest(), 1, lobby({ players: [lobby().players[0]] }))
    await screen.findByText('Waiting Room')
    fireEvent.click(screen.getByRole('button', { name: /Leave/ }))
    await waitFor(() => expect(app.latest().lastCommand()?.cmd).toEqual({ type: 'leave' }))
    act(() => {
      app.latest().ackLast()
      app.latest().receive({ t: 'rejected', error: { code: 'removed', message: 'You left the room' } })
    })
    await waitFor(() => expect(app.router.state.location.pathname).toBe('/'))
    expect(getSession(ROOM)).toBeNull()
  })

  it('the join page sends you home if the room is gone', async () => {
    localStorage.clear()
    vi.spyOn(apiClient, 'getRoomStatus').mockResolvedValue({ exists: false, status: null, playerCount: 0, joinable: false })
    const app = renderApp(`/join?id=${ROOM}`)
    await waitFor(() => expect(app.router.state.location.pathname).toBe('/'))
    expect(await screen.findByText('That room has closed.')).toBeInTheDocument()
  })

  it('the join page says up front when a game is in progress', async () => {
    localStorage.clear()
    vi.spyOn(apiClient, 'getRoomStatus').mockResolvedValue({ exists: true, status: 'in_game', playerCount: 2, joinable: false })
    renderApp(`/join?id=${ROOM}`)
    expect(await screen.findByText(/already started/)).toBeInTheDocument()
  })

  it('unknown pages go home', async () => {
    const app = renderApp('/nope')
    await waitFor(() => expect(app.router.state.location.pathname).toBe('/'))
  })

  it('sends players without a seat to the join page', async () => {
    localStorage.clear()
    renderApp(`/lobby?id=${ROOM}`)
    expect(await screen.findByText('Join Game')).toBeInTheDocument()
  })

  it('shows the lobby from the server and readies up', async () => {
    const app = renderApp(`/lobby?id=${ROOM}`)
    await app.socketCount(1)
    expect(app.latest().url).toBe(`ws://test/ws?room=${ROOM}&token=secret`)
    app.serve(app.latest(), 1, guestLobby)
    expect(await screen.findByText('Waiting Room')).toBeInTheDocument()
    expect(screen.getByText('Bob')).toBeInTheDocument()

    fireEvent.click(screen.getByRole('button', { name: 'Ready' }))
    await waitFor(() => expect(app.latest().lastCommand()?.cmd).toEqual({ type: 'setReady', ready: true }))
    act(() => app.latest().ackLast())
    expect(await screen.findByText('You are ready!')).toBeInTheDocument()
  })

  it('the leader can remove an offline player who is holding up the start', async () => {
    const confirm = vi.spyOn(window, 'confirm').mockReturnValue(true)
    const app = renderApp(`/lobby?id=${ROOM}`)
    await app.socketCount(1)
    const stuck = lobby({
      players: [
        { id: 'me', name: 'Me', isLeader: true, isReady: true, connected: true },
        { id: 'bob', name: 'Bob', isLeader: false, isReady: false, connected: false },
      ],
    })
    app.serve(app.latest(), 1, stuck)
    expect(await screen.findByText(/Waiting for Bob \(offline\)/)).toBeInTheDocument()
    expect(screen.getByRole('button', { name: 'Begin Game' })).toBeDisabled()

    fireEvent.click(screen.getByRole('button', { name: 'Remove Bob' }))
    expect(confirm).toHaveBeenCalledWith('Remove Bob from the room?')
    await waitFor(() => expect(app.latest().lastCommand()?.cmd).toEqual({ type: 'kick', playerId: 'bob' }))
    confirm.mockRestore()
  })

  it('only the leader sees Remove buttons', async () => {
    const app = renderApp(`/lobby?id=${ROOM}`)
    await app.socketCount(1)
    app.serve(app.latest(), 1, guestLobby)
    await screen.findByText('Waiting Room')
    expect(screen.queryByRole('button', { name: /^Remove/ })).not.toBeInTheDocument()
  })

  it('a removed player is told so and can join again', async () => {
    const app = renderApp(`/lobby?id=${ROOM}`)
    await app.socketCount(1)
    app.serve(app.latest(), 1, guestLobby)
    await screen.findByText('Waiting Room')
    act(() => app.latest().receive({ t: 'rejected', error: { code: 'removed', message: 'The leader removed you from the room' } }))
    expect(await screen.findByText('You were removed from this room.')).toBeInTheDocument()
    expect(screen.getByRole('button', { name: 'Join again' })).toBeInTheDocument()
  })

  it('moves to the game when it starts and selects face-up cards by id', async () => {
    const app = renderApp(`/lobby?id=${ROOM}`)
    await app.socketCount(1)
    app.serve(app.latest(), 1, lobby())
    await screen.findByText('Waiting Room')

    const hand = [card(1, '5'), card(2, '5'), card(3, '9'), card(4, 'K'), card(5, 'A'), card(6, '3')]
    app.push(2, inGame, view({ phase: 'setup', myHand: hand, myFaceUp: [], myFaceUpChosen: false, playableCards: undefined }))
    expect(await screen.findByText('Select 3 cards for your face-up pile')).toBeInTheDocument()
    expect(app.router.state.location.pathname).toBe('/game')

    app.clickCard(2)
    app.clickCard(4)
    app.clickCard(5)
    fireEvent.click(screen.getByRole('button', { name: 'Confirm Selection' }))
    await waitFor(() => expect(app.latest().lastCommand()?.cmd).toEqual({ type: 'selectFaceUp', cardIds: [2, 4, 5] }))
  })

  it('plays selected cards on my turn', async () => {
    const app = renderApp(`/game?id=${ROOM}`)
    await app.socketCount(1)
    app.serve(app.latest(), 3, inGame, view())
    await screen.findByText('Your Turn')
    app.clickCard(1)
    fireEvent.click(screen.getByRole('button', { name: 'Play Selected Cards' }))
    await waitFor(() => expect(app.latest().lastCommand()?.cmd).toEqual({ type: 'play', cardIds: [1] }))
  })

  it('picks up with a chosen face-up rank when nothing is playable', async () => {
    const app = renderApp(`/game?id=${ROOM}`)
    await app.socketCount(1)
    const v = view({
      myHand: [],
      myFaceUp: [card(4, 'Q'), card(5, '7'), card(6, '7', 'spades')],
      pile: [card(30, 'A')],
      playableCards: [],
    })
    app.serve(app.latest(), 3, inGame, v)
    const button = await screen.findByRole('button', { name: 'Pick Up Pile + Selected' })
    expect(button).toBeDisabled()
    app.clickCard(5)
    app.clickCard(6)
    fireEvent.click(button)
    await waitFor(() => expect(app.latest().lastCommand()?.cmd).toEqual({ type: 'pickUp', faceUpCardIds: [5, 6] }))
  })

  it('reconnects by itself and resyncs from the new snapshot', async () => {
    const app = renderApp(`/game?id=${ROOM}`)
    await app.socketCount(1)
    app.serve(app.latest(), 3, inGame, view({ deckCount: 20 }))
    expect(await screen.findByText('Deck: 20 cards')).toBeInTheDocument()

    act(() => app.latest().drop())
    expect(await screen.findByText(/Connection lost/)).toBeInTheDocument()

    await app.socketCount(2)
    // Same credentials; nothing to rejoin: the server sends the state on connect.
    expect(app.latest().url).toBe(`ws://test/ws?room=${ROOM}&token=secret`)
    app.serve(app.latest(), 9, inGame, view({ deckCount: 7, stateVersion: 9 }))
    expect(await screen.findByText('Deck: 7 cards')).toBeInTheDocument()
    expect(screen.queryByText(/Connection lost/)).not.toBeInTheDocument()
    expect(app.latest().commands()).toEqual([])
  })

  it('forgets the seat when the server rejects it', async () => {
    const app = renderApp(`/lobby?id=${ROOM}`)
    await app.socketCount(1)
    act(() => {
      app.latest().open()
      app.latest().receive({ t: 'rejected', error: { code: 'not_in_room', message: 'You are not in this room' } })
    })
    expect(await screen.findByText("You're not in this room anymore.")).toBeInTheDocument()
    expect(getSession(ROOM)).toBeNull()
  })

  it('play again takes everyone back to the lobby', async () => {
    const app = renderApp(`/game?id=${ROOM}`)
    await app.socketCount(1)
    const ended = view({
      phase: 'ended',
      winner: 'me',
      winnerName: 'Me',
      playableCards: undefined,
      lastAction: { seq: 40, type: 'play_cards', playerId: 'me', playerName: 'Me', cards: [card(9, 'A')], fromFaceDown: false },
    })
    app.serve(app.latest(), 50, inGame, ended)
    expect(await screen.findByText('🎉 You Won!')).toBeInTheDocument()

    fireEvent.click(screen.getByRole('button', { name: 'Play Again' }))
    await waitFor(() => expect(app.latest().lastCommand()?.cmd).toEqual({ type: 'playAgain' }))
    // The room returns to waiting; the finished game is still in the snapshot.
    app.push(51, lobby({ status: 'waiting' }), { ...ended, stateVersion: 51 })
    act(() => app.latest().ackLast())
    expect(await screen.findByText('Waiting Room')).toBeInTheDocument()
    expect(app.router.state.location.pathname).toBe('/lobby')
  })

  it('a player still on the results screen stays there when someone else plays again', async () => {
    const app = renderApp(`/game?id=${ROOM}`)
    await app.socketCount(1)
    const ended = view({ phase: 'ended', winner: 'bob', winnerName: 'Bob', playableCards: undefined })
    app.serve(app.latest(), 50, inGame, ended)
    expect(await screen.findByText('Bob won!')).toBeInTheDocument()
    app.push(51, lobby({ status: 'waiting' }), { ...ended, stateVersion: 51 })
    await new Promise((r) => setTimeout(r, 20))
    expect(screen.getByText('Bob won!')).toBeInTheDocument()
    expect(app.router.state.location.pathname).toBe('/game')
  })

  it('back to menu after a game leaves the room', async () => {
    const app = renderApp(`/game?id=${ROOM}`)
    await app.socketCount(1)
    app.serve(app.latest(), 50, inGame, view({ phase: 'ended', winner: 'bob', winnerName: 'Bob', playableCards: undefined }))
    fireEvent.click(await screen.findByRole('button', { name: 'Back to Menu' }))
    await waitFor(() => expect(app.latest().lastCommand()?.cmd).toEqual({ type: 'leave' }))
    act(() => app.latest().ackLast())
    await waitFor(() => expect(app.router.state.location.pathname).toBe('/'))
    expect(getSession(ROOM)).toBeNull()
  })
})
