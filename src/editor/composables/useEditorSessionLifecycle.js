import { computed, watch } from 'vue'
import { useProjectHomeStore } from '../../stores/projectHome.js'
import { loadSession, saveSession } from '../../services/session.js'
import { resolveScratchpad } from '../../services/scratchpad.js'
import { scratchpadWorkspace } from '../../shared/scratchpad.js'
import { createSessionPersist, createSessionSnapshot } from '../sessionPersist.js'
import { loadSessionEntries, normalizeSessionEntries } from '../sessionRestore.js'
import { graphSource } from '../../services/businessGraph.js'
import { graphDocumentState, isGraphSourceCandidate, restoredGraphState } from '../../stores/graphDocuments.js'
import { loadReview, reviewKey, flushReviews, moveReview } from '../reviewPersistence.js'

export function useEditorSessionLifecycle({
  fileManager,
  openFiles,
  activeFileIndex,
  readFile,
  getZoomLevel,
  setZoomLevel,
  flushEditorContent,
  onError,
}) {
  const home = useProjectHomeStore()
  const homeDrafts = computed(() => home.drafts)
  const recentFiles = computed(() => fileManager.recentFiles)
  const zoomLevel = computed(() => getZoomLevel())
  let persist = null
  let disposed = false
  let hydrationPromise = Promise.resolve(false)
  const stopReviewPaths = watch(() => openFiles.value.map(file => [file.reviewSession, reviewKey(file)]), entries => {
    for (const [review, key] of entries) {
      if (review && key && (review.key !== key || review.previousKey)) void moveReview(review, key).catch(onError)
    }
  }, { flush: 'sync' })

  function beginMount() {
    disposed = false
  }

  async function hydrate() {
    hydrationPromise = fileManager.hydrateSession(async () => {
      const session = await loadSession()
      home.restore(session?.homeDrafts)
      if (session?.recentFiles?.length) fileManager.setRecentFiles(session.recentFiles)
      if (session?.openFiles?.length) await restoreSession(session)
      if (!fileManager.hasOpenFiles) fileManager.newFile()
    })
    try {
      return await hydrationPromise
    } catch (error) {
      onError(error)
      if (!fileManager.hasOpenFiles) fileManager.newFile()
      hydrationPromise = Promise.resolve(false)
      return false
    }
  }

  async function restoreSession(session) {
    const restored = normalizeSessionEntries(
      session.openFiles,
      session.activeFileIndex,
    )
    const entriesByPath = new Map(restored.entries.filter(entry => entry.path).map(entry => [entry.path, entry]))
    const graphSources = new Map()
    const scratchpadPaths = new Map()
    const snapshots = new Map()
    async function readEntry(path) {
      const entry = entriesByPath.get(path)
      if (entry.graph || isGraphSourceCandidate(path)) {
        const source = await graphSource(path)
        graphSources.set(path, source || null)
        if (source) return source.content
        // A known Graph source can be unmounted during bootstrap. Keep its
        // identity until the Graph mount refreshes it; never use a generic save.
        if (entry.graph) return entry.content || ''
      }
      if (scratchpadWorkspace(path) && window.__TAURI_INTERNALS__) {
        const canonical = await resolveScratchpad(path)
        if (canonical) scratchpadPaths.set(path, canonical)
      }
      const snapshot = {}
      snapshots.set(path, snapshot)
      return readFile(scratchpadPaths.get(path) || path, snapshot)
    }

    function restoreFile({ entry, content, error }, position) {
      if (entry.path) {
        if (!error) {
          const source = graphSources.get(entry.path)
          const graph = entry.dirty && entry.graph
            ? { ...restoredGraphState(entry.graph), unavailable: !source }
            : source ? graphDocumentState(source)
              : entry.graph ? { ...restoredGraphState(entry.graph), unavailable: true } : null
          if (entry.dirty && source && !entry.graph) graph.sourceRevision = ''
          const scratchpad = scratchpadPaths.get(entry.path)
          return fileManager.restorePath({
            path: scratchpad || entry.path,
            meta: scratchpad ? { scratchpad: true } : null,
            scratchpadBase: entry.scratchpadBase,
            diskStamp: snapshots.get(entry.path)?.diskStamp,
            content: entry.dirty ? entry.content : content,
            savedContent: entry.graph && !source ? null : content,
            dirty: entry.dirty,
            workspacePath: entry.workspacePath,
            graph,
            kind: source && !source.node && !entry.dirty ? 'text' : entry.kind || 'text',
          }, position)
        } else if (entry.graph) {
          return fileManager.restorePath({
            ...entry, content: entry.content || '',
            graph: { ...entry.graph, unavailable: true },
          }, position)
        } else if (entry.dirty) {
          return fileManager.restoreDraft({ content: entry.content }, position)
        }
      } else {
        return fileManager.restoreDraft(entry, position)
      }
    }
    async function restoreReview(file) {
      if (!file) return
      try {
        const review = await loadReview(reviewKey(file))
        if (review && !review.completed && !file.reviewSession) file.reviewSession = review
      } catch (error) { onError(error) }
    }

    if (session.zoomLevel) setZoomLevel(session.zoomLevel)
    const [selected] = await loadSessionEntries(restored.activeEntry ? [restored.activeEntry] : [], readEntry)
    const active = selected && restoreFile(selected, fileManager.hasOpenFiles ? 0 : undefined)
    const selectedFile = fileManager.openFiles.find(file => file.id === active?.id)
    const firstReview = restoreReview(selectedFile)
    // Only the selected tab is published before this await. A user can edit,
    // close, or replace it while the other disk reads are pending.
    const originalContent = selectedFile?.content
    const remaining = restored.entries.filter(entry => entry !== restored.activeEntry)
    const loaded = await loadSessionEntries(remaining, readEntry)
    const sessionEdited = fileManager.openFiles.length !== (active ? 1 : 0)
      || selectedFile?.content !== originalContent || fileManager.currentFile?.id !== active?.id
    let position = 0
    let cursor = 0
    for (const entry of restored.entries) {
      const file = entry === restored.activeEntry ? active : restoreFile(loaded[cursor++], position)
      if (file) {
        const index = fileManager.openFiles.findIndex(item => item.id === file.id)
        if (index >= 0) position = index + 1
      }
    }
    if (!active && !sessionEdited && position) fileManager.setActiveTab(position - 1)
    startPersistence()
    await Promise.all([firstReview, ...fileManager.openFiles.filter(file => file.id !== active?.id).map(restoreReview)])
    if (restored.changed || sessionEdited) {
      try {
        if (persist) await persist.flush(snapshot())
        else await saveSession(snapshot())
      } catch (error) {
        console.error('[session] could not persist restored session', error)
      }
    }
  }

  function startPersistence() {
    if (disposed || persist) return
    persist = createSessionPersist({
      openFiles,
      homeDrafts,
      recentFiles,
      activeFileIndex,
      zoomLevel,
    }, saveSession)
  }

  function snapshot(discardedFiles = []) {
    return createSessionSnapshot({
      openFiles,
      homeDrafts,
      recentFiles,
      activeFileIndex,
      zoomLevel,
    }, { discardedFiles })
  }

  async function flush(discardedFiles = []) {
    await hydrationPromise
    await flushReviews()
    const value = snapshot(discardedFiles)
    if (persist) {
      await persist.flush(value)
      return
    }
    await saveSession(value)
  }

  function beforeUnload() {
    flushEditorContent({ bridge: 'flush' })
    void flushReviews().catch(onError)
    if (persist) void persist.flush(snapshot()).catch(onError)
  }

  function awaitReady() {
    return hydrationPromise
  }

  function dispose() {
    disposed = true
    stopReviewPaths()
    if (!persist) return
    const stop = persist
    persist = null
    void Promise.resolve(stop()).catch(onError)
  }

  return {
    awaitReady,
    beforeUnload,
    beginMount,
    dispose,
    flush,
    hydrate,
    startPersistence,
  }
}
