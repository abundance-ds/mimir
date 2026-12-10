import { computed, ref, shallowRef } from 'vue'
import { defineStore } from 'pinia'
import * as fileIndexApi from '../services/fileIndex.js'
import {
  beginContentSearch,
  cancelContentSearch,
  closeWorkspaceIndex,
  filterIndexedFiles,
  listIndexedFiles,
  openWorkspaceIndex,
  refreshWorkspaceIndex,
  searchIndexedContent,
} from '../services/fileIndex.js'
import { listWorkspaceDirectory } from '../services/workspaceFileOperations.js'
import { useFileStore } from './files.js'
import { useSettingsStore } from './settings.js'

const RENDERER_FILE_INDEX_LIMIT = 200

function optionalFileIndexExport(name) {
  return Object.prototype.hasOwnProperty.call(fileIndexApi, name)
    ? fileIndexApi[name]
    : undefined
}

export const useWorkspaceFilesStore = defineStore('workspaceFiles', () => {
  const workspacePath = ref('')
  const files = shallowRef([])
  const filteredFiles = ref(null)
  const filteredQuery = ref('')
  const totalIndexedCount = ref(0)
  const indexGeneration = ref(0)
  const resolvedEntries = shallowRef(new Map())
  const query = ref('')
  const selectionIndex = ref(0)
  const loading = ref(false)
  const error = ref('')
  const contentMatches = ref([])
  const contentSearching = ref(false)
  const contentTruncated = ref(false)
  const currentDirectory = ref('')
  const directoryEntries = ref([])
  const directoryLoading = ref(false)
  const directoryError = ref('')
  const treeChildren = ref({})
  const treeLoadingPaths = ref(new Set())
  const treeErrors = ref({})
  const expandedDirectories = ref(new Set())
  const expandedByWorkspace = new Map()
  let workspaceGeneration = 0
  let directoryGeneration = 0
  let expansionGeneration = 0
  let activeSearchToken = null
  const contentRequests = new Map()
  let contentSearchQueue = Promise.resolve()
  let queryGeneration = 0
  let watchUnlisten = null
  let watchStartPromise = null
  let watchGeneration = 0
  let watchApplyQueue = Promise.resolve()

  const isIndexPartial = computed(() => totalIndexedCount.value > files.value.length)
  const indexedPaths = computed(() => {
    const set = new Set()
    for (const file of files.value) {
      if (file?.path) set.add(file.path)
    }
    for (const entry of resolvedEntries.value.values()) {
      if (entry?.path) set.add(entry.path)
    }
    return set
  })
  const visibleFiles = computed(() => filteredFiles.value ?? files.value)
  const selectedFile = computed(() => visibleFiles.value[selectionIndex.value] || null)
  const breadcrumbs = computed(() => {
    const crumbs = [{ label: 'workspace', path: '' }]
    const parts = currentDirectory.value.split('/').filter(Boolean)
    let path = ''
    for (const part of parts) {
      path = path ? `${path}/${part}` : part
      crumbs.push({ label: part, path })
    }
    return crumbs
  })

  async function openWorkspace(path, onRootReady) {
    const next = String(path || '').trim()
    if (workspacePath.value) expandedByWorkspace.set(workspacePath.value, [...expandedDirectories.value])
    const wsGeneration = ++workspaceGeneration
    const generation = ++expansionGeneration
    directoryGeneration += 1
    queryGeneration += 1
    loading.value = true
    error.value = ''
    let rootReady = false
    let rootDirectory
    function selectRoot() {
      if (rootReady || wsGeneration !== workspaceGeneration) return
      rootReady = true
      files.value = []
      totalIndexedCount.value = 0
      indexGeneration.value += 1
      resolvedEntries.value = new Map()
      workspacePath.value = next
      filteredFiles.value = null
      filteredQuery.value = ''
      query.value = ''
      selectionIndex.value = 0
      currentDirectory.value = ''
      directoryEntries.value = []
      treeChildren.value = {}
      treeLoadingPaths.value = new Set()
      treeErrors.value = {}
      expandedDirectories.value = new Set()
      contentMatches.value = []
      contentSearching.value = false
      contentTruncated.value = false
      directoryLoading.value = false
      directoryError.value = ''
      if (next) rootDirectory = loadDirectory('').then(() => null, cause => cause)
      onRootReady?.()
    }
    try {
      let nextFiles = []
      if (next) nextFiles = await openWorkspaceIndex(next, selectRoot)
      else {
        await closeWorkspaceIndex()
        if (wsGeneration === workspaceGeneration) contentRequests.clear()
      }
      if (wsGeneration !== workspaceGeneration) return
      selectRoot()
      const normalizedFiles = Array.isArray(nextFiles) ? nextFiles : []
      const getLastTotal = optionalFileIndexExport('getLastIndexTotal')
      const reportedTotal = typeof getLastTotal === 'function' ? getLastTotal() : null
      files.value = normalizedFiles
      totalIndexedCount.value = typeof reportedTotal === 'number'
        ? Math.max(reportedTotal, normalizedFiles.length)
        : normalizedFiles.length
      indexGeneration.value += 1
      resolvedEntries.value = new Map()
      if (!next) return
      const directoryFailure = await rootDirectory
      if (directoryFailure) throw directoryFailure
      if (wsGeneration !== workspaceGeneration) return
      const savedExpanded = expandedByWorkspace.get(next) || []
      if (savedExpanded.length) {
        const results = await Promise.allSettled(
          savedExpanded.map(async (directory) => {
            await loadTreeDirectory(directory)
            return directory
          }),
        )
        if (wsGeneration !== workspaceGeneration) return
        if (generation === expansionGeneration) {
          const restored = results
            .filter((result) => result.status === 'fulfilled')
            .map((result) => result.value)
          expandedDirectories.value = new Set([...expandedDirectories.value, ...restored])
        }
      }
      await startWatching()
    } catch (cause) {
      if (wsGeneration !== workspaceGeneration) return
      error.value = errorMessage(cause)
      throw cause
    } finally {
      if (wsGeneration === workspaceGeneration) loading.value = false
    }
  }

  async function loadDirectory(path = currentDirectory.value) {
    const next = normalizeRelativeDirectory(path)
    const wsGeneration = workspaceGeneration
    const dirGeneration = ++directoryGeneration
    directoryLoading.value = true
    directoryError.value = ''
    try {
      const entries = await listWorkspaceDirectory(next)
      if (wsGeneration !== workspaceGeneration || dirGeneration !== directoryGeneration) {
        return directoryEntries.value
      }
      const normalized = Array.isArray(entries) ? entries : []
      directoryEntries.value = normalized
      treeChildren.value = {
        ...treeChildren.value,
        [next]: normalized,
      }
      currentDirectory.value = next
      selectionIndex.value = 0
      return directoryEntries.value
    } catch (cause) {
      if (wsGeneration !== workspaceGeneration || dirGeneration !== directoryGeneration) {
        return directoryEntries.value
      }
      directoryError.value = errorMessage(cause)
      throw cause
    } finally {
      if (wsGeneration === workspaceGeneration && dirGeneration === directoryGeneration) {
        directoryLoading.value = false
      }
    }
  }

  function openDirectory(path) {
    return loadDirectory(path)
  }

  function openParentDirectory() {
    if (!currentDirectory.value) return Promise.resolve(directoryEntries.value)
    const parent = currentDirectory.value.split('/').slice(0, -1).join('/')
    return loadDirectory(parent)
  }

  async function loadTreeDirectory(path = '', { force = false } = {}) {
    const next = normalizeRelativeDirectory(path)
    if (!force && Object.prototype.hasOwnProperty.call(treeChildren.value, next)) {
      return treeChildren.value[next]
    }
    if (treeLoadingPaths.value.has(next)) return treeChildren.value[next] || []
    const wsGeneration = workspaceGeneration
    treeLoadingPaths.value = new Set([...treeLoadingPaths.value, next])
    const errors = { ...treeErrors.value }
    delete errors[next]
    treeErrors.value = errors
    try {
      const entries = await listWorkspaceDirectory(next)
      if (wsGeneration !== workspaceGeneration) return []
      const normalized = Array.isArray(entries) ? entries : []
      treeChildren.value = { ...treeChildren.value, [next]: normalized }
      if (next === currentDirectory.value) directoryEntries.value = normalized
      return normalized
    } catch (cause) {
      if (wsGeneration !== workspaceGeneration) return []
      treeErrors.value = { ...treeErrors.value, [next]: errorMessage(cause) }
      throw cause
    } finally {
      if (wsGeneration === workspaceGeneration) {
        const nextLoading = new Set(treeLoadingPaths.value)
        nextLoading.delete(next)
        treeLoadingPaths.value = nextLoading
      }
    }
  }

  async function toggleDirectory(path) {
    const next = normalizeRelativeDirectory(path)
    const expanded = new Set(expandedDirectories.value)
    if (expanded.has(next)) {
      expanded.delete(next)
      expandedDirectories.value = expanded
      return false
    }
    const generation = expansionGeneration
    await loadTreeDirectory(next)
    if (generation !== expansionGeneration) return false
    expandedDirectories.value = new Set([...expandedDirectories.value, next])
    return true
  }

  function collapseAllDirectories() {
    // Pending folder loads may fill the cache, but must not reopen folders.
    expansionGeneration += 1
    expandedDirectories.value = new Set()
  }

  async function revealTreePath(path) {
    const parts = normalizeRelativeDirectory(path).split('/').filter(Boolean)
    parts.pop()
    const generation = expansionGeneration
    let current = ''
    const ancestors = []
    for (const part of parts) {
      current = current ? `${current}/${part}` : part
      await loadTreeDirectory(current)
      if (generation !== expansionGeneration) return
      ancestors.push(current)
    }
    expandedDirectories.value = new Set([...expandedDirectories.value, ...ancestors])
  }

  async function setQuery(value) {
    const nextQuery = String(value || '')
    const trimmed = nextQuery.trim()
    const generation = ++queryGeneration
    query.value = nextQuery
    selectionIndex.value = 0
    if (!trimmed) {
      filteredFiles.value = null
      filteredQuery.value = ''
      return
    }
    const hits = await filterIndexedFiles(nextQuery, 250)
    if (generation !== queryGeneration || query.value !== nextQuery) return
    filteredFiles.value = hits.map((hit) => hit.file)
    filteredQuery.value = trimmed
  }

  function ensureEntries(paths) {
    if (!workspacePath.value || !isIndexPartial.value) return null
    const lookup = optionalFileIndexExport('lookupIndexedPaths')
    if (typeof lookup !== 'function') return null
    const known = new Set()
    for (const file of files.value) {
      if (file?.path) known.add(normalizeAbsolutePath(file.path))
    }
    const missing = []
    const seen = new Set()
    for (const raw of Array.isArray(paths) ? paths : []) {
      const key = normalizeAbsolutePath(raw)
      if (!key || seen.has(key) || known.has(key) || resolvedEntries.value.has(key)) continue
      seen.add(key)
      missing.push(String(raw))
    }
    if (!missing.length) return null
    const wsGeneration = workspaceGeneration
    const idxGeneration = indexGeneration.value
    return Promise.resolve(lookup(missing))
      .then((found) => {
        if (wsGeneration !== workspaceGeneration || idxGeneration !== indexGeneration.value) return
        const next = new Map(resolvedEntries.value)
        for (const raw of missing) {
          next.set(normalizeAbsolutePath(raw), null)
        }
        for (const entry of Array.isArray(found) ? found : []) {
          if (entry?.path) next.set(normalizeAbsolutePath(entry.path), entry)
        }
        resolvedEntries.value = next
      })
      .catch(() => {})
  }

  function moveSelection(delta) {
    const total = visibleFiles.value.length
    if (!total) {
      selectionIndex.value = 0
      return
    }
    selectionIndex.value = (selectionIndex.value + delta + total) % total
  }

  function selectPath(path) {
    const index = visibleFiles.value.findIndex((file) => file.path === path)
    if (index >= 0) selectionIndex.value = index
  }

  async function refresh() {
    if (!workspacePath.value) return null
    const generation = workspaceGeneration
    try {
      const report = await refreshWorkspaceIndex()
      if (generation !== workspaceGeneration) return null
      if (report.added || report.removed || report.changed) {
        const nextFiles = await listIndexedFiles(RENDERER_FILE_INDEX_LIMIT)
        if (generation !== workspaceGeneration) return null
        const normalizedFiles = Array.isArray(nextFiles) ? nextFiles : []
        files.value = normalizedFiles
        totalIndexedCount.value = typeof report?.total === 'number'
          ? Math.max(report.total, normalizedFiles.length)
          : normalizedFiles.length
        indexGeneration.value += 1
        resolvedEntries.value = new Map()
        if (query.value) await setQuery(query.value)
        selectionIndex.value = Math.min(selectionIndex.value, Math.max(visibleFiles.value.length - 1, 0))
      } else if (typeof report?.total === 'number') {
        totalIndexedCount.value = Math.max(report.total, files.value.length)
      }
      const loadedDirectories = Object.keys(treeChildren.value)
      if (!loadedDirectories.includes(currentDirectory.value)) {
        loadedDirectories.push(currentDirectory.value)
      }
      if (!loadedDirectories.includes('')) loadedDirectories.push('')
      await Promise.allSettled(
        loadedDirectories.map((directory) => loadTreeDirectory(directory, { force: true })),
      )
      error.value = ''
      return report
    } catch (cause) {
      error.value = errorMessage(cause)
      return null
    }
  }

  async function searchContent(value, { owner = null, pathQuery = query.value || null, maxMatchesPerFile = null } = {}) {
    const text = String(value || '').trim()
    const previous = contentRequests.get(owner)
    const cancellation = Promise.resolve(previous?.token
      ? cancelContentSearch(previous.token)
      : undefined)
    // The queued request still reports cancellation errors to its caller.
    // Attach a handler now while a different presentation finishes searching.
    void cancellation.catch(() => {})
    contentRequests.delete(owner)
    if (!text) {
      if (owner === null) {
        contentMatches.value = []
        contentSearching.value = false
        contentTruncated.value = false
      }
      await cancellation
      return null
    }
    const request = { workspace: workspacePath.value, token: null }
    contentRequests.set(owner, request)
    const current = () => contentRequests.get(owner) === request
      && workspacePath.value === request.workspace
    if (owner === null) contentSearching.value = true
    // Native search has one cancellation generation. Different presentations
    // must take turns; replacing a query cancels only that caller's token.
    const search = contentSearchQueue.then(async () => {
      await cancellation
      if (!current()) return null
      const token = await beginContentSearch()
      request.token = token
      activeSearchToken = token
      if (!current()) {
        await cancelContentSearch(token)
        return null
      }
      const report = await searchIndexedContent(token, { query: text, pathQuery, maxResults: 200, ...(maxMatchesPerFile ? { maxMatchesPerFile } : {}) })
      if (!current() || report.cancelled) return null
      if (owner === null) {
        contentMatches.value = report.matches || []
        contentTruncated.value = Boolean(report.truncated)
      }
      return report
    }).catch(cause => {
      if (current()) throw cause
      return null
    }).finally(() => {
      if (owner === null && current()) contentSearching.value = false
    })
    contentSearchQueue = search.catch(() => {})
    return search
  }

  async function startWatching() {
    if (watchUnlisten || watchStartPromise) return watchStartPromise
    if (typeof window === 'undefined' || !window.__TAURI_INTERNALS__) return false
    const generation = watchGeneration
    watchStartPromise = import('@tauri-apps/api/event')
      .then(({ listen }) => listen('mimir://workspace-files-changed', (event) => {
        if (generation !== watchGeneration) return
        watchApplyQueue = watchApplyQueue
          .catch(() => {})
          .then(() => applyWorkspaceChange(event.payload))
      }))
      .then((unlisten) => {
        if (generation !== watchGeneration) {
          unlisten?.()
          return false
        }
        watchUnlisten = unlisten
        return true
      })
      .catch(() => false)
      .finally(() => {
        watchStartPromise = null
      })
    return watchStartPromise
  }

  // Files recognized under a new path by the native watcher — an external
  // `mv`, `git mv`, or Finder drag. Open tabs, drafts, recents, and file
  // favorites follow the file to its new path; a favorite that names a moved
  // *directory* has no index identity and stays behind as missing, exactly as
  // before. Applying a move twice is a no-op, so tool- or UI-initiated
  // mutations that already reconciled synchronously are unaffected when their
  // own watcher echo arrives.
  function applyExternalMoves(moves) {
    if (!Array.isArray(moves) || !moves.length) return
    const editorFiles = useFileStore()
    for (const move of moves) {
      if (move?.from && move?.to) editorFiles.moveWorkspacePath(move.from, move.to)
    }
    rewriteMovedFavorites(moves)
  }

  function rewriteMovedFavorites(moves) {
    const settings = useSettingsStore()
    const workspaceKey = favoritesWorkspaceKey(workspacePath.value)
    const records = settings.workbenchFileFavorites?.[workspaceKey]
    if (!Array.isArray(records) || !records.length) return
    const root = normalizeAbsolutePath(workspacePath.value)
    const pairs = moves
      .map((move) => [relativeToRoot(root, move?.from), relativeToRoot(root, move?.to)])
      .filter(([from, to]) => from && to)
    if (!pairs.length) return
    let changed = false
    const next = records.map((record) => {
      const path = favoriteRelativePath(record?.relativePath)
      const pair = pairs.find(([from]) => from === path)
      if (!pair) return record
      changed = true
      return { ...record, relativePath: pair[1] }
    })
    if (changed) {
      settings.set('workbenchFileFavorites', {
        ...(settings.workbenchFileFavorites || {}),
        [workspaceKey]: next,
      })
    }
  }

  async function applyWorkspaceChange(payload = {}) {
    if (!workspacePath.value) return
    const generation = workspaceGeneration
    try {
      applyExternalMoves(payload?.moves)
      const hasDelta = Array.isArray(payload?.files)
      const treeOnly = hasDelta && !payload.replaceAll && payload.files.length === 0
        && payload.report?.added === 0 && payload.report?.removed === 0 && payload.report?.changed === 0
      // Output-folder events update the browser without restarting searches.
      if (!treeOnly) {
        const updated = hasDelta
          ? mergeIndexChange(files.value, payload)
          : await listIndexedFiles(RENDERER_FILE_INDEX_LIMIT)
        if (generation !== workspaceGeneration) return
        const normalizedFiles = Array.isArray(updated) ? updated : []
        files.value = normalizedFiles
        if (typeof payload?.report?.total === 'number') {
          totalIndexedCount.value = Math.max(payload.report.total, normalizedFiles.length)
        } else {
          totalIndexedCount.value = normalizedFiles.length
        }
        indexGeneration.value += 1
        resolvedEntries.value = new Map()
        if (query.value) await setQuery(query.value)
      }
      const loadedDirectories = Object.keys(treeChildren.value)
      const directories = hasDelta && !payload.replaceAll
        ? affectedTreeDirectories(
            workspacePath.value,
            payload.paths,
            loadedDirectories,
          )
        : loadedDirectories
      if (!hasDelta && !directories.includes('')) directories.push('')
      await Promise.allSettled(
        directories.map((directory) => loadTreeDirectory(directory, { force: true })),
      )
      selectionIndex.value = Math.min(
        selectionIndex.value,
        Math.max(visibleFiles.value.length - 1, 0),
      )
      error.value = ''
      return payload?.report || null
    } catch (cause) {
      error.value = errorMessage(cause)
      return null
    }
  }

  async function dispose() {
    workspaceGeneration += 1
    directoryGeneration += 1
    expansionGeneration += 1
    queryGeneration += 1
    watchGeneration += 1
    contentRequests.clear()
    if (activeSearchToken) await cancelContentSearch(activeSearchToken)
    activeSearchToken = null
    watchUnlisten?.()
    watchUnlisten = null
    await watchApplyQueue.catch(() => {})
  }

  return {
    workspacePath,
    files,
    filteredFiles,
    filteredQuery,
    totalIndexedCount,
    isIndexPartial,
    indexGeneration,
    resolvedEntries,
    indexedPaths,
    query,
    selectionIndex,
    loading,
    error,
    contentMatches,
    contentSearching,
    contentTruncated,
    currentDirectory,
    directoryEntries,
    directoryLoading,
    directoryError,
    treeChildren,
    treeLoadingPaths,
    treeErrors,
    expandedDirectories,
    visibleFiles,
    selectedFile,
    breadcrumbs,
    openWorkspace,
    loadDirectory,
    openDirectory,
    openParentDirectory,
    loadTreeDirectory,
    toggleDirectory,
    collapseAllDirectories,
    revealTreePath,
    setQuery,
    ensureEntries,
    moveSelection,
    selectPath,
    refresh,
    searchContent,
    startWatching,
    applyWorkspaceChange,
    dispose,
  }
})

