import { ref, computed, watch } from 'vue'
import { basename } from '../../shared/utils/path.js'

export function useTabManagement({
  fileManager,
  diffStore,
  diffActive = computed(() => diffStore.active),
  displayTabs,
  activeTabId,
  reviewTabActive,
  gitReviewStore = null,
  gitReviewTabActive = ref(false),
  htmlPreviews = null,
  inlineAIState,
  activeFileIndex,
  flushEditorContent,
  saveCurrentFile,
  trashWorkspaceEntries = null,
  discardModeForFile = () => '',
  cancelAutoSave = () => {},
  resumeAutoSave = () => {},
  flushSession = async () => {},
  requestWindowClose,
  embedded = false,
  onEmpty,
}) {
  const closeConfirmFile = ref(null)
  let closeConfirmResolve = null
  const discardConfirm = ref(null)
  const discardPending = ref(false)
  const discardError = ref('')
  const arrivedTabIndex = ref(-1)

  // Record only the settled selection, not intermediate indexes during a move or close.
  const recentByWorkspace = new Map()
  const visibleIndexes = computed(() => new Map(displayTabs.value.map((tab, index) => [tab.id, index])))
  watch([() => fileManager.workspaceScope, activeTabId], ([scope, id]) => {
    if (!id) {
      recentByWorkspace.delete(scope)
      return
    }
    const recent = recentByWorkspace.get(scope) || []
    recentByWorkspace.set(scope, [id, ...recent.filter(other => other !== id && visibleIndexes.value.has(other))])
  }, { immediate: true, flush: 'post' })

  // Run synchronously after removal. Keep the normal fallback if no visited tab remains.
  function selectAfterClose(fallbackId) {
    const recent = recentByWorkspace.get(fileManager.workspaceScope)
    const id = recent?.find(candidate => visibleIndexes.value.has(candidate)) ?? fallbackId
    const index = visibleIndexes.value.get(id)
    // The closed document was already flushed. Do not publish the temporary fallback.
    if (index != null && activeTabId.value !== id) activateTab(index)
  }

  const closeConfirmFileName = computed(() => {
    const f = closeConfirmFile.value
    if (!f) return ''
    return f.graph?.draft?.title || f.graph?.node?.title || (f.path ? basename(f.path) : 'Untitled')
  })

  const discardConfirmFileName = computed(() => {
    const file = discardConfirm.value?.file
    return file?.path ? basename(file.path) : 'Untitled'
  })

  const discardConfirmMode = computed(() => discardConfirm.value?.mode || '')

  function onSelectTab(idx) {
    const tab = displayTabs.value[idx]
    if (!tab) return
    if (tab.type === 'file' || tab.type === 'html-preview') flushEditorContent({ bridge: 'flush' })
    activateTab(idx)
  }

  function activateTab(idx) {
    const tab = displayTabs.value[idx]
    if (tab.type === 'html-preview') {
      gitReviewTabActive.value = false
      reviewTabActive.value = false
      inlineAIState.value = null
      htmlPreviews.activeId.value = tab.id
      return
    }
    if (htmlPreviews) htmlPreviews.activeId.value = null
    if (tab.type === 'review') {
      gitReviewTabActive.value = false
      reviewTabActive.value = true
      diffStore.clearBatchFocus()
      return
    }
    if (tab.type === 'git-review') {
      reviewTabActive.value = false
      gitReviewTabActive.value = true
      return
    }
    const returningFromGit = gitReviewTabActive.value
    gitReviewTabActive.value = false
    reviewTabActive.value = false
    const fileIndex = tabFileIndex(tab, idx)
    if (diffActive.value && diffStore.isBatch) {
      fileManager.setActiveTab(fileIndex)
      const file = fileManager.openFiles[fileIndex]
      if (file?.path) diffStore.focusBatchFile(file.path)
      return
    }
    const file = fileManager.openFiles[fileIndex]
    const returnsToSingleReview = returningFromGit
      && diffActive.value
      && !diffStore.isBatch
      && file
      && (
        (diffStore.fileId != null && file.id === diffStore.fileId)
        || (diffStore.fileId == null && diffStore.filePath && file.path === diffStore.filePath)
      )
    if (returnsToSingleReview) {
      fileManager.setActiveTab(fileIndex)
      return
    }
    if (diffActive.value && !diffStore.isBatch) diffStore.deactivate()
    inlineAIState.value = null
    fileManager.setActiveTab(fileIndex)
  }

  async function onCloseTab(idx) {
    const tab = displayTabs.value[idx]
    if (!tab) return false
    if (tab.type === 'review') {
      diffStore.deactivate()
      reviewTabActive.value = false
      return
    }
    if (tab.type === 'git-review') {
      gitReviewStore?.deactivate?.()
      gitReviewTabActive.value = false
      return
    }

    const fileIndex = tabFileIndex(tab, idx)
    if (fileIndex === activeFileIndex.value) flushEditorContent({ bridge: 'flush' })

    const file = fileManager.openFiles[fileIndex]
    if (!file) return

    const decision = await confirmFileClose(file)
    if (decision === 'cancel') return false

    const currentIndex = fileManager.openFiles.indexOf(file)
    if (currentIndex < 0 || !visibleIndexes.value.has(file.id)) return false

    const visibleFileCount = displayTabs.value.filter(candidate => candidate.type === 'file' || candidate.type === 'html-preview').length
    if (visibleFileCount === 1) {
      if (!embedded && fileManager.openFiles.length === 1) {
        return await requestWindowClose?.({
          confirmedFiles: [file],
          discardedFiles: decision === 'discard' ? [file] : [],
        })
          ?? await closeEditorWindow()
      }
      if (embedded) {
        fileManager.closeFile(currentIndex, { ensureOne: false })
        onEmpty?.()
      } else {
        fileManager.closeFile(currentIndex)
      }
    } else {
      const wasActive = activeTabId.value === file.id
      fileManager.closeFile(currentIndex, { ensureOne: !htmlPreviews?.visibleEntries.value.length })
      if (wasActive) selectAfterClose()
    }
    return true
  }

  async function confirmFileClose(file) {
    if (file?.reviewPending) return 'cancel'
    const wasVisible = visibleIndexes.value.has(file.id)
    const pausedSave = cancelAutoSave(file)
    const resume = () => {
      fileManager.resumeGraphSave?.(file)
      if (pausedSave) resumeAutoSave(file)
    }
    fileManager.pauseGraphSave?.(file)
    try { await fileManager.waitForFile?.(file) }
    catch { /* Keep the existing confirmation available after a failed save. */ }
    if (!file?.dirty) { resume(); return 'clean' }
    const action = await showCloseConfirmation(file)
    if (action === 'cancel' || (wasVisible && !visibleIndexes.value.has(file.id))) {
      resume()
      return 'cancel'
    }
    if (action === 'save') {
      const index = fileManager.openFiles.indexOf(file)
      if (index < 0) {
        resume()
        return 'cancel'
      }
      try {
        return await saveCurrentFile({ source: 'manual', file }) ? 'saved' : 'cancel'
      } catch {
        return 'cancel'
      } finally {
        resume()
      }
    }
    return 'discard'
  }

  function showCloseConfirmation(file) {
    return new Promise(resolve => {
      closeConfirmFile.value = file
      closeConfirmResolve = resolve
    })
  }

  function onCloseConfirm(action) {
    closeConfirmFile.value = null
    if (closeConfirmResolve) {
      closeConfirmResolve(action)
      closeConfirmResolve = null
    }
  }

  function requestDiscardTab(idx) {
    const tab = displayTabs.value[idx]
    if (tab?.type !== 'file') return false
    const file = fileManager.openFiles[tabFileIndex(tab, idx)]
    return requestDiscardFile(file)
  }

  function requestDiscardFile(file) {
    const mode = discardModeForFile(file)
    if (!file || !mode) return false
    discardError.value = ''
    discardConfirm.value = { file, mode }
    return true
  }

  function cancelDiscard() {
    if (discardPending.value) return false
    discardConfirm.value = null
    discardError.value = ''
    return true
  }

  async function confirmDiscard() {
    const request = discardConfirm.value
    if (!request || discardPending.value) return false
    const { file, mode } = request
    const openIndex = fileManager.openFiles.indexOf(file)
    if (openIndex < 0) {
      cancelDiscard()
      return false
    }

    discardPending.value = true
    discardError.value = ''
    const wasActive = openIndex === activeFileIndex.value
    const autoSaveCancelled = cancelAutoSave(file)
    try {
      if (wasActive) {
        flushEditorContent({ bridge: 'flush' })
      }
      if (mode === 'trash') {
        if (typeof trashWorkspaceEntries !== 'function') {
          throw new Error('Moving files to the Trash is unavailable.')
        }
        await fileManager.waitForWorkspacePaths([file.path])
        await trashWorkspaceEntries([file.path])
      }

      const visibleFileCount = displayTabs.value.filter(tab => tab.type === 'file' || tab.type === 'html-preview').length
      const lastVisible = visibleFileCount === 1 && visibleIndexes.value.has(file.id)
      const selected = activeTabId.value === file.id
      if (selected) inlineAIState.value = null
      const removed = fileManager.discardFile(file, { ensureOne: !embedded && !htmlPreviews?.visibleEntries.value.length })
      if (removed && selected && visibleFileCount > 1) selectAfterClose()
      discardConfirm.value = null
      discardError.value = ''
      if (embedded && removed && lastVisible) onEmpty?.()
      await flushSession()
      return true
    } catch (error) {
      discardError.value = error instanceof Error
        ? error.message
        : String(error || (mode === 'trash'
          ? 'Could not move the file to the Trash.'
          : 'Could not discard the draft.'))
      if (autoSaveCancelled) resumeAutoSave(file)
      return false
    } finally {
      discardPending.value = false
    }
  }

  async function closeEditorWindow() {
    try {
      const { getCurrentWindow } = await import('@tauri-apps/api/window')
      await getCurrentWindow().close()
    } catch {
      window.close()
    }
  }

  function onNewFile() {
    if (htmlPreviews) htmlPreviews.activeId.value = null
    gitReviewTabActive.value = false
    flushEditorContent({ bridge: 'flush' })
    fileManager.newFile()
  }

  function onReorderTab(from, to) {
    const source = displayTabs.value[from]
    const dropped = displayTabs.value[to]
    const target = dropped?.type === 'html-preview'
      ? displayTabs.value.find(tab => tab.type === 'file' && tab.id === dropped.sourceFileId)
      : dropped
    if (source?.type !== 'file' || target?.type !== 'file') return
    flushEditorContent({ bridge: 'flush' })
    fileManager.moveTab(tabFileIndex(source, from), tabFileIndex(target, to))
  }

  return {
    closeConfirmFile,
    closeConfirmFileName,
    discardConfirm,
    discardConfirmFileName,
    discardConfirmMode,
    discardError,
    discardPending,
    arrivedTabIndex,
    onSelectTab,
    selectAfterClose,
    onCloseTab,
    confirmFileClose,
    requestDiscardTab,
    requestDiscardFile,
    cancelDiscard,
    confirmDiscard,
    onCloseConfirm,
    onNewFile,
    onReorderTab,
  }
}

function tabFileIndex(tab, displayIndex) {
  return Number.isInteger(tab?.fileIndex) ? tab.fileIndex : displayIndex
}
