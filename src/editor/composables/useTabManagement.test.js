import { computed, nextTick, reactive, ref } from 'vue'
import { describe, expect, it, vi } from 'vitest'
import { useTabManagement } from './useTabManagement.js'

function setup({
  files = [{ id: 1, path: '/a.md', dirty: true }],
  embedded = false,
  saveResult = true,
  visibleIds = null,
  activeIndex = 0,
  gitActive = false,
  diffActive = false,
  renderedTabs = [],
  discardMode = file => file?.path ? 'trash' : 'draft',
  trashError = null,
} = {}) {
  const openFiles = reactive(files)
  const activeFileIndex = ref(activeIndex)
  const fileManager = {
    openFiles,
    setActiveTab: vi.fn(index => {
      activeFileIndex.value = index
    }),
    closeFile: vi.fn((index) => {
      openFiles.splice(index, 1)
    }),
    discardFile: vi.fn((file) => {
      const index = openFiles.indexOf(file)
      if (index < 0) return false
      openFiles.splice(index, 1)
      return true
    }),
    waitForWorkspacePaths: vi.fn(async () => {}),
    pauseGraphSave: vi.fn(),
    resumeGraphSave: vi.fn(),
    moveTab: vi.fn(),
    newFile: vi.fn(),
  }
  const diffStore = reactive({
    active: diffActive,
    isBatch: false,
    fileId: files[0]?.id ?? null,
    filePath: files[0]?.path || '',
    deactivate: vi.fn(),
    clearBatchFocus: vi.fn(),
    focusBatchFile: vi.fn(),
  })
  const requestWindowClose = vi.fn(async () => true)
  const onEmpty = vi.fn()
  const saveCurrentFile = vi.fn(async () => saveResult)
  const trashWorkspaceEntries = vi.fn(async () => {
    if (trashError) throw trashError
  })
  const cancelAutoSave = vi.fn(() => true)
  const resumeAutoSave = vi.fn()
  const flushSession = vi.fn(async () => {})
  const flushEditorContent = vi.fn()
  const gitReviewStore = reactive({ active: gitActive, deactivate: vi.fn() })
  const gitReviewTabActive = ref(false)
  const reviewTabActive = ref(false)
  const displayTabs = computed(() => {
    const tabs = openFiles
      .map((file, fileIndex) => ({ file, fileIndex }))
      .filter(({ file }) => !visibleIds || visibleIds.includes(file.id))
      .map(({ file, fileIndex }) => ({
        id: file.id,
        fileIndex,
        type: 'file',
      }))
    for (const preview of renderedTabs) {
      const index = tabs.findIndex(tab => tab.id === preview.sourceFileId)
      tabs.splice(index < 0 ? tabs.length : index + 1, 0, preview)
    }
    if (gitReviewStore.active) tabs.push({ id: '__git__', type: 'git-review' })
    return tabs
  })
  const manager = useTabManagement({
    fileManager,
    diffStore,
    displayTabs,
    activeTabId: computed(() => openFiles[activeFileIndex.value]?.id),
    reviewTabActive,
    gitReviewStore,
    gitReviewTabActive,
    inlineAIState: ref(null),
    activeFileIndex,
    flushEditorContent,
    saveCurrentFile,
    trashWorkspaceEntries,
    discardModeForFile: discardMode,
    cancelAutoSave,
    resumeAutoSave,
    flushSession,
    requestWindowClose,
    embedded,
    onEmpty,
  })
  return {
    manager,
    fileManager,
    requestWindowClose,
    saveCurrentFile,
    onEmpty,
    activeFileIndex,
    diffStore,
    gitReviewStore,
    gitReviewTabActive,
    displayTabs,
    trashWorkspaceEntries,
    cancelAutoSave,
    resumeAutoSave,
    flushSession,
    flushEditorContent,
  }
}

async function choose(manager, action) {
  await nextTick()
  manager.onCloseConfirm(action)
}

