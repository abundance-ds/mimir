import { describe, expect, it } from 'vitest'
import { daySessions } from './trackerJournal.js'

describe('Day journal', () => {
  it('clips to the day and groups consecutive work by project across applications', () => {
    const rows = daySessions([
      { id: 1, startMs: 0, endMs: 3000, activity: 'Work', projectKey: 'a', appName: 'Mimir' },
      { id: 2, startMs: 3000, endMs: 4000, activity: 'Work', projectKey: 'a', domain: 'example.com' },
      { id: 3, startMs: 4000, endMs: 16000, activity: 'Work', projectKey: 'b' },
    ], { startMs: 1000, endMs: 10000 })
    expect(rows).toHaveLength(2)
    expect(rows[0]).toMatchObject({ startMs: 1000, seconds: 3, blockIds: [1, 2], projectKey: 'a' })
    expect([...rows[0].apps]).toEqual(['Mimir', 'example.com'])
    expect(rows[1]).toMatchObject({ endMs: 10000, seconds: 6, blockIds: [3] })
  })

  it('does not bridge a break, a recording gap or pending time', () => {
    const blocks = ['Work', 'Break', 'Work', 'Work', 'UNKNOWN'].map((activity, id) => {
      const startMs = (id + (id >= 3 ? 1 : 0)) * 1000
      return { activity, id, startMs, endMs: startMs + 1000 }
    })
    const rows = daySessions(blocks, { startMs: 0, endMs: 6000 })
    expect(rows.map(row => row.activity)).toEqual(['Work', 'Break', 'Work', 'Work', 'UNKNOWN'])
    expect(rows[0].projectKey).toBe('')
    expect(rows[4].projectKey).toBeNull()
  })
})
