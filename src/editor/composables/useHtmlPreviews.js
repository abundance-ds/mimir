import { computed, ref, watch } from 'vue'
import { readFile } from '../../services/fileSystem.js'
import { openHtmlPreview, closeHtmlPreview } from '../../services/htmlPreview.js'
import { basename } from '../../shared/utils/path.js'
import { pathIsInsideWorkspace } from '../../stores/files.js'

export const isHtmlPath = path => /\.html?$/i.test(String(path || ''))

// Rendered pages are views, never a second editable document or save queue.
export function useHtmlPreviews(fileManager) {
  const entries = ref([])
  const activeId = ref(null)
  let sequence = 0
  let disposed = false
  const visibleEntries = computed(() => entries.value.filter(entry => (
    !fileManager.workspaceProjectionEnabled || !entry.workspacePath || entry.workspacePath === fileManager.workspaceScope
  )))
  const active = computed(() => visibleEntries.value.find(entry => entry.id === activeId.value) || null)
  const visible = computed(() => Boolean(active.value))
  const tabs = computed(() => visibleEntries.value.map(entry => ({
    id: entry.id, type: 'html-preview', name: `Rendered · ${basename(entry.path)}`,
    sourceFileId: entry.sourceFileId, dirty: false, saveTone: 'clean', path: entry.path,
  })))

  const stopPaths = watch(() => fileManager.openFiles.map(file => [file.id, file.path, file.workspacePath]), () => {
    for (const entry of entries.value) {
      const source = fileManager.openFiles.find(file => file.id === entry.sourceFileId)
        || fileManager.openFiles.find(file => file.path === entry.path)
      if (source?.path) {
        entry.sourceFileId = source.id
        entry.path = source.path
        entry.workspacePath = source.workspacePath || ''
      }
    }
  }, { flush: 'sync' })
  const stopScope = watch(() => fileManager.workspaceScope, () => { activeId.value = null }, { flush: 'sync' })
  // A Files rename can also move a page whose source tab is already closed.
  const stopMoves = fileManager.$onAction?.(({ name, args, after }) => {
    if (name !== 'moveWorkspacePath') return
    const [before, afterPath] = args
    const moved = entries.value.map(entry => ({ entry, path: entry.path, workspacePath: entry.workspacePath }))
    after(() => {
      for (const { entry, path, workspacePath } of moved) {
        if (pathIsInsideWorkspace(path, before)) entry.path = afterPath + path.slice(before.length)
        if (pathIsInsideWorkspace(workspacePath, before)) entry.workspacePath = afterPath + workspacePath.slice(before.length)
      }
    })
  })

  function release(id) {
    if (id) void closeHtmlPreview(id).catch(error => console.error('[html-preview-close]', error))
  }

  async function refresh(entry = active.value) {
    if (!entry || entry.busy || disposed) return false
    entry.busy = true
    entry.error = ''
    const path = entry.path
    try {
      const source = fileManager.openFiles.find(file => file.id === entry.sourceFileId)
        || fileManager.openFiles.find(file => file.path === path)
      const content = source ? source.content : await readFile(path)
      const location = await openHtmlPreview({ path, content, workspacePath: entry.workspacePath })
      if (disposed || !entries.value.includes(entry) || entry.path !== path) {
        release(location.id)
        if (entry.path !== path) entry.error = 'The file moved. Refresh to load it again.'
        return false
      }
      const previousId = entry.locationId
      entry.locationId = location.id
      entry.url = location.url
      entry.content = content
      entry.revision += 1
      release(previousId)
      return true
    } catch (error) {
      if (!disposed && entries.value.includes(entry)) entry.error = String(error?.message || error)
      return false
    } finally { entry.busy = false }
  }

  async function render(file) {
    if (!file?.path || file.kind !== 'text' || !isHtmlPath(file.path) || disposed) return false
    file.preview = false
    let entry = entries.value.find(entry => entry.sourceFileId === file.id || entry.path === file.path)
    if (!entry) {
      entries.value.push({ id: `html-preview-${++sequence}`, sourceFileId: file.id, path: file.path,
        workspacePath: file.workspacePath || '', locationId: null, url: '', content: '', revision: 0, busy: false, error: '' })
      entry = entries.value.at(-1)
    }
    entry.sourceFileId = file.id
    entry.path = file.path
    entry.workspacePath = file.workspacePath || ''
    activeId.value = entry.id
    return refresh(entry)
  }

  function close(id) {
    const entry = entries.value.find(entry => entry.id === id)
    if (!entry) return
    entries.value = entries.value.filter(entry => entry.id !== id)
    if (activeId.value === id) activeId.value = null
    release(entry.locationId)
  }

  function dispose() {
    disposed = true
    stopPaths()
    stopScope()
    stopMoves?.()
    entries.value.forEach(entry => release(entry.locationId))
    entries.value = []
  }

  return { entries, visibleEntries, activeId, active, visible, tabs, render, refresh, close, dispose }
}
