import { beforeEach, describe, expect, it, vi } from 'vitest'
import { flushPromises } from '@vue/test-utils'
import { invoke } from '@tauri-apps/api/core'
import { listen } from '@tauri-apps/api/event'
import { useIdentityStore } from './identity.js'
import { useSettingsStore } from './settings.js'

const people = [{ id: 'paul', title: 'Paul' }, { id: 'colleague', title: 'Example Colleague' }, { id: 'client', title: 'A client' }]
describe('Graph identity', () => {
  beforeEach(() => {
    localStorage.clear()
    vi.mocked(invoke).mockReset().mockResolvedValue({ people, companies: [], colleagueIds: ['paul', 'colleague'] })
    vi.mocked(listen).mockReset().mockImplementation(async () => vi.fn())
  })

  it('changes You locally while keeping the same shared people and colleagues', async () => {
    const identity = useIdentityStore()
    const settings = useSettingsStore()
    await identity.refresh()
    settings.set('businessGraphSelfPersonId', 'paul')
    expect(identity.sortPeople().map(person => person.id)).toEqual(['paul', 'colleague', 'client'])
    expect(identity.hint(people[1])).toBe('Colleague')
    settings.set('businessGraphSelfPersonId', 'colleague')
    expect(identity.sortPeople().map(person => person.id)).toEqual(['colleague', 'paul', 'client'])
    expect(identity.hint(people[1])).toBe('You')
    expect(identity.people).toEqual(people)
    expect(invoke).toHaveBeenCalledTimes(1)
  })

  it('ignores a late response from an older refresh', async () => {
    let resolveOld
    vi.mocked(invoke).mockImplementationOnce(() => new Promise(resolve => { resolveOld = resolve }))
    const identity = useIdentityStore()
    const old = identity.refresh()
    await identity.refresh()
    resolveOld({ people: [], companies: [] })
    await old
    expect(identity.people).toEqual(people)
  })

  it('releases subscriptions that finish after the last consumer closes', async () => {
    const pending = []
    vi.mocked(listen).mockImplementation(() => new Promise(resolve => { pending.push(resolve) }))
    const release = useIdentityStore().retain()
    release()
    const stops = pending.map(resolve => { const stop = vi.fn(); resolve(stop); return stop })
    await flushPromises()
    expect(stops).toHaveLength(2)
    stops.forEach(stop => expect(stop).toHaveBeenCalledOnce())
    expect(invoke).not.toHaveBeenCalled()
  })

  it('waits for a newer sync refresh before a saving form can read the snapshot', async () => {
    const replies = []
    vi.mocked(invoke).mockImplementation(() => new Promise(resolve => replies.push(resolve)))
    const identity = useIdentityStore()
    let finished = false
    const first = identity.refresh().then(() => { finished = true })
    const second = identity.refresh()
    replies[0]({ people: [] })
    await flushPromises()
    expect(finished).toBe(false)
    replies[1]({ people })
    await Promise.all([first, second])
    expect(identity.people).toEqual(people)
  })
})