function errorMessage(error) {
  return error instanceof Error ? error.message : String(error || 'File index failed.')
}

function normalizeRelativeDirectory(path) {
  const normalized = String(path || '').replaceAll('\\', '/').replace(/^\/+|\/+$/g, '')
  if (!normalized) return ''
  if (normalized.split('/').some((part) => !part || part === '.' || part === '..')) {
    throw new Error('Directory must stay inside the workspace.')
  }
  return normalized
}

export function mergeIndexChange(currentFiles, payload = {}) {
  const incoming = Array.isArray(payload.files) ? payload.files : []
  if (payload.replaceAll) return sortIndexedFiles(incoming)

  const changedPaths = (Array.isArray(payload.paths) ? payload.paths : [])
    .map(normalizeAbsolutePath)
    .filter(Boolean)
  const retained = (Array.isArray(currentFiles) ? currentFiles : []).filter((file) => {
    const path = normalizeAbsolutePath(file?.path)
    return !changedPaths.some((changed) => path === changed || path.startsWith(`${changed}/`))
  })
  const byPath = new Map()
  for (const file of [...retained, ...incoming]) {
    if (file?.path) byPath.set(normalizeAbsolutePath(file.path), file)
  }
  const sorted = sortIndexedFiles([...byPath.values()])
  const total = Number(payload?.report?.total)
  if (Number.isFinite(total) && total > RENDERER_FILE_INDEX_LIMIT && sorted.length > RENDERER_FILE_INDEX_LIMIT) {
    return sorted.slice(0, RENDERER_FILE_INDEX_LIMIT)
  }
  return sorted
}