describe('useTabManagement close safety', () => {
  it('resolves group targets by id after a reorder and ignores tabs opened during a prompt', async () => {
    const h = setup({
      files: [{ id: 1, path: '/first.md', dirty: true }, { id: 2, path: '/next.md' }, { id: 3, path: '/keep.md' }],
      embedded: true, activeIndex: 2,
    })
    const closing = h.manager.onCloseTabs(new Set([1, 2]))
    await nextTick()
    expect(await h.manager.onCloseTabs(new Set([3]))).toBe(false)
    h.fileManager.openFiles.splice(0, 0, { id: 4, path: '/new.md' })
    h.fileManager.openFiles.reverse()
    await choose(h.manager, 'discard')
    expect(await closing).toBe(true)
    expect(h.fileManager.openFiles.map(file => file.id)).toEqual([3, 4])
    expect(h.flushSession).toHaveBeenCalledTimes(1)
  })

  it('stops a group close on a project change even if the current prompt is for a global draft', async () => {
    const h = setup({ files: [{ id: 1, path: null, dirty: true }, { id: 2, path: '/second.md' }], activeIndex: 1 })
    h.fileManager.workspaceScope = '/one'
    const closing = h.manager.onCloseTabs(new Set([1, 2]))
    await nextTick()
    h.fileManager.workspaceScope = '/two'
    await choose(h.manager, 'discard')
    expect(await closing).toBe(false)
    expect(h.fileManager.closeFile).not.toHaveBeenCalled()
    expect(h.resumeAutoSave).toHaveBeenCalledWith(h.fileManager.openFiles[0])
  })

  it('leaves the standalone window guard in charge of the final discarded snapshot', async () => {
    const h = setup({ files: [{ id: 1, path: '/a.md' }, { id: 2, path: null, dirty: true }], activeIndex: 1 })
    const closing = h.manager.onCloseTabs(new Set([1, 2]))
    await vi.waitFor(() => expect(h.manager.closeConfirmFile.value?.id).toBe(2))
    await choose(h.manager, 'discard')
    expect(await closing).toBe(true)
    expect(h.requestWindowClose).toHaveBeenCalledWith(expect.objectContaining({ discardedFiles: [h.fileManager.openFiles[0]] }))
    expect(h.flushSession).not.toHaveBeenCalled()
  })

  it.each(['close', 'discard'])('returns directly to the previous tab on %s without publishing the fallback', async action => {
    const h = setup({
      files: [{ id: 1, path: null }, { id: 2, path: '/b.md' }, { id: 3, path: '/c.md' }],
      activeIndex: 2,
      embedded: true,
    })
    h.manager.onSelectTab(0)
    await nextTick()
    h.flushEditorContent.mockClear()
    if (action === 'close') await h.manager.onCloseTab(0)
    else {
      h.manager.requestDiscardFile(h.fileManager.openFiles[0])
      await h.manager.confirmDiscard()
    }
    expect(h.fileManager.openFiles[h.activeFileIndex.value].id).toBe(3)
    expect(h.flushEditorContent).toHaveBeenCalledTimes(1)
  })

  it('saves a dirty path-backed last tab once before requesting standalone window close', async () => {
    const h = setup()
    const closing = h.manager.onCloseTab(0)
    await choose(h.manager, 'save')
    await expect(closing).resolves.toBe(true)

    expect(h.saveCurrentFile).toHaveBeenCalledWith({ source: 'manual', file: h.fileManager.openFiles[0] })
    expect(h.requestWindowClose).toHaveBeenCalledWith({
      confirmedFiles: [h.fileManager.openFiles[0]],
      discardedFiles: [],
    })
    expect(h.fileManager.closeFile).not.toHaveBeenCalled()
  })

  it('passes an explicit discard into the final crash-session snapshot', async () => {
    const h = setup()
    const file = h.fileManager.openFiles[0]
    const closing = h.manager.onCloseTab(0)
    await choose(h.manager, 'discard')
    await closing

    expect(h.requestWindowClose).toHaveBeenCalledWith({
      confirmedFiles: [file],
      discardedFiles: [file],
    })
    expect(h.saveCurrentFile).not.toHaveBeenCalled()
  })

  it('pauses Graph autosave for close confirmation and resumes it on Cancel', async () => {
    const h = setup({ files: [{ id: 1, path: '/graph/entry.md', kind: 'graph', graph: {}, dirty: true }] })
    const file = h.fileManager.openFiles[0]
    const closing = h.manager.confirmFileClose(file)
    await nextTick()
    expect(h.fileManager.pauseGraphSave).toHaveBeenCalledWith(file)
    expect(h.fileManager.resumeGraphSave).not.toHaveBeenCalled()
    await choose(h.manager, 'cancel')
    expect(await closing).toBe('cancel')
    expect(h.fileManager.resumeGraphSave).toHaveBeenCalledWith(file)
  })

  it('keeps a Graph tab open until its review decision finishes', async () => {
    const h = setup({ files: [{ id: 1, path: '/graph/entry.md', graph: {}, dirty: false, reviewPending: true }] })
    expect(await h.manager.confirmFileClose(h.fileManager.openFiles[0])).toBe('cancel')
    expect(h.manager.closeConfirmFile.value).toBeNull()
    expect(h.fileManager.closeFile).not.toHaveBeenCalled()
  })

  it('cancels close when the dialog is cancelled or a manual save fails', async () => {
    const cancelled = setup()
    const first = cancelled.manager.onCloseTab(0)
    await choose(cancelled.manager, 'cancel')
    await expect(first).resolves.toBe(false)
    expect(cancelled.requestWindowClose).not.toHaveBeenCalled()

    const failed = setup({ saveResult: false })
    const second = failed.manager.onCloseTab(0)
    await choose(failed.manager, 'save')
    await expect(second).resolves.toBe(false)
    expect(failed.requestWindowClose).not.toHaveBeenCalled()
  })

  it('closes the last embedded tab without fabricating a replacement and emits empty', async () => {
    const h = setup({
      files: [{ id: 1, path: '/clean.md', dirty: false }],
      embedded: true,
    })

    await expect(h.manager.onCloseTab(0)).resolves.toBe(true)

    expect(h.fileManager.closeFile).toHaveBeenCalledWith(0, { ensureOne: false })
    expect(h.requestWindowClose).not.toHaveBeenCalled()
    expect(h.onEmpty).toHaveBeenCalledTimes(1)
  })

  it('closes the visible project tab while retaining hidden workspace tabs', async () => {
    const hidden = { id: 1, path: '/alpha/hidden.md', dirty: false }
    const visible = { id: 2, path: '/beta/visible.md', dirty: false }
    const h = setup({
      files: [hidden, visible],
      embedded: true,
      visibleIds: [2],
      activeIndex: 1,
    })

    await expect(h.manager.onCloseTab(0)).resolves.toBe(true)

    expect(h.fileManager.closeFile).toHaveBeenCalledWith(1, { ensureOne: false })
    expect(h.fileManager.openFiles).toEqual([hidden])
    expect(h.onEmpty).toHaveBeenCalledTimes(1)
  })

  it('cancels a pending discard if the project changes during confirmation', async () => {
    const visibleIds = reactive([1])
    const h = setup({
      files: [{ id: 1, path: '/alpha/a.md', dirty: true }, { id: 2, path: '/beta/b.md' }],
      visibleIds,
      embedded: true,
    })
    const closing = h.manager.onCloseTab(0)
    await nextTick()
    visibleIds[0] = 2
    h.activeFileIndex.value = 1
    h.manager.onCloseConfirm('discard')
    expect(await closing).toBe(false)
    expect(h.resumeAutoSave).toHaveBeenCalledWith(h.fileManager.openFiles[0])
    expect(h.fileManager.closeFile).not.toHaveBeenCalled()
    expect(h.onEmpty).not.toHaveBeenCalled()
  })

  it('maps visible reorder positions around retained hidden tabs', () => {
    const h = setup({
      files: [
        { id: 1, path: '/beta/one.md', dirty: false },
        { id: 2, path: '/alpha/hidden.md', dirty: false },
        { id: 3, path: '/beta/two.md', dirty: false },
      ],
      embedded: true,
      visibleIds: [1, 3],
    })

    h.manager.onReorderTab(0, 1)

    expect(h.fileManager.moveTab).toHaveBeenCalledWith(0, 2)
  })

  it('keeps a single-file proposal intact while Git review opens and returns', () => {
    const h = setup({ gitActive: true, diffActive: true })
    h.manager.onSelectTab(1)
    expect(h.gitReviewTabActive.value).toBe(true)
    expect(h.diffStore.deactivate).not.toHaveBeenCalled()

    h.manager.onSelectTab(0)
    expect(h.gitReviewTabActive.value).toBe(false)
    expect(h.diffStore.deactivate).not.toHaveBeenCalled()
    expect(h.fileManager.setActiveTab).toHaveBeenCalledWith(0)
  })

  it('maps a file drop onto a rendered tab to its source position', () => {
    const h = setup({
      files: [{ id: 1, path: '/work/one.html' }, { id: 2, path: '/work/two.html' }],
      renderedTabs: [{ id: 'rendered-2', type: 'html-preview', sourceFileId: 2 }],
    })
    h.manager.onReorderTab(0, 2)
    expect(h.fileManager.moveTab).toHaveBeenCalledWith(0, 1)
  })

  it('closes Git review without resolving proposal state', async () => {
    const h = setup({ gitActive: true, diffActive: true })
    await h.manager.onCloseTab(1)
    expect(h.gitReviewStore.deactivate).toHaveBeenCalledTimes(1)
    expect(h.diffStore.deactivate).not.toHaveBeenCalled()
  })

  it('moves a confirmed named file to Trash and removes its dirty buffer', async () => {
    const file = { id: 1, path: '/work/temp-note.md', dirty: true }
    const h = setup({ files: [file], embedded: true })

    expect(h.manager.requestDiscardFile(h.fileManager.openFiles[0])).toBe(true)
    expect(h.manager.discardConfirm.value).toEqual({ file, mode: 'trash' })
    await expect(h.manager.confirmDiscard()).resolves.toBe(true)

    expect(h.cancelAutoSave).toHaveBeenCalledWith(file)
    expect(h.flushEditorContent).toHaveBeenCalledWith({ bridge: 'flush' })
    expect(h.fileManager.waitForWorkspacePaths).toHaveBeenCalledWith([file.path])
    expect(h.trashWorkspaceEntries).toHaveBeenCalledWith([file.path])
    expect(h.fileManager.discardFile).toHaveBeenCalledWith(file, { ensureOne: false })
    expect(h.fileManager.openFiles).toEqual([])
    expect(h.onEmpty).toHaveBeenCalledTimes(1)
    expect(h.flushSession).toHaveBeenCalledTimes(1)
  })

  it('discards an untitled draft without calling the native Trash operation', async () => {
    const file = { id: 1, path: null, dirty: true }
    const h = setup({ files: [file], embedded: true })

    expect(h.manager.requestDiscardFile(file)).toBe(true)
    expect(h.manager.discardConfirmMode.value).toBe('draft')
    await expect(h.manager.confirmDiscard()).resolves.toBe(true)

    expect(h.fileManager.waitForWorkspacePaths).not.toHaveBeenCalled()
    expect(h.trashWorkspaceEntries).not.toHaveBeenCalled()
    expect(h.fileManager.openFiles).toEqual([])
  })

  it('keeps the file and resumes its autosave timer when Trash fails', async () => {
    const file = { id: 1, path: '/work/temp-note.md', dirty: true }
    const error = new Error('Trash is unavailable')
    const h = setup({ files: [file], embedded: true, trashError: error })

    h.manager.requestDiscardFile(file)
    await expect(h.manager.confirmDiscard()).resolves.toBe(false)

    expect(h.fileManager.openFiles).toEqual([file])
    expect(h.fileManager.discardFile).not.toHaveBeenCalled()
    expect(h.manager.discardError.value).toBe('Trash is unavailable')
    expect(h.resumeAutoSave).toHaveBeenCalledWith(file)
    expect(h.flushSession).not.toHaveBeenCalled()
  })

  it('does not open a discard dialog when the file lifecycle is blocked', () => {
    const h = setup({ discardMode: () => '' })

    expect(h.manager.requestDiscardFile(h.fileManager.openFiles[0])).toBe(false)
    expect(h.manager.discardConfirm.value).toBeNull()
  })

  it('saves an inactive or other-workspace dirty file explicitly without calling setActiveTab', async () => {
    const other = { id: 1, path: '/alpha/other.md', dirty: true }
    const active = { id: 2, path: '/beta/active.md', dirty: false }
    const h = setup({
      files: [other, active],
      embedded: true,
      visibleIds: [2],
      activeIndex: 1,
    })

    const closing = h.manager.confirmFileClose(h.fileManager.openFiles[0])
    await choose(h.manager, 'save')
    await expect(closing).resolves.toBe('saved')

    expect(h.fileManager.setActiveTab).not.toHaveBeenCalled()
    expect(h.saveCurrentFile).toHaveBeenCalledWith({
      source: 'manual',
      file: h.fileManager.openFiles[0],
    })
  })

  it('re-resolves the file index after close confirmation when openFiles shifts and bails out if removed', async () => {
    const first = { id: 1, path: '/a.md', dirty: false }
    const second = { id: 2, path: '/b.md', dirty: true }
    const third = { id: 3, path: '/c.md', dirty: false }
    const h = setup({
      files: [first, second, third],
      embedded: true,
      activeIndex: 1,
    })

    const closing = h.manager.onCloseTab(1)
    await nextTick()
    // Shift openFiles while the confirmation dialog is open.
    h.fileManager.openFiles.splice(0, 1)
    h.manager.onCloseConfirm('discard')
    await expect(closing).resolves.toBe(true)

    expect(h.fileManager.closeFile).toHaveBeenCalledWith(0, { ensureOne: true })
    expect(h.fileManager.openFiles.map(file => file.id)).toEqual([3])

    const fourth = { id: 4, path: '/d.md', dirty: true }
    const h2 = setup({
      files: [fourth, third],
      embedded: true,
      activeIndex: 0,
    })
    const closingRemoved = h2.manager.onCloseTab(0)
    await nextTick()
    h2.fileManager.openFiles.splice(0, 1)
    h2.manager.onCloseConfirm('discard')
    await expect(closingRemoved).resolves.toBe(false)
    expect(h2.fileManager.closeFile).not.toHaveBeenCalled()
    expect(h2.fileManager.openFiles.map(file => file.id)).toEqual([3])
  })
})
