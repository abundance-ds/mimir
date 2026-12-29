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
  // Empty means that only the active tab is selected. Never persist a group.
  const selectedTabIds = ref(new Set())
  let closingTabs = false

  const visibleIndexes = computed(() => new Map(displayTabs.value.map((tab, index) => [tab.id, index])))
  watch([() => fileManager.workspaceScope, activeTabId, visibleIndexes], ([scope, id, indexes], [previousScope]) => {
    const group = selectedTabIds.value
    if (group.size && (scope !== previousScope || !group.has(id) || [...group].some(key => !indexes.has(key)))) {
      clearTabSelection()
    }
  })

  // Record only the settled selection, not intermediate indexes during a move or close.
  const recentByWorkspace = new Map()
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

  function clearTabSelection() {
    if (selectedTabIds.value.size) selectedTabIds.value = new Set()
  }

  function onSelectTab(idx, gesture) {
    const tab = displayTabs.value[idx]
    if (!tab) return
    const anchor = visibleIndexes.value.get(activeTabId.value)
    if (gesture === 'range' && anchor != null) {
      const range = displayTabs.value.slice(Math.min(idx, anchor), Math.max(idx, anchor) + 1)
      selectedTabIds.value = new Set(range.length > 1 ? range.map(item => item.id) : [])
      return
    }
    if (gesture === 'toggle' && anchor != null) {
      const group = new Set(selectedTabIds.value).add(activeTabId.value)
      if (group.has(tab.id)) group.delete(tab.id)
      else group.add(tab.id)
      selectedTabIds.value = group.size > 1 ? group : new Set()
      // Keep the document open and the range anchor fixed unless it was deselected.
      if (group.size && !group.has(activeTabId.value)) {
        selectDocument(displayTabs.value.findIndex(item => group.has(item.id)))
      }
      return
    }
    clearTabSelection()
    selectDocument(idx)
  }

  function selectDocument(idx) {
    const tab = displayTabs.value[idx]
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

  async function onCloseTabs(ids) {
    if (closingTabs) return false
    const scope = fileManager.workspaceScope
    // Close views before their sources and the active document last. Snapshot ids,
    // not positions: a save dialog, preview replacement or move can change the list.
    const priority = tab => tab.type !== 'file' ? 0 : tab.id === activeTabId.value ? 2 : 1
    const targets = displayTabs.value.filter(tab => ids.has(tab.id)).sort((a, b) => priority(a) - priority(b))
    if (!targets.length) return false
    closingTabs = true
    let needsFlush = false
    try {
      for (const { id } of targets) {
        if (scope !== fileManager.workspaceScope) return false
        const index = visibleIndexes.value.get(id)
        if (index == null) continue
        if (!await onCloseTab(index)) return false
        // The standalone window guard flushes its own final snapshot, excluding
        // discarded drafts. Do not overwrite that snapshot with the last open file.
        needsFlush = !visibleIndexes.value.has(id)
      }
      return true
    } finally {
      closingTabs = false
      if (needsFlush) await flushSession()
    }
  }

  async function onCloseTab(idx) {
    const tab = displayTabs.value[idx]
    if (!tab) return false
    if (tab.type !== 'file') {
      const wasActive = activeTabId.value === tab.id
      const neighbor = displayTabs.value[idx - 1] || displayTabs.value[idx + 1]
      if (tab.type === 'html-preview') {
        htmlPreviews.close(tab.id)
      } else if (tab.type === 'review') {
        diffStore.deactivate()
        reviewTabActive.value = false
      } else if (tab.type === 'git-review') {
        gitReviewStore?.deactivate?.()
        gitReviewTabActive.value = false
      } else return false
      if (wasActive) selectAfterClose(neighbor?.id)
      if (!displayTabs.value.length) {
        if (embedded) onEmpty?.()
        else fileManager.newFile()
      }
      return true
    }

    const scope = fileManager.workspaceScope
    const fileIndex = tabFileIndex(tab, idx)
    const file = fileManager.openFiles[fileIndex]
    if (!file) return false
    if (fileIndex === activeFileIndex.value || file.meta?.scratchpad) flushEditorContent({ bridge: 'flush' })
    if (file.meta?.scratchpad && file.dirty && !await saveCurrentFile({ file })) return false
    if (scope !== fileManager.workspaceScope) return false

    const decision = await confirmFileClose(file)
    if (decision === 'cancel') return false

    const currentIndex = fileManager.openFiles.indexOf(file)
    if (currentIndex < 0 || scope !== fileManager.workspaceScope || !visibleIndexes.value.has(file.id)) return false

    if (displayTabs.value.length === 1) {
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
      const fallback = displayTabs.value.find(item => item.id !== tab.id)
      fileManager.closeFile(currentIndex, { ensureOne: displayTabs.value.every(item => item.type === 'file') })
      if (wasActive) selectAfterClose(activeTabId.value || fallback?.id)
    }
    return true
  }

  async function confirmFileClose(file) {
    if (file?.reviewPending) return 'cancel'
    const scope = fileManager.workspaceScope
    const wasVisible = visibleIndexes.value.has(file.id)
    const lostTarget = () => wasVisible && (scope !== fileManager.workspaceScope || !visibleIndexes.value.has(file.id))
    const pausedSave = cancelAutoSave(file)
    const resume = () => {
      fileManager.resumeGraphSave?.(file)
      if (pausedSave) resumeAutoSave(file)
    }
    fileManager.pauseGraphSave?.(file)
    try { await fileManager.waitForFile?.(file) }
    catch { /* Keep the existing confirmation available after a failed save. */ }
    if (lostTarget() || file.reviewPending) { resume(); return 'cancel' }
    if (!file?.dirty) { resume(); return 'clean' }
    const action = await showCloseConfirmation(file)
    if (action === 'cancel' || lostTarget() || file.reviewPending) {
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
    selectedTabIds,
    clearTabSelection,
    onSelectTab,
    onCloseTabs,
    onCloseTab,
    confirmFileClose,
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
