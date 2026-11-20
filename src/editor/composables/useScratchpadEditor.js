import { computed, nextTick, reactive, watch } from 'vue'
import { useScratchpadStore } from '../../stores/scratchpad.js'

export function useScratchpadEditor({ fileManager, currentFile, flush, sync, open, save, ownsFocus, reviewing, reveal, reportError, getWorkspace = () => fileManager.workspaceScope }) {
  const store = useScratchpadStore()
  const views = reactive({})
  const workspace = computed(getWorkspace)
  const activePath = computed(() => currentFile.value?.meta?.scratchpad ? currentFile.value.path : '')
  const path = computed(() => activePath.value || store.pathFor(workspace.value))
  const snapshot = computed(() => store.get(path.value))
  const viewFor = path => views[path] ||= { selected: null, changes: false, pending: false, busy: false }
  const view = computed(() => viewFor(path.value))
  const selected = computed(() => view.value.selected)
  const changes = computed(() => view.value.changes)
  const pending = computed(() => view.value.pending)
  const busy = computed(() => view.value.busy)
  const active = computed(() => Boolean(activePath.value && !reviewing()))
  const hasConflict = (file, saved) => file.dirty && (typeof file.scratchpadBase !== 'string'
    || (file.scratchpadBase !== saved.content && file.content !== saved.content))
  const conflict = computed(() => active.value && snapshot.value?.loaded && hasConflict(currentFile.value, snapshot.value))
  let stopListener
  let disposed = false
  let listening = false
  let generation = 0
  const stopWorkspace = watch(workspace, () => { generation++ }, { flush: 'sync' })

  async function start() {
    if (!window.__TAURI_INTERNALS__) return
    try {
      const stop = await store.listenForChanges()
      if (disposed) stop()
      else {
        stopListener = stop
        listening = true
        for (const file of fileManager.openFiles) {
          if (file.meta?.scratchpad) void store.refresh(file.path).catch(reportError)
        }
      }
    } catch (cause) { reportError(cause) }
  }

  function reconcile(target) {
    for (const file of fileManager.openFiles) {
      if (!file.meta?.scratchpad || (target && file.path !== target)) continue
      const state = store.get(file.path)
      if (!state?.loaded || file.dirty || views[file.path]?.busy) continue
      fileManager.replaceCleanContent(file, state.content)
      file.scratchpadBase = state.content
      if (file === currentFile.value) sync()
    }
  }

  const stopContent = watch(() => Object.values(store.entries).map(entry => [entry.path, entry.version, entry.externalChange]), async (entries, previous = []) => {
    const before = new Map(previous.map(([path, version, external]) => [path, { version, external }]))
    flush({ bridge: 'flush' })
    for (const [target, version, external] of entries) {
      if (version === before.get(target)?.version) continue
      reconcile(target)
      if (external <= (before.get(target)?.external || 0)) continue
      // Other projects stay quiet. A standalone Editor only follows its
      // currently displayed Scratchpad, never the most recent agent write.
      if (target !== store.pathFor(workspace.value) && !(activePath.value === target && !fileManager.workspaceProjectionEnabled)) continue
      const state = viewFor(target)
      state.pending = true
      await nextTick()
      if (disposed || (workspace.value && target !== store.pathFor(workspace.value))) continue
      if (state.selected || state.changes || reviewing() || (activePath.value !== target && ownsFocus())) continue
      try { await show({ focus: false, path: target }) } catch (cause) { reportError(cause) }
    }
  })
  const stopActive = watch(activePath, target => { if (target) viewFor(target).pending = false })
  const stopFiles = watch(() => fileManager.openFiles.filter(file => file.meta?.scratchpad).map(file => file.path), paths => {
    if (!listening || !window.__TAURI_INTERNALS__) return
    for (const path of paths) if (!store.get(path).loaded) void store.refresh(path).catch(reportError)
  }, { immediate: true })

  async function show({ focus = true, path: requestedPath, latest = false } = {}) {
    const root = workspace.value
    const version = generation
    const fileId = currentFile.value?.id
    let target = requestedPath || store.pathFor(root) || activePath.value
    if (!target) throw new Error('Open a project to use Scratchpad.')
    if (!requestedPath && root) target = await store.prepare(root)
    if (!target || disposed || version !== generation) return
    await store.refresh(target)
    if (disposed || version !== generation || currentFile.value?.id !== fileId) return
    await open(target, { focus, preservePosition: true })
    if (disposed || version !== generation || currentFile.value?.path !== target) return
    reconcile(target)
    const state = viewFor(target)
    if (latest) { state.selected = null; state.changes = false }
    state.pending = false
    reveal({ focus })
  }

  async function run(action) {
    const file = currentFile.value
    if (!active.value || !file) return
    const state = viewFor(file.path)
    if (state.busy) return
    state.busy = true
    try { await action(file, state, store.get(file.path)) } catch (cause) { reportError(cause) }
    finally { state.busy = false; reconcile(file.path) }
  }

  async function browse(value) {
    await run(async (file, state) => {
      flush({ bridge: 'flush' })
      if (file.dirty && !await save({ file })) return
      state.selected = value ? { ...value } : null
      state.changes = false
      if (!value) state.pending = false
    })
  }

  async function replace(text, { useLatest = false } = {}) {
    await run(async (file, state, snapshot) => {
      flush({ bridge: 'flush' })
      const target = file.path
      const originalContent = file.content
      const latest = text ?? snapshot.content
      if (hasConflict(file, snapshot)) {
        const humanText = file.content
        await store.save(target, humanText, snapshot.content)
        file.scratchpadBase = humanText
      } else if (file.dirty && !await save({ file })) return
      if (useLatest) text = latest
      await store.save(target, text, snapshot.content)
      await nextTick()
      if (currentFile.value === file) flush({ bridge: 'flush' })
      if (!fileManager.openFiles.includes(file) || file.path !== target) return
      file.scratchpadBase = text
      file.savedContent = text
      if (file.dirty && file.content !== originalContent) return
      fileManager.replaceSavedContent(file, text, { origin: 'edit' })
      if (currentFile.value === file) sync()
      state.selected = null
      state.changes = false
    })
  }

  async function toggleChanges(value) {
    await run(async (file, state, snapshot) => {
      flush({ bridge: 'flush' })
      if (file.dirty && !await save({ file })) return
      if (value && !state.selected) state.selected = { ...snapshot.history.at(-1) }
      state.changes = value
    })
  }

  function dispose() {
    disposed = true
    stopListener?.()
    stopContent(); stopActive(); stopFiles(); stopWorkspace()
  }

  return { store, snapshot, active, selected, changes, pending, conflict, busy, start, reconcile, show, browse, replace, toggleChanges, dispose }
}
