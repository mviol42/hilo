import type { Command, ErrorBody, LobbyState, PlayerView, ServerMessage } from '@/types'
import { config } from '@/config'

/**
 * One WebSocket connection to one room.
 *
 * - The server authenticates the socket from the token in the URL and sends a
 *   full snapshot on every (re)connect, so there is nothing to "rejoin".
 * - Snapshots carry a version that only goes up; anything older than what we
 *   have is ignored.
 * - Reconnects forever with exponential backoff and jitter, and immediately
 *   when the browser comes back online or the tab becomes visible again
 *   (`online`, `visibilitychange`, `pageshow`). Mobile browsers kill or freeze
 *   the socket of a backgrounded tab, so on return a socket that has been quiet
 *   for longer than `staleAfterMs` is replaced at once rather than waiting for
 *   the watchdog.
 * - A watchdog closes the socket if the server goes quiet (it pings every
 *   15s), so dead connections are noticed even when the browser doesn't.
 * - A `rejected` message means the room or seat is gone: stop for good.
 */

export type ConnectionStatus = 'connecting' | 'open' | 'reconnecting' | 'rejected' | 'closed'

export interface RoomSnapshot {
  version: number
  lobby: LobbyState
  game: PlayerView | null
}

export interface ConnectionState {
  status: ConnectionStatus
  /** Reconnect attempts since the connection was last open. */
  attempt: number
  /** Why the server rejected us (status `rejected`). */
  error: ErrorBody | null
  playerId: string | null
  snapshot: RoomSnapshot | null
}

export class CommandError extends Error {
  readonly code: string

  constructor(code: string, message: string) {
    super(message)
    this.code = code
  }
}

/** Close code the server uses for "rejected, do not reconnect". */
const CLOSE_REJECTED = 4001

type SocketLike = Pick<WebSocket, 'send' | 'close' | 'readyState'> & {
  onopen: ((ev: Event) => void) | null
  onmessage: ((ev: MessageEvent) => void) | null
  onclose: ((ev: CloseEvent) => void) | null
  onerror: ((ev: Event) => void) | null
}

export interface ConnectionOptions {
  roomId: string
  token: string
  /** Base WebSocket URL; defaults to the current origin. */
  baseUrl?: string
  createSocket?: (url: string) => SocketLike
  /** Close the socket if nothing arrives for this long. */
  silenceTimeoutMs?: number
  /** On returning to the tab, replace an open socket that has been quiet this long. */
  staleAfterMs?: number
  backoffBaseMs?: number
  backoffMaxMs?: number
  commandTimeoutMs?: number
  random?: () => number
}

interface Pending {
  resolve: () => void
  reject: (e: CommandError) => void
  timer: ReturnType<typeof setTimeout>
}

export function defaultWsBase(): string {
  if (config.wsUrl) return config.wsUrl
  const proto = window.location.protocol === 'https:' ? 'wss:' : 'ws:'
  return `${proto}//${window.location.host}`
}

export class RoomConnection {
  readonly roomId: string
  readonly token: string
  private readonly opts: Required<Omit<ConnectionOptions, 'roomId' | 'token' | 'baseUrl'>> & { baseUrl: string }
  private socket: SocketLike | null = null
  private state: ConnectionState = { status: 'connecting', attempt: 0, error: null, playerId: null, snapshot: null }
  private listeners = new Set<() => void>()
  private pending = new Map<number, Pending>()
  private nextId = 1
  /** Highest version seen on the current socket (reset per socket). */
  private version = -1
  private watchdog: ReturnType<typeof setTimeout> | null = null
  private retryTimer: ReturnType<typeof setTimeout> | null = null
  private stopped = false
  /** When the current socket last received anything. */
  private lastMessageAt = 0

  constructor(options: ConnectionOptions) {
    this.roomId = options.roomId
    this.token = options.token
    this.opts = {
      baseUrl: options.baseUrl ?? defaultWsBase(),
      createSocket: options.createSocket ?? ((url) => new WebSocket(url)),
      silenceTimeoutMs: options.silenceTimeoutMs ?? 35_000,
      // The server pings every 15s.
      staleAfterMs: options.staleAfterMs ?? 20_000,
      backoffBaseMs: options.backoffBaseMs ?? 500,
      backoffMaxMs: options.backoffMaxMs ?? 10_000,
      commandTimeoutMs: options.commandTimeoutMs ?? 10_000,
      random: options.random ?? Math.random,
    }
    if (typeof window !== 'undefined') {
      window.addEventListener('online', this.wake)
      window.addEventListener('pageshow', this.wake)
      document.addEventListener('visibilitychange', this.wake)
    }
    this.open()
  }

  // ------------------------------------------------------------- public API

  getState = (): ConnectionState => this.state

  subscribe = (listener: () => void): (() => void) => {
    this.listeners.add(listener)
    return () => this.listeners.delete(listener)
  }

  /** Send a command; resolves when the server accepts it, rejects with its error. */
  send(cmd: Command): Promise<void> {
    if (this.state.status !== 'open' || !this.socket) {
      return Promise.reject(new CommandError('offline', 'Not connected to the server'))
    }
    const id = this.nextId++
    const socket = this.socket
    return new Promise<void>((resolve, reject) => {
      const timer = setTimeout(() => {
        this.pending.delete(id)
        reject(new CommandError('timeout', 'The server did not respond'))
      }, this.opts.commandTimeoutMs)
      this.pending.set(id, { resolve, reject, timer })
      socket.send(JSON.stringify({ t: 'cmd', id, cmd }))
    })
  }

