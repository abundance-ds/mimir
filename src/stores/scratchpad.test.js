import { beforeEach, describe, expect, it, vi } from 'vitest'
import { flushPromises } from '@vue/test-utils'
import { listen } from '@tauri-apps/api/event'
import { scratchpadSnapshot, saveScratchpad } from '../services/scratchpad.js'
import { useScratchpadStore } from './scratchpad.js'

vi.mock('../services/scratchpad.js', () => ({ scratchpadSnapshot: vi.fn(), saveScratchpad: vi.fn() }))
const a = '/A/.mimir/scratchpad.md'
const b = '/B/.mimir/scratchpad.md'
const snapshot = (path, content) => ({ path, content, history: [{ time: 1, content }] })
beforeEach(() => vi.resetAllMocks())

describe('project Scratchpad native state', () => {
  it('listens without an implicit document and refreshes only the notified path', async () => {
    let changed
    const stop = vi.fn()
    listen.mockImplementation(async (_name, callback) => { changed = callback; return stop })
    scratchpadSnapshot.mockResolvedValue(snapshot(a, 'Agent text'))
    const store = useScratchpadStore()
    store.apply(snapshot(b, 'B text'))
    const dispose = await store.listenForChanges()
    expect(scratchpadSnapshot).not.toHaveBeenCalled()
    changed({ payload: { path: a, external: true, content: 'Not authoritative' } })
    await flushPromises()
    expect(scratchpadSnapshot).toHaveBeenCalledWith(a)
    expect(store.get(a)).toMatchObject({ content: 'Agent text', externalChange: 1 })
    expect(store.get(b)).toMatchObject({ content: 'B text', externalChange: 0 })
    dispose()
    expect(stop).toHaveBeenCalledOnce()
  })

  it('refreshes another window\'s save without treating it as an agent reveal', async () => {
    let changed
    listen.mockImplementation(async (_name, callback) => { changed = callback; return vi.fn() })
    scratchpadSnapshot.mockResolvedValue(snapshot(a, 'Saved in another window'))
    const store = useScratchpadStore()
    const stop = await store.listenForChanges()
    changed({ payload: { path: a, external: false } })
    await flushPromises()
    expect(store.get(a)).toMatchObject({ content: 'Saved in another window', externalChange: 0 })
    stop()
  })

  it('keeps native errors attached to their document', async () => {
    let changed
    listen.mockImplementation(async (_name, callback) => { changed = callback; return vi.fn() })
    const store = useScratchpadStore()
    const stop = await store.listenForChanges()
    changed({ payload: { path: a, error: 'Unreadable file' } })
    expect(store.get(a).error).toBe('Unreadable file')
    expect(store.get(b).error).toBe('')
    stop()
  })

  it('serializes one document without blocking another project', async () => {
    let finishRead
    scratchpadSnapshot.mockImplementationOnce(() => new Promise(resolve => { finishRead = resolve }))
    saveScratchpad.mockImplementation(async (path, content) => snapshot(path, content))
    const store = useScratchpadStore()
    const reading = store.refresh(a)
    const saving = store.save(a, 'New A', 'Old A')
    await store.save(b, 'New B', '')
    expect(saveScratchpad).toHaveBeenCalledTimes(1)
    expect(store.get(b).content).toBe('New B')
    finishRead(snapshot(a, 'Old A'))
    await Promise.all([reading, saving])
    expect(store.get(a).content).toBe('New A')
  })

  it('refreshes the failed save target and permits a retry', async () => {
    saveScratchpad.mockRejectedValueOnce(new Error('Text changed')).mockResolvedValueOnce(snapshot(a, 'Human text'))
    scratchpadSnapshot.mockResolvedValueOnce(snapshot(a, 'Agent text'))
    const store = useScratchpadStore()
    await expect(store.save(a, 'Human text', 'Old text')).rejects.toThrow('Text changed')
    expect(store.get(a)).toMatchObject({ content: 'Agent text', error: 'Error: Text changed' })
    await store.save(a, 'Human text', 'Agent text')
    expect(store.get(a)).toMatchObject({ content: 'Human text', error: '' })
  })

  it('rejects unbound reads and writes', async () => {
    const store = useScratchpadStore()
    await expect(store.refresh()).rejects.toThrow('path is required')
    await expect(store.save('', 'Text', '')).rejects.toThrow('path is required')
    expect(saveScratchpad).not.toHaveBeenCalled()
  })
})
