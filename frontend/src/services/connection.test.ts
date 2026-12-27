import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { CommandError, RoomConnection } from './connection'
import type { ConnectionOptions } from './connection'
import { FakeSocket, lobby } from '@/tests/fakeSocket'

describe('RoomConnection', () => {
  let sockets: FakeSocket[]
  let conn: RoomConnection

  const create = (opts: Partial<ConnectionOptions> = {}) => {
    conn = new RoomConnection({
      roomId: 'room-1',
      token: 'tok en',
      baseUrl: 'ws://server',
      createSocket: (url) => {
        const s = new FakeSocket(url)
        sockets.push(s)
        return s
      },
      random: () => 0, // backoff delay = base * 2^(n-1) * 0.5
      backoffBaseMs: 1000,
      backoffMaxMs: 8000,
      silenceTimeoutMs: 35_000,
      ...opts,
    })
    return conn
  }

  const latest = () => sockets[sockets.length - 1]

  const welcome = (s = latest()) => {
    s.open()
    s.receive({ t: 'welcome', roomId: 'room-1', playerId: 'me' })
  }

  beforeEach(() => {
    vi.useFakeTimers()
    sockets = []
  })

  afterEach(() => {
    conn?.close()
    vi.useRealTimers()
  })

  it('authenticates with the room and token in the URL', () => {
    create()
    expect(latest().url).toBe('ws://server/ws?room=room-1&token=tok%20en')
    expect(conn.getState().status).toBe('connecting')
    welcome()
    expect(conn.getState()).toMatchObject({ status: 'open', playerId: 'me', attempt: 0 })
  })

  it('ignores snapshots older than the newest one', () => {
    create()
    welcome()
    latest().receive({ t: 'snapshot', version: 3, lobby: lobby(), game: null })
    latest().receive({ t: 'snapshot', version: 2, lobby: lobby({ leaderId: 'old' }), game: null })
    expect(conn.getState().snapshot?.version).toBe(3)
    latest().receive({ t: 'snapshot', version: 4, lobby: lobby({ leaderId: 'bob' }), game: null })
    expect(conn.getState().snapshot?.lobby.leaderId).toBe('bob')
  })

  it('takes the first snapshot of a new socket even if its version is lower', () => {
    // e.g. the server restarted from a slightly older database snapshot.
    create()
    welcome()
    latest().receive({ t: 'snapshot', version: 9, lobby: lobby(), game: null })
    latest().drop()
    vi.advanceTimersByTime(500)
    welcome()
    latest().receive({ t: 'snapshot', version: 7, lobby: lobby({ leaderId: 'bob' }), game: null })
    expect(conn.getState().snapshot).toMatchObject({ version: 7 })
  })

  it('notifies subscribers on every change', () => {
    create()
    const listener = vi.fn()
    const unsubscribe = conn.subscribe(listener)
    welcome()
    expect(listener).toHaveBeenCalled()
    unsubscribe()
    listener.mockClear()
    latest().receive({ t: 'snapshot', version: 1, lobby: lobby(), game: null })
    expect(listener).not.toHaveBeenCalled()
  })

  it('resolves and rejects commands from their acks', async () => {
    create()
    welcome()
    const ok = conn.send({ type: 'setReady', ready: true })
    expect(latest().lastCommand()).toEqual({ t: 'cmd', id: 1, cmd: { type: 'setReady', ready: true } })
    latest().ackLast()
    await expect(ok).resolves.toBeUndefined()

    const bad = conn.send({ type: 'play', cardIds: [1] })
    latest().ackLast(false, { code: 'not_your_turn', message: "It's not your turn" })
    await expect(bad).rejects.toMatchObject({ code: 'not_your_turn', message: "It's not your turn" })
  })

  it('refuses commands while offline and fails pending ones on disconnect', async () => {
    create()
    await expect(conn.send({ type: 'leave' })).rejects.toBeInstanceOf(CommandError)
    welcome()
    const pending = conn.send({ type: 'leave' })
    latest().drop()
    await expect(pending).rejects.toMatchObject({ code: 'disconnected' })
  })

  it('times out commands the server never answers', async () => {
    create({ commandTimeoutMs: 1000 })
    welcome()
    const p = conn.send({ type: 'leave' })
    vi.advanceTimersByTime(1001)
    await expect(p).rejects.toMatchObject({ code: 'timeout' })
  })

  it('answers pings', () => {
    create()
    welcome()
    latest().receive({ t: 'ping' })
    expect(latest().sent).toContainEqual({ t: 'pong' })
  })

  it('reconnects forever with capped exponential backoff', () => {
    create()
    welcome()
    latest().drop()
    expect(conn.getState()).toMatchObject({ status: 'reconnecting', attempt: 1 })

    const delays = [500, 1000, 2000, 4000, 4000, 4000]
    for (const [i, delay] of delays.entries()) {
      const before = sockets.length
      vi.advanceTimersByTime(delay - 1)
      expect(sockets.length).toBe(before)
      vi.advanceTimersByTime(1)
      expect(sockets.length).toBe(before + 1)
      latest().drop()
      expect(conn.getState().attempt).toBe(i + 2)
    }

    vi.advanceTimersByTime(4000)
    welcome()
    expect(conn.getState()).toMatchObject({ status: 'open', attempt: 0 })
  })

  it('reconnects immediately on request', () => {
    create()
    welcome()
    latest().drop()
    const before = sockets.length
    conn.reconnectNow()
    expect(sockets.length).toBe(before + 1)
  })

  it('stops for good when rejected', () => {
    create()
    latest().open()
    latest().receive({ t: 'rejected', error: { code: 'not_in_room', message: 'nope' } })
    latest().drop(4001)
    expect(conn.getState()).toMatchObject({ status: 'rejected', error: { code: 'not_in_room' } })
    vi.advanceTimersByTime(60_000)
    expect(sockets.length).toBe(1)
  })

  it('treats close code 4001 as a rejection', () => {
    create()
    latest().drop(4001)
    expect(conn.getState().status).toBe('rejected')
    vi.advanceTimersByTime(60_000)
    expect(sockets.length).toBe(1)
  })

  it('drops a silent connection and reconnects', () => {
    create({ silenceTimeoutMs: 10_000 })
    welcome()
    vi.advanceTimersByTime(9_000)
    latest().receive({ t: 'ping' }) // activity resets the watchdog
    vi.advanceTimersByTime(9_000)
    expect(sockets.length).toBe(1)
    vi.advanceTimersByTime(1_001)
    expect(sockets[0].closedWith).toBe(4000)
    expect(conn.getState().status).toBe('reconnecting')
    vi.advanceTimersByTime(500)
    expect(sockets.length).toBe(2)
  })

  describe('coming back to the tab', () => {
    let visibility: DocumentVisibilityState
    const show = (event = 'visibilitychange') => {
      visibility = 'visible'
      if (event === 'visibilitychange') document.dispatchEvent(new Event(event))
      else window.dispatchEvent(new Event(event))
    }

    beforeEach(() => {
      visibility = 'visible'
      Object.defineProperty(document, 'visibilityState', { configurable: true, get: () => visibility })
    })

    afterEach(() => {
      delete (document as { visibilityState?: unknown }).visibilityState
    })

    it.each(['visibilitychange', 'pageshow', 'online'])('skips the backoff on %s', (event) => {
      create({ backoffBaseMs: 8000 })
      welcome()
      visibility = 'hidden'
      latest().drop()
      document.dispatchEvent(new Event('visibilitychange')) // still hidden: nothing
      expect(sockets.length).toBe(1)
      show(event)
      expect(sockets.length).toBe(2)
      welcome()
      expect(conn.getState()).toMatchObject({ status: 'open', attempt: 0 })
    })

    it('replaces a socket that went quiet while the tab was hidden', () => {
      create({ staleAfterMs: 20_000, silenceTimeoutMs: 35_000 })
      welcome()
      visibility = 'hidden'
      // Timers are frozen in a background tab; only the clock moves.
      vi.setSystemTime(Date.now() + 25_000)
      show()
      expect(sockets[0].closedWith).toBe(4000)
      expect(sockets.length).toBe(2)
      expect(conn.getState().status).toBe('reconnecting')
      welcome()
      expect(conn.getState().status).toBe('open')
      // Events from the old socket are ignored.
      sockets[0].drop()
      expect(conn.getState().status).toBe('open')
    })

    it('keeps a socket that is still live', () => {
      create({ staleAfterMs: 20_000 })
      welcome()
      vi.advanceTimersByTime(10_000)
      show()
      expect(sockets.length).toBe(1)
      expect(conn.getState().status).toBe('open')
    })

    it('does not leave a duplicate socket when an attempt is already in flight', () => {
      create({ backoffBaseMs: 1000 })
      welcome()
      latest().drop()
      vi.advanceTimersByTime(500) // retry starts, never completes
      expect(sockets.length).toBe(2)
      conn.reconnectNow()
      expect(sockets.length).toBe(3)
      expect(sockets[1].closedWith).toBe(4000)
    })
  })

  it('gives up on a connection attempt that never completes', () => {
    create({ silenceTimeoutMs: 10_000 })
    vi.advanceTimersByTime(10_001)
    expect(sockets[0].closedWith).toBe(4000)
    expect(conn.getState().status).toBe('reconnecting')
    vi.advanceTimersByTime(500)
    expect(sockets.length).toBe(2)
  })

  it('never reconnects after close()', () => {
    create()
    welcome()
    conn.close()
    expect(conn.getState().status).toBe('closed')
    latest().drop()
    vi.advanceTimersByTime(60_000)
    expect(sockets.length).toBe(1)
  })
})
