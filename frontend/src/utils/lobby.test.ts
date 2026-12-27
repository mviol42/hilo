import { describe, expect, it } from 'vitest'
import { startCheck } from './lobby'
import { lobby } from '@/tests/fakeSocket'
import type { Player } from '@/types'

const p = (id: string, isReady: boolean, connected: boolean): Player => ({
  id,
  name: id,
  isLeader: id === 'me',
  isReady,
  connected,
})

describe('startCheck', () => {
  it('needs a second player', () => {
    expect(startCheck(lobby({ players: [p('me', true, true)] }))).toMatchObject({ canStart: false, reason: expect.stringMatching(/2 players/) })
  })

  it('waits for players to be ready', () => {
    const r = startCheck(lobby({ players: [p('me', true, true), p('bob', false, true)] }))
    expect(r).toMatchObject({ canStart: false, reason: expect.stringMatching(/ready/) })
  })

  it('names offline players who are holding things up', () => {
    const r = startCheck(lobby({ players: [p('me', true, true), p('bob', true, true), p('away', false, false)] }))
    expect(r.canStart).toBe(false)
    expect(r.reason).toMatch(/away \(offline\)\. Remove them/)
  })

  it('deals in offline players who are ready', () => {
    expect(startCheck(lobby({ players: [p('me', true, true), p('away', true, false)] })).canStart).toBe(true)
  })
})
