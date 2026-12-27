import type { Card, LobbyState, PlayerView, ServerMessage } from '@/types'

/** In-memory stand-in for a browser WebSocket, driven by the test. */
export class FakeSocket {
  readyState = 0
  sent: unknown[] = []
  closedWith: number | null = null
  onopen: ((ev: Event) => void) | null = null
  onmessage: ((ev: MessageEvent) => void) | null = null
  onclose: ((ev: CloseEvent) => void) | null = null
  onerror: ((ev: Event) => void) | null = null
  readonly url: string

  constructor(url: string) {
    this.url = url
  }

  send(data: string) {
    this.sent.push(JSON.parse(data))
  }

  close(code = 1000) {
    this.closedWith = code
    this.readyState = 3
  }

  // ---- test controls

  open() {
    this.readyState = 1
    this.onopen?.(new Event('open'))
  }

  receive(msg: ServerMessage) {
    this.onmessage?.({ data: JSON.stringify(msg) } as MessageEvent)
  }

  /** The server side drops the connection. */
  drop(code = 1006) {
    this.readyState = 3
    this.onclose?.({ code } as CloseEvent)
  }

  /** Commands sent by the client, newest last. */
  commands() {
    return this.sent.filter((m) => (m as { t: string }).t === 'cmd') as Array<{ t: 'cmd'; id: number; cmd: unknown }>
  }

  lastCommand() {
    const cmds = this.commands()
    return cmds[cmds.length - 1]
  }

  /** Accept the most recent command. */
  ackLast(ok = true, error?: { code: string; message: string }) {
    const cmd = this.lastCommand()
    this.receive({ t: 'ack', id: cmd.id, ok, error: error ?? null })
  }
}

export function card(id: number, rank: Card['rank'], suit: Card['suit'] = 'hearts'): Card {
  return { id, rank, suit }
}

export function lobby(overrides: Partial<LobbyState> = {}): LobbyState {
  return {
    id: 'room-1',
    leaderId: 'me',
    status: 'waiting',
    players: [
      { id: 'me', name: 'Me', isLeader: true, isReady: true, connected: true },
      { id: 'bob', name: 'Bob', isLeader: false, isReady: false, connected: true },
    ],
    ...overrides,
  }
}

export function view(overrides: Partial<PlayerView> = {}): PlayerView {
  return {
    id: 'game-1',
    phase: 'playing',
    myHand: [card(1, '5'), card(2, '9'), card(3, 'K')],
    myFaceUp: [card(4, 'Q'), card(5, '7'), card(6, '3')],
    myFaceUpChosen: true,
    myFaceDownCount: 3,
    myFaceDownPlayed: [false, false, false],
    otherPlayers: [
      { id: 'bob', name: 'Bob', handCount: 3, faceUp: [card(10, 'A')], faceDownCount: 3, faceUpChosen: true, connected: true },
    ],
    pile: [],
    deckCount: 20,
    activePlayerId: 'me',
    playableCards: [card(1, '5'), card(2, '9'), card(3, 'K')],
    playerNames: { me: 'Me', bob: 'Bob' },
    turnOrder: ['me', 'bob'],
    stateVersion: 1,
    ...overrides,
  }
}
