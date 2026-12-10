import { invoke } from '@tauri-apps/api/core'
import { listen } from '@tauri-apps/api/event'

export const RENDERER_FILE_INDEX_LIMIT = 200

function desktopOnly() {
  if (!window.__TAURI_INTERNALS__) {
    throw new Error('Workspace indexing is available in the desktop app.')
  }
}

let opening = null
let scanReady = null
let lastIndexTotal = null

export async function openWorkspaceIndex(workspace, onRootReady) {
  desktopOnly()
  // The native root must be installed before the new project's file actions run.
  // Search waits for the full index. Directory listing uses the root immediately.
  let resolveReady
  const ready = new Promise((resolve) => { resolveReady = resolve })
  scanReady = ready
  const scan = invoke('file_index_open', { workspace, deferScan: true }).then(async () => {
    if (opening !== scan) return []
    onRootReady?.()
    const report = await refreshWorkspaceIndex()
    if (opening !== scan) return []
    lastIndexTotal = typeof report?.total === 'number' ? report.total : null
    resolveReady()
    return listIndexedFiles(RENDERER_FILE_INDEX_LIMIT)
  }).finally(() => {
    resolveReady()
    if (scanReady === ready) scanReady = null
  })
  opening = scan
  try { return await scan } finally { if (opening === scan) opening = null }
}

export function getLastIndexTotal() {
  return lastIndexTotal
}

export async function closeWorkspaceIndex() {
  desktopOnly()
  opening = null
  scanReady = null
  lastIndexTotal = null
  return invoke('file_index_close')
}

export async function listIndexedFiles(limit = RENDERER_FILE_INDEX_LIMIT) {
  desktopOnly()
  return invoke('file_index_files', limit == null ? {} : { limit })
}

export async function lookupIndexedPaths(paths) {
  desktopOnly()
  const list = Array.isArray(paths) ? paths.filter(Boolean) : []
  if (!list.length) return []
  if (scanReady) await scanReady
  return invoke('file_index_lookup_paths', { paths: list })
}

export async function filterIndexedFiles(query, maxResults = 250) {
  desktopOnly()
  if (scanReady) await scanReady
  return invoke('file_index_filter', { query, maxResults })
}

export async function refreshWorkspaceIndex() {
  desktopOnly()
  return invoke('file_index_refresh')
}

export async function beginContentSearch() {
  desktopOnly()
  if (scanReady) await scanReady
  return invoke('file_index_begin_search')
}

export async function cancelContentSearch(token) {
  if (!window.__TAURI_INTERNALS__ || !token) return false
  return invoke('file_index_cancel_search', { token })
}

export async function searchIndexedContent(token, request) {
  desktopOnly()
  return invoke('file_index_search', { token, request })
}

export function listenForWorkspaceFileChanges(callback) {
  return listen('mimir://workspace-files-changed', (event) => callback(event.payload))
}