export function affectedTreeDirectories(workspace, changedPaths, loadedDirectories) {
  const root = normalizeAbsolutePath(workspace).replace(/\/+$/, '')
  const loaded = new Set(Array.isArray(loadedDirectories) ? loadedDirectories : [])
  const affected = new Set()
  for (const rawPath of Array.isArray(changedPaths) ? changedPaths : []) {
    const path = normalizeAbsolutePath(rawPath)
    if (!root || (path !== root && !path.startsWith(`${root}/`))) continue
    const relative = path === root ? '' : path.slice(root.length + 1)
    const parts = relative.split('/').filter(Boolean)
    const parent = parts.slice(0, -1).join('/')
    if (loaded.has(parent)) affected.add(parent)
    if (loaded.has(relative)) affected.add(relative)
  }
  return [...affected]
}

function sortIndexedFiles(files) {
  return [...files].sort((left, right) => {
    const mtimeDelta = Number(right?.mtime || 0) - Number(left?.mtime || 0)
    if (mtimeDelta) return mtimeDelta
    const leftPath = String(left?.relativePath || left?.path || '')
    const rightPath = String(right?.relativePath || right?.path || '')
    return leftPath < rightPath ? -1 : leftPath > rightPath ? 1 : 0
  })
}

function normalizeAbsolutePath(path) {
  return String(path || '').replaceAll('\\', '/').replace(/\/+$/, '')
}

// Favorites persist under the same workspace key `useFileFavorites` computes;
// the two normalizations must stay identical or moved favorites silently miss.
function favoritesWorkspaceKey(path) {
  return String(path || '').replaceAll('\\', '/').replace(/\/+/g, '/').replace(/\/$/, '')
}

function favoriteRelativePath(path) {
  return String(path || '').replaceAll('\\', '/').replace(/\/+/g, '/').replace(/\/$/, '').replace(/^\/+/, '')
}

function relativeToRoot(root, path) {
  const normalized = normalizeAbsolutePath(path)
  return root && normalized.startsWith(`${root}/`) ? normalized.slice(root.length + 1) : ''
}
