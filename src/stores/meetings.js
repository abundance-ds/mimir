import { computed, ref } from 'vue'
import { defineStore } from 'pinia'
import {
  clearMeetingsApiKey,
  decideMeetingKgProposal,
  deleteMeeting,
  deleteMeetingModel,
  dismissMeetingCandidate,
  exportMeeting,
  exportMeetingToFinder,
  fileMeetingToGraph,
  installMeetingModel,
  issueMeetingStartConsent,
  listenToMeetingAudioTestEvents,
  listenToMeetingEvents,
  loadMeetingMicrophones,
  loadMeetingLibraryPage,
  loadMeeting,
  loadMeetingSnapshot,
  loadMeetingTranscriptPage,
  openMeetingSystemAudioSettings,
  prepareMeeting,
  requestMeetingMicrophonePermission,
  requestMeetingSystemAudioPermission,
  retranscribeMeeting,
  retryMeetingJob,
  runMeetingSummary,
  searchMeetingLibrary,
  setMeetingMicMuted,
  setMeetingsApiKey,
  signalMeetingStop,
  startMeeting,
  startMeetingAudioTest,
  stopMeetingAudioTest,
  stopMeeting,
  showMeetingFiles,
  updateMeeting,
  updateMeetingsConfig,
} from '../services/meetings.js'