  /** Stop for good (leaving the page or the room). */
  close(): void {
    this.stopped = true
    this.clearTimers()
    if (typeof window !== 'undefined') {
      window.removeEventListener('online', this.wake)
      window.removeEventListener('pageshow', this.wake)
      document.removeEventListener('visibilitychange', this.wake)
    }
    this.failPending('closed', 'Connection closed')
    const socket = this.socket
    this.socket = null
    socket?.close(1000)
    if (this.state.status !== 'rejected') {
      this.update({ status: 'closed' })
    }
  }

  /** Skip the backoff and try again now (replacing any attempt in flight). */
  reconnectNow = (): void => {
    if (this.stopped || this.state.status !== 'reconnecting') return
    if (this.retryTimer) clearTimeout(this.retryTimer)
    this.retryTimer = null
    this.discardSocket()
    this.open()
  }

  // ------------------------------------------------------------- internals

  /** The page is back (visible, online, or restored from the back/forward cache). */
  private wake = (): void => {
    if (this.stopped) return
    if (typeof document !== 'undefined' && document.visibilityState === 'hidden') return
    if (this.state.status === 'reconnecting') {
      this.reconnectNow()
      return
    }
    // A socket that looks open but has missed the server's pings was most
    // likely killed while the tab was in the background: start over now.
    if (this.socket && this.state.status === 'open' && Date.now() - this.lastMessageAt > this.opts.staleAfterMs) {
      this.discardSocket()
      this.failPending('disconnected', 'Connection lost')
      this.update({ status: 'reconnecting', attempt: 1 })
      this.open()
    }
  }

  /** Forget the current socket (its events are ignored from now on) and close it. */
  private discardSocket(): void {
    const socket = this.socket
    if (!socket) return
    this.socket = null
    if (this.watchdog) clearTimeout(this.watchdog)
    this.watchdog = null
    socket.close(4000)
  }

  private update(patch: Partial<ConnectionState>): void {
    this.state = { ...this.state, ...patch }
    this.listeners.forEach((l) => l())
  }

  private open(): void {
    if (this.stopped) return
    const url =
      `${this.opts.baseUrl}/ws?room=${encodeURIComponent(this.roomId)}` + `&token=${encodeURIComponent(this.token)}`
    const socket = this.opts.createSocket(url)
    this.socket = socket
    this.version = -1
    this.lastMessageAt = Date.now()
    // Also covers a connection attempt that never completes.
    this.armWatchdog(socket)

    socket.onopen = () => this.armWatchdog(socket)
    socket.onmessage = (ev) => {
      if (socket !== this.socket) return
      this.lastMessageAt = Date.now()
      this.armWatchdog(socket)
      let msg: ServerMessage
      try {
        msg = JSON.parse(String(ev.data))
      } catch {
        return
      }
      this.handle(socket, msg)
    }
    socket.onerror = () => {
      // onclose follows; nothing to do here.
    }
    socket.onclose = (ev) => {
      if (socket !== this.socket) return
      this.socket = null
      this.clearTimers()
      this.failPending('disconnected', 'Connection lost')
      if (this.stopped) return
      if (ev.code === CLOSE_REJECTED || this.state.status === 'rejected') {
        this.stopped = true
        this.update({ status: 'rejected' })
        return
      }
      this.scheduleReconnect()
    }
  }

  private handle(socket: SocketLike, msg: ServerMessage): void {
    switch (msg.t) {
      case 'welcome':
        this.update({ status: 'open', attempt: 0, error: null, playerId: msg.playerId })
        break
      case 'snapshot':
        if (msg.version > this.version) {
          this.version = msg.version
          this.update({ snapshot: { version: msg.version, lobby: msg.lobby, game: msg.game } })
        }
        break
      case 'ack': {
        const p = this.pending.get(msg.id)
        if (!p) break
        this.pending.delete(msg.id)
        clearTimeout(p.timer)
        if (msg.ok) p.resolve()
        else p.reject(new CommandError(msg.error?.code ?? 'error', msg.error?.message ?? 'Command failed'))
        break
      }
      case 'ping':
        socket.send(JSON.stringify({ t: 'pong' }))
        break
      case 'rejected':
        this.stopped = true
        this.failPending(msg.error.code, msg.error.message)
        this.update({ status: 'rejected', error: msg.error })
        socket.close(1000)
        break
    }
  }

  private scheduleReconnect(): void {
    const attempt = this.state.attempt + 1
    const exp = Math.min(this.opts.backoffMaxMs, this.opts.backoffBaseMs * 2 ** (attempt - 1))
    const delay = exp * (0.5 + this.opts.random() * 0.5)
    this.update({ status: 'reconnecting', attempt })
    this.retryTimer = setTimeout(() => {
      this.retryTimer = null
      this.open()
    }, delay)
  }

  private armWatchdog(socket: SocketLike): void {
    if (this.watchdog) clearTimeout(this.watchdog)
    this.watchdog = setTimeout(() => {
      // Silent for too long: assume the connection is dead and start over.
      if (socket !== this.socket) return
      this.socket = null
      socket.close(4000)
      this.failPending('disconnected', 'Connection lost')
      this.scheduleReconnect()
    }, this.opts.silenceTimeoutMs)
  }

  private clearTimers(): void {
    if (this.watchdog) clearTimeout(this.watchdog)
    if (this.retryTimer) clearTimeout(this.retryTimer)
    this.watchdog = null
    this.retryTimer = null
  }

  private failPending(code: string, message: string): void {
    for (const p of this.pending.values()) {
      clearTimeout(p.timer)
      p.reject(new CommandError(code, message))
    }
    this.pending.clear()
  }
}
