import { computed, ref } from 'vue'
import { defineStore } from 'pinia'
import {
  loadGitFileDiff,
  loadGitReviewChanges,
  describeGitReviewError,
  normalizeGitScope,
  stageGitFile,
  unstageGitFile,
} from '../services/gitReview.js'
import { managedProjectStatus } from '../services/managedRepositories.js'

export const useGitReviewStore = defineStore('gitReview', () => {
  const workspacePath = ref('')
  const changes = ref([])
  const managedStatus = ref(null)
  const scope = ref('all')
  const changesLoading = ref(false)
  const changesError = ref('')
  const repositoryState = ref('idle')
  const active = ref(false)
  const loading = ref(false)
  const actionBusy = ref(false)
  const error = ref('')
  const notice = ref('')
  const review = ref(null)
  const requestedFile = ref('')
  let changesRequest = 0
  let managedRequest = 0
  let reviewRequest = 0
  let inFlightChanges = null
  let inFlightChangesPath = ''
  let inFlightManaged = null
  let inFlightManagedPath = ''
  let scheduledRefreshTimer = null

  const visibleChanges = computed(() => changes.value.filter(change => (
    scope.value === 'all'
      || (scope.value === 'staged' ? change.staged : change.unstaged)
  )))
  const stagedCount = computed(() => changes.value.filter(change => change.staged).length)
  const unstagedCount = computed(() => changes.value.filter(change => change.unstaged).length)
  const conflictCount = computed(() => changes.value.filter(change => change.conflicted).length)
  const currentChange = computed(() => {
    const path = review.value?.path || requestedFile.value
    return path ? changes.value.find(change => change.path === path) || null : null
  })

  async function openWorkspace(path, { force = false } = {}) {
    const next = String(path || '').trim()
    if (!next) {
      clearWorkspace()
      return []
    }
    if (workspacePath.value !== next) {
      clearScheduledRefresh()
      workspacePath.value = next
      changes.value = []
      managedStatus.value = null
      scope.value = 'all'
      repositoryState.value = 'idle'
      inFlightChanges = null
      inFlightChangesPath = ''
      inFlightManaged = null
      inFlightManagedPath = ''
      deactivate()
    } else if (inFlightChanges && inFlightChangesPath === next) {
      void refreshManagedStatus()
      return inFlightChanges
    } else if (!force && (changes.value.length || repositoryState.value === 'ready' || repositoryState.value === 'not-repository')) {
      return changes.value
    }
    return refreshChanges()
  }

  async function refreshManagedStatus({ force = false } = {}) {
    const path = workspacePath.value
    if (!path) {
      managedStatus.value = null
      return null
    }
    if (!force && inFlightManaged && inFlightManagedPath === path) {
      return inFlightManaged
    }
    const request = ++managedRequest
    const promise = Promise.resolve()
      .then(() => managedProjectStatus(path))
      .then((status) => {
        if (request === managedRequest && path === workspacePath.value) {
          managedStatus.value = status ?? null
        }
        return managedStatus.value
      })
      .catch(() => {
        if (request === managedRequest && path === workspacePath.value) {
          managedStatus.value = null
        }
        return null
      })
      .finally(() => {
        if (inFlightManaged === promise) {
          inFlightManaged = null
          inFlightManagedPath = ''
        }
      })
    inFlightManaged = promise
    inFlightManagedPath = path
    return promise
  }

  async function refreshChanges({ force = false } = {}) {
    const path = workspacePath.value
    if (!path) return []
    if (!force && inFlightChanges && inFlightChangesPath === path) {
      return inFlightChanges
    }
    clearScheduledRefresh()
    const request = ++changesRequest
    changesLoading.value = true
    changesError.value = ''
    repositoryState.value = 'loading'
    void refreshManagedStatus({ force })
    const promise = (async () => {
      try {
        const result = await loadGitReviewChanges(path)
        if (request !== changesRequest || path !== workspacePath.value) return changes.value
        changes.value = result
        repositoryState.value = 'ready'
        if (review.value && !result.some(change => change.path === review.value.path)) {
          deactivate()
        }
        return result
      } catch (cause) {
        if (request === changesRequest && path === workspacePath.value) {
          const failure = describeGitReviewError(cause)
          changes.value = []
          repositoryState.value = failure.kind
          changesError.value = failure.kind === 'error' ? failure.message : ''
        }
        return []
      } finally {
        if (request === changesRequest) changesLoading.value = false
        if (inFlightChanges === promise) {
          inFlightChanges = null
          inFlightChangesPath = ''
        }
      }
    })()
    inFlightChanges = promise
    inFlightChangesPath = path
    return promise
  }

  function clearScheduledRefresh() {
    if (scheduledRefreshTimer !== null) {
      clearTimeout(scheduledRefreshTimer)
      scheduledRefreshTimer = null
    }
  }

  function scheduleRefresh(delay = 180) {
    if (!workspacePath.value) return
    clearScheduledRefresh()
    scheduledRefreshTimer = setTimeout(() => {
      scheduledRefreshTimer = null
      void refreshChanges({ force: true })
    }, delay)
  }

  async function setScope(next) {
    scope.value = normalizeGitScope(next)
    if (!review.value) return
    const change = changes.value.find(candidate => candidate.path === review.value.path)
    const visible = change && (
      scope.value === 'all'
      || (scope.value === 'staged' ? change.staged : change.unstaged)
    )
    if (visible) await reviewFile(change.path, { scope: scope.value })
    else deactivate()
  }

  async function reviewFile(file, options = {}) {
    const path = String(options.workspacePath || workspacePath.value || '').trim()
    const nextScope = normalizeGitScope(options.scope || scope.value)
    if (path && workspacePath.value !== path) await openWorkspace(path, { force: true })
    const request = ++reviewRequest
    requestedFile.value = String(file || '')
    active.value = true
    loading.value = true
    error.value = ''
    notice.value = ''
    try {
      const value = await loadGitFileDiff(workspacePath.value, file, nextScope)
      if (request !== reviewRequest) return null
      review.value = value
      scope.value = nextScope
      return value
    } catch (cause) {
      if (request === reviewRequest) {
        review.value = null
        error.value = message(cause)
      }
      return null
    } finally {
      if (request === reviewRequest) loading.value = false
    }
  }

  async function stageCurrent() {
    return mutateCurrent('stage')
  }

  async function unstageCurrent() {
    return mutateCurrent('unstage')
  }

  async function mutateCurrent(action) {
    const current = review.value
    if (!current || actionBusy.value) return false
    actionBusy.value = true
    error.value = ''
    notice.value = ''
    try {
      const mutation = {
        workspacePath: workspacePath.value,
        file: current.path,
        scope: current.scope,
        expectedSnapshot: current.snapshot,
      }
      if (action === 'stage') await stageGitFile(mutation)
      else await unstageGitFile(mutation)
      await refreshChanges({ force: true })
      const changed = changes.value.find(candidate => candidate.path === current.path)
      const staysVisible = changed && (
        scope.value === 'all'
        || (scope.value === 'staged' ? changed.staged : changed.unstaged)
      )
      if (staysVisible) await reviewFile(current.path, { scope: scope.value })
      else deactivate({ keepNotice: true })
      notice.value = action === 'stage'
        ? 'Staged. This file is ready for your next commit.'
        : 'Unstaged. The working file did not change.'
      return true
    } catch (cause) {
      error.value = message(cause)
      return false
    } finally {
      actionBusy.value = false
    }
  }

  function deactivate({ keepNotice = false } = {}) {
    reviewRequest += 1
    active.value = false
    loading.value = false
    error.value = ''
    review.value = null
    requestedFile.value = ''
    if (!keepNotice) notice.value = ''
  }

  function clearWorkspace() {
    clearScheduledRefresh()
    changesRequest += 1
    managedRequest += 1
    inFlightChanges = null
    inFlightChangesPath = ''
    inFlightManaged = null
    inFlightManagedPath = ''
    workspacePath.value = ''
    changes.value = []
    managedStatus.value = null
    changesLoading.value = false
    changesError.value = ''
    repositoryState.value = 'idle'
    scope.value = 'all'
    deactivate()
  }

  return {
    workspacePath,
    changes,
    managedStatus,
    scope,
    changesLoading,
    changesError,
    repositoryState,
    active,
    loading,
    actionBusy,
    error,
    notice,
    review,
    requestedFile,
    visibleChanges,
    stagedCount,
    unstagedCount,
    conflictCount,
    currentChange,
    openWorkspace,
    refreshChanges,
    refreshManagedStatus,
    scheduleRefresh,
    setScope,
    reviewFile,
    stageCurrent,
    unstageCurrent,
    deactivate,
    clearWorkspace,
  }
})

function message(error) {
  return error instanceof Error ? error.message : String(error || 'Git review failed.')
}