export const useMeetingsStore = defineStore('meetings', () => {
  const revision = ref(0)
  const meetings = ref([])
  const meetingsTruncated = ref(false)
  const nextMeetingsBefore = ref(null)
  const transcriptWindows = ref({})
  const candidates = ref([])
  const config = ref(defaultConfig())
  const permissions = ref({ microphone: 'unknown', systemAudio: 'unknown' })
  const audioCheck = ref(null)
  const microphoneCatalog = ref({
    selectedDeviceId: null,
    selectedAvailable: true,
    effectiveDeviceId: null,
    fallbackReason: null,
    devices: [],
  })
  const audioTestId = ref(null)
  const searchResults = ref([])
  const searchQuery = ref('')
  const models = ref([])
  const selectedId = ref('')
  const requestedMeetingId = ref('')
  const activeMeetingId = ref(null)
  const loaded = ref(false)
  const loading = ref(false)
  const loadError = ref('')
  const error = ref('')
  const pending = ref({})
  const notesConflicts = ref({})
  let unlisten = null
  let unlistenAudioTest = null
  let initializing = null
  let initializeGeneration = 0
  let refreshQueued = false
  let transcriptRefreshTimer = null
  let configMutationTail = Promise.resolve()
  let queuedConfigMutations = 0
  let searchGeneration = 0
  let stopRequestedMeetingId = ''
  let stopToken = 0
  const transcriptRefreshIds = new Set()
  const deletedMeetingIds = new Set()
  const meetingDrafts = new Map()
  const meetingDraftFlushTails = new Map()
  const meetingMutationTails = new Map()

  const selectedMeeting = computed(() => {
    const meeting = meetingRecord(selectedId.value)
      || meetings.value.find(meeting => meeting.id === activeMeetingId.value)
      || meetings.value[0]
      || null
    if (!meeting) return null
    return withTranscriptWindow(meeting, transcriptWindows.value[meeting.id])
  })
  const activeMeeting = computed(() => (
    withTranscriptWindow(
      meetings.value.find(meeting => meeting.id === activeMeetingId.value) || null,
      transcriptWindows.value[activeMeetingId.value],
    )
  ))
  const recording = computed(() => activeMeeting.value?.lifecycle === 'capturing')
  const stopping = computed(() => (
    ['stopping', 'finalizing'].includes(activeMeeting.value?.lifecycle)
  ))
  const elapsedMs = computed(() => {
    const active = activeMeeting.value
    if (!active?.startedAt) return 0
    if (!recording.value) return active.durationMs
    const runStartedAt = Date.parse(active.recordingStartedAt || active.startedAt)
    return active.durationMs + Math.max(0, Date.now() - runStartedAt)
  })
  const audioTesting = computed(() => Boolean(audioTestId.value))
  const kgOffer = computed(() => meetings.value.find(
    meeting => meeting.kgState === 'awaiting-decision',
  ) || null)

  async function initialize() {
    if (loaded.value) return
    if (initializing) return initializing
    const generation = ++initializeGeneration
    initializing = (async () => {
      error.value = ''
      let cleanup = null
      try {
        // Events are notifications, not a queue. Install first, then reconcile
        // with the authoritative native snapshot.
        if (!unlisten) {
          cleanup = await listenToMeetingEvents(onEvent)
          if (generation !== initializeGeneration) {
            cleanup?.()
            return
          }
          unlisten = cleanup
        }
        await refresh(generation)
      } catch (cause) {
        if (cleanup) {
          cleanup()
          if (unlisten === cleanup) unlisten = null
        }
        if (generation === initializeGeneration) {
          loadError.value = message(cause)
          error.value = message(cause)
        }
        throw cause
      } finally {
        if (generation === initializeGeneration) initializing = null
      }
    })()
    return initializing
  }

  async function refresh(generation = initializeGeneration) {
    if (loading.value) {
      refreshQueued = true
      return
    }
    loading.value = true
    try {
      const snapshot = await loadMeetingSnapshot()
      if (generation !== initializeGeneration) return
      applySnapshot(snapshot)
      loadError.value = ''
      error.value = ''
      loaded.value = true
      // History detail is secondary to the recorder. Do not hold the usable
      // Scribe surface behind transcript I/O; hydrate the selected/live detail
      // independently once the authoritative recorder state is visible.
      void refreshVisibleTranscripts()
    } catch (cause) {
      if (generation === initializeGeneration) {
        loadError.value = message(cause)
        error.value = message(cause)
      }
      throw cause
    } finally {
      loading.value = false
      if (refreshQueued && generation === initializeGeneration) {
        refreshQueued = false
        void refresh().catch(() => {})
      }
    }
  }

  async function start(request) {
    if (activeMeeting.value || pending.value.start) {
      throw new Error('A meeting is already active.')
    }
    return runPending('start', async () => {
      if (!['granted', 'development-host'].includes(permissions.value.microphone)) {
        applySnapshot(await requestMeetingMicrophonePermission())
      }
      if (['not-determined', 'unknown'].includes(permissions.value.systemAudio)) {
        applySnapshot(await requestMeetingSystemAudioPermission())
      }
      const candidate = request?.candidateId
        ? candidates.value.find(value => value.id === request.candidateId)
        : null
      if (request?.candidateId && !candidate) {
        throw new Error('The selected meeting suggestion is no longer available.')
      }
      const custom = config.value.transcriptionMode === 'custom'
      const consent = await issueMeetingStartConsent({
        candidateId: candidate?.id,
        candidateAppName: candidate?.appName,
        continueMeetingId: request?.continueMeetingId,
        transcriptionMode: config.value.transcriptionMode,
        destination: custom ? config.value.customUrl : null,
        model: custom ? config.value.customModel : config.value.localModel,
      })
      const snapshot = await startMeeting({
        ...request,
        requestId: consent.requestId,
        consentToken: consent.token,
      })
      applySnapshot(snapshot)
      if (snapshot.activeMeetingId) selectedId.value = snapshot.activeMeetingId
      if (snapshot.startProjection) queueRefresh()
      void refreshVisibleTranscripts()
      return activeMeeting.value
    })
  }

  async function prepare(request = {}) {
    if (activeMeeting.value || pending.value.prepare) {
      throw new Error('A meeting is already active.')
    }
    return runPending('prepare', async () => {
      const before = new Set(meetings.value.map(meeting => meeting.id))
      applySnapshot(await prepareMeeting(request))
      const prepared = meetings.value.find(meeting => !before.has(meeting.id) && meeting.lifecycle === 'arming')
        || meetings.value.find(meeting => meeting.lifecycle === 'arming')
        || null
      if (prepared) selectedId.value = prepared.id
      return prepared
    })
  }

  async function dismissCandidate(id) {
    return runPending(`candidate:${id}`, async () => {
      applySnapshot(await dismissMeetingCandidate(id))
      return true
    })
  }

  async function stop() {
    const active = activeMeeting.value
    if (!active || pending.value.stop) return null
    const token = ++stopToken
    pending.value = { ...pending.value, stop: true }
    error.value = ''
    return (async () => {
      stopRequestedMeetingId = active.id
      const stoppedAt = new Date().toISOString()
      const durationMs = elapsedMs.value
      meetings.value = meetings.value.map(meeting => (
        meeting.id === active.id
          ? {
              ...meeting,
              lifecycle: 'finalizing',
              stoppedAt,
              durationMs,
            }
          : meeting
      ))
      activeMeetingId.value = null
      selectedId.value = active.id
      try {
        await signalMeetingStop(active.id)
        const stopped = stopMeeting(active.id)
        void flushMeetingDraft(active.id).catch(cause => {
          if (!deletedMeetingIds.has(active.id)) error.value = message(cause)
        })
        applySnapshot(await stopped)
        void refreshVisibleTranscripts()
        return selectedMeeting.value
      } catch (cause) {
        if (deletedMeetingIds.has(active.id)) return null
        // Restore native authority if capture could not stop. The optimistic
        // projection must never conceal a recorder that is still active.
        if (token === stopToken) stopRequestedMeetingId = ''
        error.value = message(cause)
        await refresh().catch(() => undefined)
        throw cause
      } finally {
        if (token === stopToken) {
          stopRequestedMeetingId = ''
          const next = { ...pending.value }
          delete next.stop
          pending.value = next
        }
      }
    })()
  }

  async function setMicMuted(muted) {
    const active = activeMeeting.value
    if (!active) throw new Error('No meeting is being recorded.')
    return runPending('mic', async () => {
      applySnapshot(await setMeetingMicMuted(active.id, muted))
      return activeMeeting.value
    })
  }

  async function saveMeeting(id, patch) {
    const previous = meetingMutationTails.get(id) || Promise.resolve()
    const operation = previous.catch(() => {}).then(() => (
      deletedMeetingIds.has(id) ? null : runPending(`update:${id}`, async () => {
        let snapshot
        try {
          snapshot = await updateMeeting(id, patch)
        } catch (cause) {
          if (deletedMeetingIds.has(id)) return null
          throw cause
        }
        if (deletedMeetingIds.has(id)) return null
        applySnapshot(snapshot)
        if (Object.hasOwn(patch, 'summary') && transcriptWindows.value[id]) {
          setTranscriptWindow(id, {
            ...transcriptWindows.value[id],
            summary: patch.summary,
            summaryLoaded: true,
          })
        }
        return snapshot.meetings.find(meeting => meeting.id === id) || null
      })
    ))
    meetingMutationTails.set(id, operation)
    try {
      return await operation
    } finally {
      if (meetingMutationTails.get(id) === operation) meetingMutationTails.delete(id)
    }
  }

  function stageMeetingPatch(id, patch = {}) {
    const meetingId = String(id || '').trim()
    if (!meetingId || deletedMeetingIds.has(meetingId)) return
    const previous = meetingDrafts.get(meetingId) || {}
    const baseRevision = previous.expectedNotesRevision ?? patch.expectedNotesRevision ?? meetingRecord(meetingId)?.notesRevision
    meetingDrafts.set(meetingId, {
      ...previous,
      ...patch,
      ...(Object.hasOwn(patch, 'notes') && baseRevision != null ? { expectedNotesRevision: baseRevision } : {}),
    })
  }

  function meetingDraft(id) {
    return meetingDrafts.get(id) || {}
  }

  function resolveNotesConflict(id, keepDraft) {
    const saved = notesConflicts.value[id]
    const draft = meetingDrafts.get(id)
    if (!saved || !draft) return
    meetingDrafts.set(id, {
      ...draft,
      notes: keepDraft ? draft.notes : saved.notes,
      expectedNotesRevision: saved.notesRevision,
    })
    const next = { ...notesConflicts.value }
    delete next[id]
    notesConflicts.value = next
  }

  function stageMeetingNotes(id, notes) {
    stageMeetingPatch(id, { notes: String(notes ?? '') })
  }

  async function flushMeetingDraft(id) {
    const meetingId = String(id || '').trim()
    if (!meetingId || !meetingDrafts.has(meetingId)) return null
    const previous = meetingDraftFlushTails.get(meetingId) || Promise.resolve()
    const operation = previous.catch(() => {}).then(async () => {
      let result = null
      while (meetingDrafts.has(meetingId)) {
        if (notesConflicts.value[meetingId]) throw new Error('Notes changed. Choose which notes to keep.')
        const patch = meetingDrafts.get(meetingId)
        try {
          result = await saveMeeting(meetingId, patch)
        } catch (cause) {
          if (String(cause).includes('notes_conflict:')) {
            const saved = await loadMeeting(meetingId)
            if (!deletedMeetingIds.has(meetingId)) {
              notesConflicts.value = { ...notesConflicts.value, [meetingId]: saved }
            }
          }
          throw cause
        }
        if (meetingDrafts.get(meetingId) === patch) meetingDrafts.delete(meetingId)
        else if (meetingDrafts.has(meetingId) && Object.hasOwn(patch, 'notes') && result?.notesRevision) {
          const next = meetingDrafts.get(meetingId)
          meetingDrafts.set(meetingId, { ...next, expectedNotesRevision: result.notesRevision })
        }
      }
      return result
    })
    meetingDraftFlushTails.set(meetingId, operation)
    try {
      return await operation
    } finally {
      if (meetingDraftFlushTails.get(meetingId) === operation) {
        meetingDraftFlushTails.delete(meetingId)
      }
    }
  }

  function flushMeetingNotes(id) {
    return flushMeetingDraft(id)
  }

  async function decideKg(id, decision) {
    return runPending(`kg:${id}`, async () => {
      applySnapshot(await decideMeetingKgProposal(id, decision))
      return meetings.value.find(meeting => meeting.id === id) || null
    })
  }

  async function retryJob(id, kind) {
    return runPending(`retry:${id}:${kind}`, async () => {
      applySnapshot(await retryMeetingJob(id, kind))
      return meetings.value.find(meeting => meeting.id === id) || null
    })
  }

  async function runSummary(id, request) {
    return runPending(`summary:${id}`, async () => {
      applySnapshot(await runMeetingSummary(id, request))
      return meetings.value.find(meeting => meeting.id === id) || null
    })
  }

  async function fileToGraph(request) {
    const id = request.meetingId
    if (pending.value[`file:${id}`]) return null
    return runPending(`file:${id}`, async () => {
      await flushMeetingDraft(id)
      const node = await fileMeetingToGraph(request)
      const linked = meeting => meeting.id === id ? { ...meeting, graphNodeId: node.id } : meeting
      meetings.value = meetings.value.map(linked)
      searchResults.value = searchResults.value.map(hit => ({ ...hit, meeting: linked(hit.meeting) }))
      return node
    })
  }

  async function retranscribe(id) {
    return runPending(`retranscribe:${id}`, async () => {
      applySnapshot(await retranscribeMeeting(id))
      return meetings.value.find(meeting => meeting.id === id) || null
    })
  }

  async function remove(id, mode = 'all') {
    return runPending(`delete:${id}`, async () => {
      if (mode === 'all') {
        deletedMeetingIds.add(id)
        meetingDrafts.delete(id)
        const conflicts = { ...notesConflicts.value }
        delete conflicts[id]
        notesConflicts.value = conflicts
        meetings.value = meetings.value.filter(meeting => meeting.id !== id)
        searchResults.value = searchResults.value.filter(hit => hit.meeting?.id !== id)
        if (selectedId.value === id) selectedId.value = meetings.value[0]?.id || ''
        pruneTranscriptWindows()
      }
      try {
        applySnapshot(await deleteMeeting(id, mode))
        return true
      } catch (cause) {
        // Re-read authority on a rejected request. Restoring a saved array
        // could also resurrect other meetings deleted in the meantime.
        if (mode === 'all') deletedMeetingIds.delete(id)
        await refresh().catch(() => undefined)
        throw cause
      }
    })
  }

  async function exportRecord(id, format = 'markdown') {
    return runPending(`export:${id}:${format}`, () => exportMeeting(id, format))
  }

  async function revealFiles(id) {
    return runPending(`export:${id}:files`, () => showMeetingFiles(id))
  }

  async function exportToFinder(id, format) {
    return runPending(`export:${id}:${format}`, () => exportMeetingToFinder(id, format))
  }

  function saveConfig(patch) {
    const queuedPatch = { ...patch }
    queuedConfigMutations += 1
    pending.value = { ...pending.value, config: true }
    const operation = configMutationTail.then(async () => {
      error.value = ''
      try {
        applySnapshot(await updateMeetingsConfig(queuedPatch))
        if (Object.hasOwn(queuedPatch, 'microphoneDeviceId')) {
          void refreshMicrophones()
        }
        return config.value
      } catch (cause) {
        error.value = message(cause)
        throw cause
      }
    })
    configMutationTail = operation.catch(() => undefined)
    return operation.finally(() => {
      queuedConfigMutations -= 1
      if (queuedConfigMutations > 0) return
      const nextPending = { ...pending.value }
      delete nextPending.config
      pending.value = nextPending
    })
  }

  async function openSystemAudioSettings() {
    return runPending('system-audio-settings', async () => {
      await openMeetingSystemAudioSettings()
      return true
    })
  }

  async function requestSystemAudioPermission() {
    return runPending('system-audio-permission', async () => {
      applySnapshot(await requestMeetingSystemAudioPermission())
      return permissions.value.systemAudio
    })
  }

  async function requestMicrophonePermission() {
    return runPending('microphone-permission', async () => {
      applySnapshot(await requestMeetingMicrophonePermission())
      return permissions.value.microphone
    })
  }

  async function checkAudio() {
    return runPending('audio-check', async () => {
      if (audioTestId.value) {
        const id = audioTestId.value
        await stopMeetingAudioTest(id)
        audioTestId.value = null
        return audioCheck.value
      }
      if (!unlistenAudioTest) {
        unlistenAudioTest = await listenToMeetingAudioTestEvents(onAudioTestEvent)
      }
      audioCheck.value = {
        state: 'running',
        microphone: { state: 'no-data', level: 0, error: null },
        systemAudio: { state: 'no-data', level: 0, error: null },
      }
      const started = await startMeetingAudioTest()
      audioTestId.value = started.testId
      return audioCheck.value
    })
  }

  async function refreshMicrophones() {
    try {
      microphoneCatalog.value = await loadMeetingMicrophones()
      return microphoneCatalog.value
    } catch (cause) {
      error.value = message(cause)
      throw cause
    }
  }

  function onAudioTestEvent(event) {
    if (!event?.testId) return
    if (audioTestId.value && event.testId !== audioTestId.value) return
    if (event.state === 'stopped') {
      audioTestId.value = null
      return
    }
    audioTestId.value ||= event.testId
    audioCheck.value = event
  }

  async function search(query) {
    const normalized = String(query || '').trim()
    const generation = ++searchGeneration
    searchQuery.value = normalized
    if ([...normalized].length < 3) {
      searchResults.value = []
      return []
    }
    pending.value = { ...pending.value, search: true }
    try {
      const results = await searchMeetingLibrary(normalized)
      if (generation === searchGeneration && searchQuery.value === normalized) {
        searchResults.value = results.filter(hit => !deletedMeetingIds.has(hit.meeting?.id))
      }
      return results
    } catch (cause) {
      if (generation === searchGeneration) error.value = message(cause)
      throw cause
    } finally {
      if (generation === searchGeneration) {
        const nextPending = { ...pending.value }
        delete nextPending.search
        pending.value = nextPending
      }
    }
  }

  function clearSearch() {
    searchGeneration += 1
    searchQuery.value = ''
    searchResults.value = []
    const nextPending = { ...pending.value }
    delete nextPending.search
    pending.value = nextPending
  }

  async function saveApiKey(value) {
    return runPending('api-key', async () => {
      applySnapshot(await setMeetingsApiKey(value))
      return config.value.apiKeyConfigured
    })
  }

  async function clearApiKey() {
    return runPending('api-key', async () => {
      applySnapshot(await clearMeetingsApiKey())
      return config.value.apiKeyConfigured
    })
  }

  async function installModel(id) {
    return runPending(`model:${id}`, async () => {
      applySnapshot(await installMeetingModel(id))
      return models.value.find(model => model.id === id) || null
    })
  }

  async function deleteModel(id) {
    return runPending(`model:${id}`, async () => {
      applySnapshot(await deleteMeetingModel(id))
      return true
    })
  }

  function select(id) {
    if (!meetingRecord(id)) return
    selectedId.value = id
    pruneTranscriptWindows()
    void refreshTranscript(id).catch(() => {})
  }

  async function hydrateMeeting(id) {
    const meetingId = String(id || '').trim()
    if (!meetingId) throw new Error('Meeting id is required.')
    return runPending(`detail:${meetingId}`, async () => {
      const meeting = await loadMeeting(meetingId)
      if (deletedMeetingIds.has(meetingId)) return null
      meetings.value = [meeting, ...meetings.value.filter(candidate => candidate.id !== meetingId)]
      selectedId.value = meetingId
      pruneTranscriptWindows()
      return meeting
    })
  }

  async function requestOpen(id) {
    const meetingId = String(id || '').trim()
    if (!meetingId) throw new Error('Meeting id is required.')
    // Finish the initial library read before adding an older linked meeting.
    await initialize()
    const meeting = await hydrateMeeting(meetingId)
    requestedMeetingId.value = meetingId
    void refreshTranscript(meetingId).catch(() => {})
    return meeting
  }

  function clearOpenRequest(id = '') {
    if (!id || requestedMeetingId.value === id) requestedMeetingId.value = ''
  }

  function applySnapshot(snapshot) {
    if (!snapshot || snapshot.revision < revision.value) return false
    revision.value = snapshot.revision
    if (stopRequestedMeetingId && snapshot.activeMeetingId !== stopRequestedMeetingId
      && snapshot.meetings.some(meeting => meeting.id === stopRequestedMeetingId
        && !['capturing', 'stopping'].includes(meeting.lifecycle))) {
      stopRequestedMeetingId = ''
      const next = { ...pending.value }
      delete next.stop
      pending.value = next
    }
    const stoppingId = stopRequestedMeetingId
    const visibleMeetings = snapshot.meetings.filter(meeting => !deletedMeetingIds.has(meeting.id))
    const projectedMeetings = stoppingId
      ? visibleMeetings.map(meeting => (
          meeting.id === stoppingId && meeting.lifecycle === 'capturing'
            ? { ...meeting, lifecycle: 'finalizing' }
            : meeting
        ))
      : visibleMeetings
    if (snapshot.startProjection) {
      const projectedIds = new Set(projectedMeetings.map(meeting => meeting.id))
      meetings.value = [
        ...projectedMeetings,
        ...meetings.value.filter(meeting => !projectedIds.has(meeting.id)),
      ]
    } else {
      meetings.value = projectedMeetings
      meetingsTruncated.value = snapshot.meetingsTruncated
      nextMeetingsBefore.value = snapshot.nextMeetingsBefore
    }
    candidates.value = snapshot.candidates
    config.value = snapshot.config
    permissions.value = snapshot.permissions
    models.value = snapshot.models
    activeMeetingId.value = snapshot.activeMeetingId === stoppingId
      ? null
      : snapshot.activeMeetingId
    if (!meetingRecord(selectedId.value)) {
      selectedId.value = snapshot.activeMeetingId || meetings.value[0]?.id || ''
    }
    pruneTranscriptWindows()
    // A later healthy native projection must clear a stale diagnostic. The
    // previous behavior made normal transient states (notably detector enable)
    // survive indefinitely as a blocking global error.
    error.value = snapshot.diagnostic || ''
    return true
  }

  function dismissError() {
    error.value = ''
  }

  function onEvent(event) {
    const kind = String(event?.kind || '').toLowerCase()
    if (
      event?.meetingId
      && kind === 'transcript'
    ) {
      queueTranscriptRefresh(event.meetingId)
      return
    }
    if (event?.refresh) {
      queueRefresh()
      return
    }
    if (!event || event.revision <= revision.value) return
    if (event.snapshot) {
      applySnapshot(event.snapshot)
      loadError.value = ''
      loaded.value = true
      return
    }
    // Coalesce high-frequency notifications into one authoritative read.
    queueRefresh()
  }

  function queueRefresh() {
    refreshQueued = true
    queueMicrotask(() => {
      if (!refreshQueued) return
      refreshQueued = false
      void refresh().catch(() => {})
    })
  }

  async function refreshVisibleTranscripts() {
    const ids = new Set([selectedId.value, activeMeetingId.value].filter(Boolean))
    await Promise.allSettled([...ids].map(id => refreshTranscript(id)))
  }

  async function refreshTranscript(id, before = null) {
    if (!id || !meetingRecord(id)) return null
    const existing = transcriptWindows.value[id]
    if (existing?.loading) {
      queueTranscriptRefresh(id)
      return existing
    }
    setTranscriptWindow(id, {
      ...(existing || emptyTranscriptWindow()),
      loading: true,
      error: '',
    })
    try {
      const page = await loadMeetingTranscriptPage(id, before)
      if (deletedMeetingIds.has(id)) return null
      const current = transcriptWindows.value[id] || emptyTranscriptWindow()
      setTranscriptWindow(id, {
        ...current,
        segments: page.segments,
        revision: page.revision,
        totalSegments: page.totalSegments,
        hasMore: page.hasMore,
        nextBefore: page.nextBefore,
        showingLatest: before == null,
        newerAvailable: before == null ? false : current.newerAvailable,
        summary: before == null ? page.summary : current.summary,
        summaryLoaded: before == null ? true : current.summaryLoaded,
        loading: false,
        error: '',
      })
      const meeting = meetingRecord(id)
      if (meeting && page.revision > meeting.transcriptRevision) {
        meeting.transcriptRevision = page.revision
      }
      pruneTranscriptWindows()
      return transcriptWindows.value[id]
    } catch (cause) {
      if (deletedMeetingIds.has(id)) return null
      setTranscriptWindow(id, {
        ...(transcriptWindows.value[id] || emptyTranscriptWindow()),
        loading: false,
        error: message(cause),
      })
      throw cause
    }
  }

  async function loadEarlierTranscript() {
    const meeting = selectedMeeting.value
    if (!meeting?.transcriptNextBefore) return null
    return refreshTranscript(meeting.id, meeting.transcriptNextBefore)
  }

  async function loadOlderMeetings() {
    if (!nextMeetingsBefore.value || pending.value['library-page']) return null
    return runPending('library-page', async () => {
      const page = await loadMeetingLibraryPage(nextMeetingsBefore.value)
      const known = new Set(meetings.value.map(meeting => meeting.id))
      meetings.value = [
        ...meetings.value,
        ...page.meetings.filter(meeting => !known.has(meeting.id) && !deletedMeetingIds.has(meeting.id)),
      ]
      meetingsTruncated.value = page.hasMore
      nextMeetingsBefore.value = page.nextBefore
      return page.meetings.length
    })
  }

  async function loadLatestTranscript() {
    const meeting = selectedMeeting.value
    if (!meeting) return null
    return refreshTranscript(meeting.id)
  }

  function queueTranscriptRefresh(id) {
    if (!id || !meetingRecord(id)) return
    // Do not kick a reader out of an older page when live words arrive.
    const window = transcriptWindows.value[id]
    if (window && !window.showingLatest) {
      setTranscriptWindow(id, { ...window, newerAvailable: true })
      return
    }
    transcriptRefreshIds.add(id)
    if (transcriptRefreshTimer != null) return
    transcriptRefreshTimer = setTimeout(() => {
      transcriptRefreshTimer = null
      const ids = [...transcriptRefreshIds]
      transcriptRefreshIds.clear()
      for (const meetingId of ids) void refreshTranscript(meetingId).catch(() => {})
    }, 125)
  }

  function setTranscriptWindow(id, value) {
    transcriptWindows.value = { ...transcriptWindows.value, [id]: value }
  }

  function pruneTranscriptWindows() {
    const retained = new Set([selectedId.value, activeMeetingId.value].filter(Boolean))
    transcriptWindows.value = Object.fromEntries(
      Object.entries(transcriptWindows.value).filter(([id]) => retained.has(id)),
    )
  }

  function meetingRecord(id) {
    if (!id) return null
    return meetings.value.find(meeting => meeting.id === id)
      || searchResults.value.find(hit => hit.meeting.id === id)?.meeting
      || null
  }

  async function runPending(key, operation) {
    if (pending.value[key]) return null
    pending.value = { ...pending.value, [key]: true }
    error.value = ''
    try {
      return await operation()
    } catch (cause) {
      error.value = message(cause)
      throw cause
    } finally {
      const next = { ...pending.value }
      delete next[key]
      pending.value = next
    }
  }

  function dispose() {
    initializeGeneration += 1
    refreshQueued = false
    unlisten?.()
    unlisten = null
    unlistenAudioTest?.()
    unlistenAudioTest = null
    if (audioTestId.value) void stopMeetingAudioTest(audioTestId.value).catch(() => {})
    audioTestId.value = null
    initializing = null
    loaded.value = false
    if (transcriptRefreshTimer != null) clearTimeout(transcriptRefreshTimer)
    transcriptRefreshTimer = null
    transcriptRefreshIds.clear()
    transcriptWindows.value = {}
    audioCheck.value = null
    meetingDrafts.clear()
    meetingDraftFlushTails.clear()
    meetingMutationTails.clear()
  }

  return {
    revision,
    meetings,
    meetingsTruncated,
    nextMeetingsBefore,
    transcriptWindows,
    candidates,
    config,
    permissions,
    audioCheck,
    microphoneCatalog,
    audioTestId,
    searchResults,
    searchQuery,
    models,
    selectedId,
    requestedMeetingId,
    activeMeetingId,
    loaded,
    loading,
    loadError,
    error,
    pending,
    notesConflicts,
    meetingDraft,
    resolveNotesConflict,
    selectedMeeting,
    activeMeeting,
    recording,
    stopping,
    elapsedMs,
    audioTesting,
    kgOffer,
    initialize,
    refresh,
    requestMicrophonePermission,
    requestSystemAudioPermission,
    checkAudio,
    refreshMicrophones,
    search,
    clearSearch,
    openSystemAudioSettings,
    dismissCandidate,
    start,
    prepare,
    stop,
    setMicMuted,
    saveMeeting,
    stageMeetingPatch,
    flushMeetingDraft,
    stageMeetingNotes,
    flushMeetingNotes,
    decideKg,
    retryJob,
    runSummary,
    fileToGraph,
    retranscribe,
    remove,
    exportRecord,
    revealFiles,
    exportToFinder,
    saveConfig,
    saveApiKey,
    clearApiKey,
    installModel,
    deleteModel,
    select,
    hydrateMeeting,
    requestOpen,
    clearOpenRequest,
    loadOlderMeetings,
    loadEarlierTranscript,
    loadLatestTranscript,
    applySnapshot,
    dismissError,
    dispose,
  }
})

