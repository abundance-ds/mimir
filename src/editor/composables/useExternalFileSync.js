export function useExternalFileSync({
  fileManager,
  readFile,
  ignorePath = () => false,
  onReloaded = () => {},
  onError = error => console.error('[external-file-sync]', error),
}) {
  const unlisteners = []
  const pendingReads = new WeakMap()
  let startPromise = null
  let disposed = false
  let workspaceGeneration = 0

  function start() {
    if (startPromise) return startPromise
    startPromise = bindNativeEvents()
    return startPromise
  }

  async function bindNativeEvents() {
    if (!hasTauriRuntime() || disposed) return false
    try {
      const { listen } = await import('@tauri-apps/api/event')
      const registrations = await Promise.all([
        listen('mimir://file-updated', event => {
          applyEventContent(event.payload)
        }),
        listen('mimir://workspace-files-changed', event => {
          void refreshChangedPaths(event.payload).catch(onError)
        }),
      ])
      if (disposed) {
        registrations.forEach(stop => stop())
        return false
      }
      unlisteners.push(...registrations)
      return true
    } catch (error) {
      onError(error)
      return false
    }
  }

  function applyEventContent(payload = {}) {
    const path = String(payload.path || '')
    if (!path || ignorePath(path) || typeof payload.content !== 'string') return false
    const graphFile = fileManager.openFiles.find(file => normalizePath(file.path) === normalizePath(path) && file.graph)
    if (graphFile) {
      void refreshGraphFile(graphFile).catch(onError)
      return false
    }
    const file = findOpenTextFile(path)
    if (!file) return false
    pendingReads.delete(file)
    return applyCleanContent(file, path, payload.content)
  }

  async function refreshChangedPaths(payload = {}) {
    const changed = new Set(
      (Array.isArray(payload.paths) ? payload.paths : [])
        .map(normalizePath)
        .filter(Boolean),
    )
    if (!changed.size || disposed) return []

    const refreshes = []
    for (const file of fileManager.openFiles) {
      if (ignorePath(file.path)) continue
      if (!changed.has(normalizePath(file.path))) continue
      if (file.graph) {
        refreshes.push(refreshGraphFile(file).catch(error => { onError(error); return false }))
        continue
      }
      if (file.kind !== 'text') {
        file.previewRevision = (file.previewRevision || 0) + 1
        continue
      }
      if (!isCleanTextFile(file)) continue
      file.diskStamp = null
      refreshes.push(refreshTextFile(file))
    }
    return Promise.all(refreshes)
  }

  async function refreshWorkspace(workspace) {
    const generation = ++workspaceGeneration
    if (!workspace || disposed) return
    const active = fileManager.currentFile
    const files = fileManager.openFiles.filter(file => file !== active && file.workspacePath === workspace)
    if (active?.workspacePath === workspace) files.unshift(active)
    const stillCurrent = () => !disposed && generation === workspaceGeneration && fileManager.workspaceScope === workspace
    for (const file of files) {
      if (!stillCurrent()) return
      if (file.workspacePath !== workspace || !fileManager.openFiles.includes(file)
        || ignorePath(file.path) || !isCleanTextFile(file)) continue
      await refreshTextFile(file, stillCurrent)
    }
  }

  async function refreshTextFile(file, workspaceCurrent = null) {
    const path = file.path
    const request = Symbol()
    pendingReads.set(file, request)
    const saved = file.savedContent
    const stamp = file.diskStamp
    const snapshot = {}
    try {
      const content = await readFile(path, snapshot, workspaceCurrent ? stamp : null)
      if (content == null || (workspaceCurrent && !workspaceCurrent())
        || file.savedContent !== saved || file.diskStamp !== stamp) return false
      return applyCleanContent(file, path, content, request, snapshot.diskStamp, Boolean(workspaceCurrent))
    } catch (error) {
      onError(error)
      return false
    }
  }

  async function refreshGraphFile(file) {
    if (disposed || !fileManager.refreshGraphDocument) return false
    const changed = await fileManager.refreshGraphDocument(file)
    if (changed && !disposed) onReloaded(file)
    return Boolean(changed)
  }

  function applyCleanContent(file, path, content, request = null, stamp = null, workspaceReturn = false) {
    const key = normalizePath(path)
    if (
      disposed
      || (request !== null && pendingReads.get(file) !== request)
      || !fileManager.openFiles.includes(file)
      || normalizePath(file.path) !== key
      || !isCleanTextFile(file)
    ) {
      return false
    }
    const changed = fileManager.replaceCleanContent(file, content)
    file.diskStamp = stamp ?? null
    if (changed) onReloaded(file, workspaceReturn)
    return changed
  }

  function findOpenTextFile(path) {
    const key = normalizePath(path)
    return fileManager.openFiles.find(file => (
      normalizePath(file.path) === key && isCleanTextFile(file)
    )) || null
  }

  function dispose() {
    disposed = true
    unlisteners.splice(0).forEach(stop => stop())
  }

  return {
    applyEventContent,
    dispose,
    refreshChangedPaths,
    refreshWorkspace,
    start,
  }
}

function isCleanTextFile(file) {
  return Boolean(file?.path) && file.kind === 'text' && !file.graph && !file.dirty && file.saveState !== 'saving'
}

function normalizePath(path) {
  return String(path || '').replaceAll('\\', '/').replace(/\/+$/, '')
}

function hasTauriRuntime() {
  return typeof window !== 'undefined' && Boolean(window.__TAURI_INTERNALS__)
}
