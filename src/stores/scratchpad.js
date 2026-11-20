import { defineStore } from 'pinia'
import { reactive } from 'vue'
import { scratchpadSnapshot, saveScratchpad, prepareScratchpad } from '../services/scratchpad.js'
import { scratchpadPath, scratchpadWorkspace } from '../shared/scratchpad.js'

export const useScratchpadStore = defineStore('scratchpad', () => {
  const entries = reactive({})
  // Cache native path resolution, including symlinked project folder names.
  // This is not a second workspace identity or a persisted registry.
  const workspaces = reactive({})
  const preparations = new Map()
  const requests = new Map()

  function pathFor(workspace) { return workspaces[workspace] || scratchpadPath(workspace) }

  function prepare(workspace) {
    if (preparations.has(workspace)) return preparations.get(workspace)
    const request = Promise.resolve(prepareScratchpad(workspace)).then(path => {
      if (path) workspaces[workspace] = path
      return path
    }).finally(() => preparations.delete(workspace))
    preparations.set(workspace, request)
    return request
  }

  function get(path) {
    if (!path) return null
    return entries[path] ||= { path, workspace: scratchpadWorkspace(path), content: '', history: [], loaded: false, error: '', version: 0, externalChange: 0 }
  }

  function apply(snapshot, { external = false } = {}) {
    if (!snapshot?.path) return
    const entry = get(snapshot.path)
    Object.assign(entry, snapshot, { loaded: true, error: '', version: entry.version + 1 })
    if (external) entry.externalChange++
    return entry
  }

  function enqueue(path, action) {
    if (!path) return Promise.reject(new Error('A project Scratchpad path is required.'))
    const request = (requests.get(path) || Promise.resolve()).catch(() => {}).then(action)
    requests.set(path, request)
    void request.finally(() => { if (requests.get(path) === request) requests.delete(path) }).catch(() => {})
    return request
  }

  function refresh(path, options) {
    return enqueue(path, async () => {
      try {
        const snapshot = await scratchpadSnapshot(path)
        apply(snapshot, options)
        return snapshot
      } catch (cause) { get(path).error = String(cause); throw cause }
    })
  }

  function save(path, text, expected) {
    return enqueue(path, async () => {
      try {
        const snapshot = await saveScratchpad(path, text, expected)
        apply(snapshot)
        return snapshot
      } catch (cause) {
        // Refresh inside this path's queue. No other save can interleave with
        // conflict recovery, and another project's queue remains independent.
        try { apply(await scratchpadSnapshot(path)) } catch { /* Retain the known baseline. */ }
        get(path).error = String(cause)
        throw cause
      }
    })
  }

  async function listenForChanges() {
    const { listen } = await import('@tauri-apps/api/event')
    return listen('mimir://scratchpad-changed', ({ payload }) => {
      if (!payload?.path) return
      if (payload.error) { get(payload.path).error = payload.error; return }
      void refresh(payload.path, { external: payload.external === true }).catch(() => {})
    })
  }

  return { entries, workspaces, pathFor, prepare, get, apply, refresh, save, listenForChanges }
})