function emptyTranscriptWindow() {
  return {
    segments: [],
    revision: 0,
    totalSegments: 0,
    hasMore: false,
    nextBefore: null,
    showingLatest: true,
    newerAvailable: false,
    summary: null,
    summaryLoaded: false,
    loading: false,
    error: '',
  }
}

function withTranscriptWindow(meeting, window) {
  if (!meeting) return null
  const detail = window || emptyTranscriptWindow()
  return {
    ...meeting,
    segments: detail.segments,
    summary: detail.summaryLoaded ? detail.summary : meeting.summary,
    summaryTruncated: !detail.summaryLoaded && Boolean(meeting.summaryTruncated),
    transcriptLoading: detail.loading,
    transcriptError: detail.error,
    transcriptTotalSegments: detail.totalSegments,
    transcriptHasEarlier: detail.hasMore,
    transcriptNextBefore: detail.nextBefore,
    transcriptShowingLatest: detail.showingLatest,
    transcriptNewerAvailable: detail.newerAvailable,
  }
}

function defaultConfig() {
  return {
    ignoredApps: [],
    detectionEnabled: false,
    autoRecord: false,
    microphoneDeviceId: null,
    transcriptionMode: 'local',
    customUrl: '',
    customModel: '',
    apiKeyConfigured: false,
    localModel: 'whisper-small',
    summaryEnabled: true,
    summaryTemplate: 'standard',
    summaryPrompt: '',
    summaryPreset: '',
    kgPrompt: 'ask',
    kgPreset: '',
    retentionDays: 30,
  }
}

function message(error) {
  return error instanceof Error ? error.message : String(error || 'Meeting operation failed.')
}
