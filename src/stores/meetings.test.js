import { beforeEach, describe, expect, it, vi } from 'vitest'
import { createPinia, setActivePinia } from 'pinia'
import {
  deleteMeeting,
  dismissMeetingCandidate,
  issueMeetingStartConsent,
  listenToMeetingAudioTestEvents,
  listenToMeetingEvents,
  loadMeeting,
  loadMeetingLibraryPage,
  loadMeetingSnapshot,
  loadMeetingTranscriptPage,
  prepareMeeting,
  requestMeetingMicrophonePermission,
  requestMeetingSystemAudioPermission,
  startMeetingAudioTest,
  runMeetingSummary,
  searchMeetingLibrary,
  signalMeetingStop,
  startMeeting,
  stopMeeting,
  updateMeeting,
  updateMeetingsConfig,
} from '../services/meetings.js'
import { useMeetingsStore } from './meetings.js'

vi.mock('../services/meetings.js', async importOriginal => ({
  ...(await importOriginal()),
  clearMeetingsApiKey: vi.fn(),
  decideMeetingKgProposal: vi.fn(),
  deleteMeeting: vi.fn(),
  deleteMeetingModel: vi.fn(),
  dismissMeetingCandidate: vi.fn(),
  exportMeeting: vi.fn(),
  installMeetingModel: vi.fn(),
  issueMeetingStartConsent: vi.fn(),
  listenToMeetingAudioTestEvents: vi.fn(),
  listenToMeetingEvents: vi.fn(),
  loadMeeting: vi.fn(),
  loadMeetingLibraryPage: vi.fn(),
  loadMeetingSnapshot: vi.fn(),
  loadMeetingTranscriptPage: vi.fn(),
  prepareMeeting: vi.fn(),
  requestMeetingMicrophonePermission: vi.fn(),
  requestMeetingSystemAudioPermission: vi.fn(),
  startMeetingAudioTest: vi.fn(),
  stopMeetingAudioTest: vi.fn(),
  runMeetingSummary: vi.fn(),
  searchMeetingLibrary: vi.fn(),
  signalMeetingStop: vi.fn(),
  retryMeetingJob: vi.fn(),
  setMeetingMicMuted: vi.fn(),
  setMeetingsApiKey: vi.fn(),
  startMeeting: vi.fn(),
  stopMeeting: vi.fn(),
  updateMeeting: vi.fn(),
  updateMeetingsConfig: vi.fn(),
}))

const emptySnapshot = {
  revision: 1,
  meetings: [],
  startProjection: false,
  activeMeetingId: null,
  activeMeeting: null,
  candidates: [],
  config: {
    detectionEnabled: false,
    transcriptionMode: 'local',
    customUrl: '',
    customModel: '',
    localModel: 'whisper-small',
    summaryEnabled: true,
    summaryTemplate: 'standard',
    summaryPrompt: 'Write a balanced meeting summary.',
    kgPrompt: 'ask',
  },
  permissions: { microphone: 'granted', systemAudio: 'granted' },
  models: [],
  diagnostic: null,
}

const emptyTranscriptPage = {
  meetingId: '',
  revision: 0,
  totalSegments: 0,
  hasMore: false,
  nextBefore: null,
  segments: [],
  summary: null,
}

describe('meetings store', () => {
  let eventHandler
  let audioTestHandler

  beforeEach(() => {
    setActivePinia(createPinia())
    eventHandler = null
    audioTestHandler = null
    vi.mocked(listenToMeetingEvents).mockReset().mockImplementation(async handler => {
      eventHandler = handler
      return vi.fn()
    })
    vi.mocked(listenToMeetingAudioTestEvents).mockReset().mockImplementation(async handler => {
      audioTestHandler = handler
      return vi.fn()
    })
    vi.mocked(startMeetingAudioTest).mockReset().mockResolvedValue({ testId: 'audio-1' })
    vi.mocked(loadMeetingSnapshot).mockReset().mockResolvedValue(emptySnapshot)
    vi.mocked(loadMeetingLibraryPage).mockReset()
    vi.mocked(loadMeetingTranscriptPage).mockReset().mockImplementation(async meetingId => ({
      ...emptyTranscriptPage,
      meetingId,
    }))
    vi.mocked(loadMeeting).mockReset()
    vi.mocked(prepareMeeting).mockReset()
    vi.mocked(requestMeetingMicrophonePermission).mockReset()
      .mockResolvedValue(emptySnapshot)
    vi.mocked(requestMeetingSystemAudioPermission).mockReset()
      .mockResolvedValue(emptySnapshot)
    vi.mocked(searchMeetingLibrary).mockReset().mockResolvedValue([])
    vi.mocked(signalMeetingStop).mockReset().mockResolvedValue()
    vi.mocked(runMeetingSummary).mockReset()
    vi.mocked(dismissMeetingCandidate).mockReset()
    vi.mocked(deleteMeeting).mockReset()
    vi.mocked(issueMeetingStartConsent).mockReset().mockResolvedValue({
      token: 'native-secret',
      requestId: 'scribe-start-native',
      expiresInMs: 45_000,
    })
    vi.mocked(startMeeting).mockReset()
    vi.mocked(stopMeeting).mockReset()
    vi.mocked(updateMeeting).mockReset()
    vi.mocked(updateMeetingsConfig).mockReset()
  })

  it('installs the event listener before the first authoritative snapshot', async () => {
    const order = []
    vi.mocked(listenToMeetingEvents).mockImplementation(async handler => {
      order.push('listener')
      eventHandler = handler
      return vi.fn()
    })
    vi.mocked(loadMeetingSnapshot).mockImplementation(async () => {
      order.push('snapshot')
      return emptySnapshot
    })
    const store = useMeetingsStore()
    await store.initialize()
    expect(order).toEqual(['listener', 'snapshot'])
    expect(store.loaded).toBe(true)
  })

  it('cleans up the event listener when initialize fails or disposes mid-flight', async () => {
    const firstUnlisten = vi.fn()
    const secondUnlisten = vi.fn()
    let finishListen
    vi.mocked(listenToMeetingEvents)
      .mockImplementationOnce(() => new Promise(resolve => { finishListen = resolve }))
      .mockResolvedValueOnce(secondUnlisten)
    const store = useMeetingsStore()

    const pending = store.initialize()
    store.dispose()
    finishListen(firstUnlisten)
    await pending
    expect(firstUnlisten).toHaveBeenCalledTimes(1)
    expect(store.loaded).toBe(false)

    vi.mocked(loadMeetingSnapshot).mockRejectedValueOnce(new Error('snapshot failed'))
    await expect(store.initialize()).rejects.toThrow('snapshot failed')
    expect(secondUnlisten).toHaveBeenCalledTimes(1)
    expect(store.loaded).toBe(false)
  })

  it('keeps a prepared row and hydrates exact detail for Graph and Scribe routes', async () => {
    const prepared = {
      id: 'prepared', title: 'Untitled meeting', lifecycle: 'arming', notes: '',
      jobs: [], gaps: [], channels: ['microphone', 'system'],
    }
    vi.mocked(prepareMeeting).mockResolvedValue({
      ...emptySnapshot,
      revision: 2,
      meetings: [prepared],
    })
    vi.mocked(loadMeeting).mockResolvedValue({
      ...prepared,
      notes: 'Ask about delivery.',
      summary: '- Ship Friday.\n\n## User notes\nAsk about delivery.',
    })
    const store = useMeetingsStore()

    await expect(store.prepare({ workspacePath: '/work' })).resolves.toMatchObject({ id: 'prepared' })
    expect(prepareMeeting).toHaveBeenCalledWith({ workspacePath: '/work' })
    await expect(store.hydrateMeeting('prepared')).resolves.toMatchObject({
      notes: 'Ask about delivery.',
    })
    expect(store.meetings[0].summary).toContain('## User notes')

    await store.requestOpen('prepared')
    expect(loadMeeting).toHaveBeenCalledTimes(2)
    expect(store.requestedMeetingId).toBe('prepared')
    store.clearOpenRequest('prepared')
    expect(store.requestedMeetingId).toBe('')
  })

  it('starts Stop without waiting for the latest staged meeting document', async () => {
    const active = {
      id: 'live', title: 'Live', lifecycle: 'capturing', notes: '',
      jobs: [], gaps: [], channels: ['microphone', 'system'],
    }
    const order = []
    vi.mocked(updateMeeting).mockImplementation(async (_id, patch) => {
      order.push(`update:${patch.notes}`)
      return {
        ...emptySnapshot,
        revision: 2,
        activeMeetingId: 'live',
        meetings: [{ ...active, ...patch }],
      }
    })
    vi.mocked(signalMeetingStop).mockImplementation(async () => {
      order.push('signal-stop')
    })
    vi.mocked(stopMeeting).mockImplementation(async () => {
      order.push('stop')
      return {
        ...emptySnapshot,
        revision: 3,
        meetings: [{ ...active, lifecycle: 'ready', notes: 'Final question.' }],
      }
    })
    const store = useMeetingsStore()
    store.applySnapshot({
      ...emptySnapshot,
      activeMeetingId: 'live',
      meetings: [active],
    })
    store.stageMeetingNotes('live', 'Final question.')
    store.stageMeetingPatch('live', {
      title: 'Client planning',
      graphDraft: {
        projectResolved: true,
        projectId: 'project-alpha',
        peopleIds: ['person-ana'],
        scopeId: 'team:main',
      },
    })

    await store.stop()

    expect(order).toEqual(['signal-stop', 'stop', 'update:Final question.'])
    expect(updateMeeting).toHaveBeenCalledWith('live', {
      notes: 'Final question.',
      title: 'Client planning',
      graphDraft: {
        projectResolved: true,
        projectId: 'project-alpha',
        peopleIds: ['person-ana'],
        scopeId: 'team:main',
      },
    })
  })

  it('retains a failed meeting draft and saves it on the next retry', async () => {
    const active = {
      id: 'live', title: 'Live', lifecycle: 'capturing', notes: '',
      jobs: [], gaps: [], channels: ['microphone', 'system'],
    }
    vi.mocked(updateMeeting)
      .mockRejectedValueOnce(new Error('Temporary save failure'))
      .mockResolvedValueOnce({
        ...emptySnapshot,
        revision: 2,
        activeMeetingId: 'live',
        meetings: [{ ...active, notes: 'Do not lose this.' }],
      })
    const store = useMeetingsStore()
    store.applySnapshot({
      ...emptySnapshot,
      activeMeetingId: 'live',
      meetings: [active],
    })
    store.stageMeetingNotes('live', 'Do not lose this.')

    await expect(store.flushMeetingDraft('live')).rejects.toThrow('Temporary save failure')
    await expect(store.flushMeetingDraft('live')).resolves.toMatchObject({
      notes: 'Do not lose this.',
    })
    expect(updateMeeting).toHaveBeenNthCalledWith(1, 'live', { notes: 'Do not lose this.' })
    expect(updateMeeting).toHaveBeenNthCalledWith(2, 'live', { notes: 'Do not lose this.' })
  })

  it('keeps the original note revision across external refreshes and resolves a conflict explicitly', async () => {
    const original = { id: 'm1', lifecycle: 'arming', notes: 'Original', notesRevision: 'v1' }
    const saved = { ...original, notes: 'Agent notes', notesRevision: 'v2' }
    const store = useMeetingsStore()
    store.applySnapshot({ ...emptySnapshot, meetings: [original] })
    store.stageMeetingNotes('m1', 'My notes')
    store.applySnapshot({ ...emptySnapshot, revision: 2, meetings: [saved] })
    store.stageMeetingNotes('m1', 'My newer notes')
    vi.mocked(updateMeeting).mockRejectedValueOnce(new Error('notes_conflict: Notes changed.'))
    vi.mocked(loadMeeting).mockResolvedValue(saved)
    await expect(store.flushMeetingDraft('m1')).rejects.toThrow('notes_conflict:')
    expect(updateMeeting).toHaveBeenCalledWith('m1', { notes: 'My newer notes', expectedNotesRevision: 'v1' })
    expect(store.notesConflicts.m1.notes).toBe('Agent notes')
    expect(store.meetingDraft('m1').notes).toBe('My newer notes')
    await expect(store.flushMeetingDraft('m1')).rejects.toThrow('Choose')
    expect(updateMeeting).toHaveBeenCalledTimes(1)
    store.resolveNotesConflict('m1', true)
    vi.mocked(updateMeeting).mockResolvedValue({
      ...emptySnapshot, revision: 3, meetings: [{ ...saved, notes: 'My newer notes', notesRevision: 'v3' }],
    })
    await store.flushMeetingDraft('m1')
    expect(updateMeeting).toHaveBeenLastCalledWith('m1', { notes: 'My newer notes', expectedNotesRevision: 'v2' })
    expect(store.notesConflicts.m1).toBeUndefined()
    expect(store.meetingDraft('m1')).toEqual({})
  })

  it('advances a pending draft only after its own earlier save succeeds', async () => {
    const original = { id: 'm1', lifecycle: 'arming', notes: '', notesRevision: 'v1' }
    const store = useMeetingsStore()
    store.applySnapshot({ ...emptySnapshot, meetings: [original] })
    let finishSave
    vi.mocked(updateMeeting).mockImplementationOnce(() => new Promise(resolve => { finishSave = resolve }))
    vi.mocked(updateMeeting).mockResolvedValueOnce({
      ...emptySnapshot, revision: 3, meetings: [{ ...original, notes: 'Second', notesRevision: 'v3' }],
    })
    store.stageMeetingNotes('m1', 'First')
    const flushing = store.flushMeetingDraft('m1')
    await vi.waitFor(() => expect(finishSave).toBeTypeOf('function'))
    store.stageMeetingNotes('m1', 'Second')
    finishSave({ ...emptySnapshot, revision: 2, meetings: [{ ...original, notes: 'First', notesRevision: 'v2' }] })
    await flushing
    expect(updateMeeting).toHaveBeenNthCalledWith(2, 'm1', { notes: 'Second', expectedNotesRevision: 'v2' })
    expect(store.meetingDraft('m1')).toEqual({})
  })

  it('keeps a bounded per-source audio-check result outside meeting history', async () => {
    const store = useMeetingsStore()
    await store.checkAudio()
    audioTestHandler({
      testId: 'audio-1',
      state: 'running',
      sequence: 1,
      runtimeIdentity: 'mimir',
      microphone: { state: 'signal', level: 74, error: null },
      systemAudio: { state: 'signal', level: 61, error: null },
    })
    expect(store.audioCheck).toEqual({
      testId: 'audio-1',
      state: 'running',
      sequence: 1,
      runtimeIdentity: 'mimir',
      microphone: { state: 'signal', level: 74, error: null },
      systemAudio: { state: 'signal', level: 61, error: null },
    })
    expect(store.meetings).toEqual([])
    expect(startMeetingAudioTest).toHaveBeenCalledOnce()
  })

  it('keeps native search results separate from the bounded recent library', async () => {
    vi.mocked(searchMeetingLibrary).mockResolvedValue([{
      meeting: { id: 'older', title: 'Older release review' },
      matched: { title: true, summary: false, tags: false, transcript: [] },
    }])
    const store = useMeetingsStore()

    await expect(store.search(' release ')).resolves.toHaveLength(1)
    expect(searchMeetingLibrary).toHaveBeenCalledWith('release')
    expect(store.searchResults[0].meeting.id).toBe('older')

    await expect(store.search('re')).resolves.toEqual([])
    expect(store.searchResults).toEqual([])
    expect(searchMeetingLibrary).toHaveBeenCalledTimes(1)
  })

  it('never lets a slower stale library search replace the latest query', async () => {
    let releaseFirst
    vi.mocked(searchMeetingLibrary)
      .mockImplementationOnce(() => new Promise(resolve => { releaseFirst = resolve }))
      .mockResolvedValueOnce([{
        meeting: { id: 'latest', title: 'Latest match' },
        matched: { title: true, summary: false, tags: false, transcript: [] },
      }])
    const store = useMeetingsStore()

    const first = store.search('first query')
    const second = store.search('latest query')
    await second
    releaseFirst([{
      meeting: { id: 'stale', title: 'Stale match' },
      matched: { title: true, summary: false, tags: false, transcript: [] },
    }])
    await first

    expect(store.searchQuery).toBe('latest query')
    expect(store.searchResults.map(hit => hit.meeting.id)).toEqual(['latest'])
    expect(store.pending.search).toBeUndefined()
  })

  it('opens and pages a full-library search hit outside the recent snapshot', async () => {
    vi.mocked(searchMeetingLibrary).mockResolvedValue([{
      meeting: {
        id: 'older',
        title: 'Older searchable meeting',
        lifecycle: 'ready',
        transcriptRevision: 4,
        jobs: [],
        gaps: [],
      },
      matched: { title: false, summary: false, tags: false, transcript: [] },
    }])
    vi.mocked(loadMeetingTranscriptPage).mockResolvedValue({
      ...emptyTranscriptPage,
      meetingId: 'older',
      revision: 4,
      totalSegments: 1,
      segments: [{
        id: 'older-segment', text: 'Found in history.', startMs: 0, endMs: 1000,
        channel: 'microphone', final: true, revision: 4,
      }],
      summary: 'Historical summary.',
    })
    const store = useMeetingsStore()

    await store.search('history')
    store.select('older')
    await vi.waitFor(() => expect(store.selectedMeeting?.segments).toHaveLength(1))

    expect(loadMeetingTranscriptPage).toHaveBeenCalledWith('older', null)
    expect(store.selectedMeeting).toMatchObject({
      id: 'older', summary: 'Historical summary.',
    })
  })

  it('runs a fine-tuned summary without changing global defaults', async () => {
    const reviewed = {
      id: 'reviewed', title: 'Reviewed', lifecycle: 'ready', jobs: [], gaps: [], channels: [],
    }
    vi.mocked(runMeetingSummary).mockResolvedValue({
      ...emptySnapshot,
      revision: 2,
      meetings: [{ ...reviewed, summaryState: 'queued' }],
    })
    const store = useMeetingsStore()
    store.applySnapshot({ ...emptySnapshot, meetings: [reviewed] })

    await store.runSummary('reviewed', {
      template: 'decisions-actions',
      prompt: 'Put decisions first.',
      preset: 'codex-review',
    })

    expect(runMeetingSummary).toHaveBeenCalledWith('reviewed', {
      template: 'decisions-actions',
      prompt: 'Put decisions first.',
      preset: 'codex-review',
    })
    expect(store.config).toMatchObject({
      summaryTemplate: 'standard',
      summaryPrompt: 'Write a balanced meeting summary.',
    })
    expect(store.meetings[0].summaryState).toBe('queued')
  })

  it('makes the recorder usable before transcript detail hydration completes', async () => {
    let releaseTranscript
    vi.mocked(loadMeetingSnapshot).mockResolvedValue({
      ...emptySnapshot,
      meetings: [{
        id: 'history',
        title: 'History',
        lifecycle: 'ready',
        durationMs: 60_000,
        segments: [],
        jobs: [],
        gaps: [],
        channels: ['microphone', 'system'],
      }],
    })
    vi.mocked(loadMeetingTranscriptPage).mockImplementation(() => new Promise(resolve => {
      releaseTranscript = resolve
    }))
    const store = useMeetingsStore()

    await store.initialize()

    expect(store.loaded).toBe(true)
    expect(store.loading).toBe(false)
    expect(store.meetings).toHaveLength(1)
    expect(releaseTranscript).toBeTypeOf('function')
    releaseTranscript({ ...emptyTranscriptPage, meetingId: 'history' })
  })

  it('rejects stale snapshots and accepts newer event snapshots', async () => {
    const store = useMeetingsStore()
    await store.initialize()
    expect(store.applySnapshot({ ...emptySnapshot, revision: 0 })).toBe(false)
    eventHandler({
      revision: 2,
      kind: 'capture-started',
      snapshot: {
        ...emptySnapshot,
        revision: 2,
        activeMeetingId: 'm1',
        meetings: [{
          id: 'm1',
          title: 'Design',
          lifecycle: 'capturing',
          durationMs: 0,
          segments: [],
          jobs: [],
          gaps: [],
          channels: ['microphone', 'system'],
        }],
      },
    })
    expect(store.activeMeeting?.id).toBe('m1')
    expect(store.recording).toBe(true)
  })

  it('refreshes an equal-revision projection after native platform progress', async () => {
    const store = useMeetingsStore()
    await store.initialize()
    vi.mocked(loadMeetingSnapshot).mockResolvedValue({
      ...emptySnapshot,
      models: [{ id: 'whisper-small', status: 'downloading', downloadedBytes: 1024 }],
    })

    eventHandler({ kind: 'model-progress', refresh: true })
    await vi.waitFor(() => expect(loadMeetingSnapshot).toHaveBeenCalledTimes(2))

    expect(store.models[0]?.status).toBe('downloading')
  })

  it('obtains single-use native consent after permission and prevents a second capture', async () => {
    const store = useMeetingsStore()
    await store.initialize()
    vi.mocked(startMeeting).mockResolvedValue({
      ...emptySnapshot,
      revision: 2,
      activeMeetingId: 'm1',
      meetings: [{
        id: 'm1',
        title: 'Planning',
        lifecycle: 'capturing',
        durationMs: 0,
        segments: [],
        jobs: [],
        gaps: [],
        channels: ['microphone', 'system'],
      }],
    })
    await store.start({ title: 'Planning' })
    expect(requestMeetingMicrophonePermission).not.toHaveBeenCalled()
    expect(requestMeetingSystemAudioPermission).not.toHaveBeenCalled()
    expect(issueMeetingStartConsent).toHaveBeenCalledWith({
      candidateId: undefined,
      candidateAppName: undefined,
      continueMeetingId: undefined,
      transcriptionMode: 'local',
      destination: null,
      model: 'whisper-small',
    })
    expect(startMeeting).toHaveBeenCalledWith(expect.objectContaining({
      requestId: 'scribe-start-native',
      consentToken: 'native-secret',
    }))
    await expect(store.start({}))
      .rejects.toThrow('already active')
  })

  it('opens recording from the start projection before library reconciliation finishes', async () => {
    const history = {
      id: 'history-1',
      title: 'Earlier meeting',
      lifecycle: 'ready',
      durationMs: 60_000,
      segments: [],
      jobs: [],
      gaps: [],
      channels: ['microphone'],
    }
    const live = {
      id: 'live-1',
      title: 'Planning',
      lifecycle: 'capturing',
      durationMs: 0,
      segments: [],
      jobs: [],
      gaps: [],
      channels: ['microphone', 'system'],
    }
    vi.mocked(loadMeetingSnapshot).mockResolvedValue({
      ...emptySnapshot,
      meetings: [history],
    })
    const store = useMeetingsStore()
    await store.initialize()

    let finishLibraryRefresh
    vi.mocked(loadMeetingSnapshot).mockImplementation(() => new Promise(resolve => {
      finishLibraryRefresh = resolve
    }))
    vi.mocked(startMeeting).mockResolvedValue({
      ...emptySnapshot,
      revision: 2,
      startProjection: true,
      activeMeetingId: 'live-1',
      meetings: [live],
    })

    await expect(store.start({ title: 'Planning' })).resolves.toMatchObject({
      id: 'live-1',
      lifecycle: 'capturing',
    })
    expect(store.meetings.map(meeting => meeting.id)).toEqual(['live-1', 'history-1'])
    await vi.waitFor(() => expect(loadMeetingSnapshot).toHaveBeenCalledTimes(2))

    finishLibraryRefresh({
      ...emptySnapshot,
      revision: 2,
      activeMeetingId: 'live-1',
      meetings: [live, history],
    })
    await vi.waitFor(() => expect(store.loading).toBe(false))
  })

  it('continues a completed meeting under the same identity with fresh consent', async () => {
    const completed = {
      id: 'm1', title: 'Planning', lifecycle: 'ready', transcriptFinal: true,
      durationMs: 65_000, segments: [], jobs: [], gaps: [], channels: ['microphone'],
    }
    vi.mocked(loadMeetingSnapshot).mockResolvedValue({
      ...emptySnapshot,
      meetings: [completed],
    })
    vi.mocked(startMeeting).mockResolvedValue({
      ...emptySnapshot,
      revision: 2,
      activeMeetingId: 'm1',
      meetings: [{
        ...completed,
        lifecycle: 'capturing',
        recordingStartedAt: new Date().toISOString(),
      }],
    })
    const store = useMeetingsStore()
    await store.initialize()

    await store.start({ continueMeetingId: 'm1', workspacePath: '/work' })

    expect(issueMeetingStartConsent).toHaveBeenCalledWith(expect.objectContaining({
      continueMeetingId: 'm1',
    }))
    expect(startMeeting).toHaveBeenCalledWith(expect.objectContaining({
      continueMeetingId: 'm1',
      requestId: 'scribe-start-native',
    }))
    expect(store.activeMeeting?.id).toBe('m1')
  })

  it('projects an explicitly granted microphone permission', async () => {
    const store = useMeetingsStore()
    await store.initialize()
    vi.mocked(requestMeetingMicrophonePermission).mockResolvedValue({
      ...emptySnapshot,
      revision: 2,
      permissions: { microphone: 'granted', systemAudio: 'not-determined' },
    })

    await expect(store.requestMicrophonePermission()).resolves.toBe('granted')
    expect(store.permissions).toEqual({
      microphone: 'granted',
      systemAudio: 'not-determined',
    })
  })

  it('requests microphone access only when the native projection is not already granted', async () => {
    vi.mocked(loadMeetingSnapshot).mockResolvedValue({
      ...emptySnapshot,
      permissions: { microphone: 'prompt', systemAudio: 'not-determined' },
    })
    vi.mocked(requestMeetingMicrophonePermission).mockResolvedValue({
      ...emptySnapshot,
      revision: 2,
      permissions: { microphone: 'granted', systemAudio: 'not-determined' },
    })
    vi.mocked(startMeeting).mockResolvedValue({
      ...emptySnapshot,
      revision: 3,
      activeMeetingId: 'm1',
      meetings: [
        {
          id: 'm1',
          title: 'Permission test',
          lifecycle: 'capturing',
          durationMs: 0,
          segments: [],
          jobs: [],
          gaps: [],
          channels: ['microphone', 'system'],
        },
      ],
    })
    const store = useMeetingsStore()
    await store.initialize()

    await store.start({ title: 'Permission test' })

    expect(requestMeetingMicrophonePermission).toHaveBeenCalledTimes(1)
    expect(requestMeetingSystemAudioPermission).toHaveBeenCalledTimes(1)
    expect(startMeeting).toHaveBeenCalledTimes(1)
  })

  it('serializes concurrent config mutations without dropping either user intent', async () => {
    let releaseFirst
    const first = new Promise(resolve => { releaseFirst = resolve })
    vi.mocked(updateMeetingsConfig)
      .mockImplementationOnce(() => first)
      .mockResolvedValueOnce({
        ...emptySnapshot,
        revision: 3,
        config: {
          ...emptySnapshot.config,
          detectionEnabled: true,
          summaryEnabled: false,
        },
      })
    const store = useMeetingsStore()
    await store.initialize()

    const detecting = store.saveConfig({ detectionEnabled: true })
    const summary = store.saveConfig({ summaryEnabled: false })

    expect(store.pending.config).toBe(true)
    await vi.waitFor(() => expect(updateMeetingsConfig).toHaveBeenCalledTimes(1))
    releaseFirst({
      ...emptySnapshot,
      revision: 2,
      config: {
        ...emptySnapshot.config,
        detectionEnabled: true,
      },
    })
    await detecting
    await summary

    expect(updateMeetingsConfig).toHaveBeenNthCalledWith(1, { detectionEnabled: true })
    expect(updateMeetingsConfig).toHaveBeenNthCalledWith(2, { summaryEnabled: false })
    expect(store.config).toMatchObject({
      detectionEnabled: true,
      summaryEnabled: false,
    })
    expect(store.pending.config).toBeUndefined()
  })

  it('removes a dismissed meeting candidate from the authoritative snapshot', async () => {
    const store = useMeetingsStore()
    store.applySnapshot({
      ...emptySnapshot,
      revision: 2,
      candidates: [{ id: 'candidate-zoom', appName: 'Zoom' }],
    })
    vi.mocked(dismissMeetingCandidate).mockResolvedValue({
      ...emptySnapshot,
      revision: 3,
      candidates: [],
    })

    await store.dismissCandidate('candidate-zoom')
    expect(store.candidates).toEqual([])
  })

  it('leaves the recording surface as soon as Stop is requested', async () => {
    const store = useMeetingsStore()
    store.applySnapshot({
      ...emptySnapshot,
      revision: 2,
      activeMeetingId: 'm1',
      meetings: [{
        id: 'm1',
        title: 'Planning',
        lifecycle: 'capturing',
        durationMs: 1000,
        segments: [],
        jobs: [],
        gaps: [],
        channels: [],
      }],
    })
    let finishStop
    vi.mocked(stopMeeting).mockImplementation(() => new Promise(resolve => {
      finishStop = resolve
    }))
    const stopping = store.stop()
    await vi.waitFor(() => expect(stopMeeting).toHaveBeenCalledWith('m1'))

    expect(store.activeMeeting).toBeNull()
    expect(store.selectedMeeting.lifecycle).toBe('finalizing')
    expect(store.pending.stop).toBe(true)

    finishStop({
      ...emptySnapshot,
      revision: 3,
      meetings: [{
        id: 'm1',
        title: 'Planning',
        lifecycle: 'ready',
        durationMs: 1200,
        segments: [],
        jobs: [],
        gaps: [],
        channels: [],
      }],
    })
    await stopping
    expect(store.selectedMeeting.lifecycle).toBe('ready')
  })

  it('can continue and stop again while an earlier Stop still drains', async () => {
    const store = useMeetingsStore()
    const meeting = { id: 'm1', title: 'Planning', lifecycle: 'capturing',
      durationMs: 1000, segments: [], jobs: [], gaps: [], channels: [] }
    store.applySnapshot({ ...emptySnapshot, revision: 2, activeMeetingId: 'm1', meetings: [meeting] })
    const finish = []
    vi.mocked(stopMeeting).mockImplementation(() => new Promise(resolve => finish.push(resolve)))
    const firstStop = store.stop()
    await vi.waitFor(() => expect(finish).toHaveLength(1))
    store.applySnapshot({ ...emptySnapshot, revision: 3,
      meetings: [{ ...meeting, lifecycle: 'finalizing' }] })
    expect(store.pending.stop).toBeUndefined()
    vi.mocked(startMeeting).mockResolvedValue({ ...emptySnapshot, revision: 4,
      activeMeetingId: 'm1', meetings: [meeting] })
    await store.start({ continueMeetingId: 'm1' })
    expect(store.recording).toBe(true)
    const secondStop = store.stop()
    await vi.waitFor(() => expect(finish).toHaveLength(2))
    // An old response must not clear the new Stop or restore its recording.
    finish[0]({ ...emptySnapshot, revision: 3, meetings: [{ ...meeting, lifecycle: 'finalizing' }] })
    await firstStop
    expect(store.pending.stop).toBe(true)
    expect(store.activeMeeting).toBeNull()
    finish[1]({ ...emptySnapshot, revision: 5, meetings: [{ ...meeting, lifecycle: 'ready' }] })
    await secondStop
    expect(store.pending.stop).toBeUndefined()
  })

  it('hides a meeting while native deletion waits for cleanup', async () => {
    const meeting = {
      id: 'm1', title: 'Planning', lifecycle: 'ready', durationMs: 1200,
      segments: [], jobs: [], gaps: [], channels: [],
    }
    const store = useMeetingsStore()
    store.applySnapshot({
      ...emptySnapshot,
      revision: 2,
      meetings: [meeting],
    })
    let finishDelete
    vi.mocked(deleteMeeting).mockImplementation(() => new Promise(resolve => {
      finishDelete = resolve
    }))

    const deleting = store.remove('m1')
    expect(store.meetings).toEqual([])
    expect(store.pending['delete:m1']).toBe(true)

    finishDelete({ ...emptySnapshot, revision: 3 })
    await deleting
    expect(store.meetings).toEqual([])
  })

  it('keeps a deleted recording hidden from late saves, snapshots, and search', async () => {
    const meeting = { id: 'm1', title: 'Planning', lifecycle: 'finalizing', durationMs: 1000,
      notesRevision: 'v1', segments: [], jobs: [], gaps: [], channels: [] }
    const store = useMeetingsStore()
    store.applySnapshot({ ...emptySnapshot, revision: 2, meetings: [meeting] })
    let finishSave
    vi.mocked(updateMeeting).mockImplementation(() => new Promise(resolve => { finishSave = resolve }))
    store.stageMeetingNotes('m1', 'Notes still saving')
    const saving = store.flushMeetingNotes('m1')
    await vi.waitFor(() => expect(updateMeeting).toHaveBeenCalled())
    let finishDelete
    vi.mocked(deleteMeeting).mockImplementation(() => new Promise(resolve => { finishDelete = resolve }))
    const deleting = store.remove('m1')
    expect(store.meetings).toEqual([])
    finishSave({ ...emptySnapshot, revision: 3, meetings: [{ ...meeting, notesRevision: 'v2' }] })
    await saving
    expect(store.meetings).toEqual([])
    expect(store.meetingDraft('m1')).toEqual({})
    store.applySnapshot({ ...emptySnapshot, revision: 4, meetings: [meeting] })
    expect(store.meetings).toEqual([])
    finishDelete({ ...emptySnapshot, revision: 5 })
    await deleting
    vi.mocked(searchMeetingLibrary).mockResolvedValue([{ meeting }])
    await store.search('Planning')
    expect(store.searchResults).toEqual([])
    store.stageMeetingNotes('m1', 'A delayed editor event')
    await store.flushMeetingNotes('m1')
    expect(updateMeeting).toHaveBeenCalledTimes(1)
  })

  it('keeps a bounded page for a one-hundred-thousand-segment transcript', async () => {
    const page = Array.from({ length: 250 }, (_, index) => ({
      id: `segment-${index}`,
      text: `word ${index}`,
      startMs: 99_750_000 + index * 1_000,
      endMs: 99_750_900 + index * 1_000,
      channel: 'system',
      final: true,
      revision: 1,
    }))
    vi.mocked(loadMeetingSnapshot).mockResolvedValue({
      ...emptySnapshot,
      meetings: [{
        id: 'long-meeting',
        title: 'Long meeting',
        summary: 'Preview',
        summaryTruncated: true,
        lifecycle: 'ready',
        transcriptRevision: 1,
        transcriptFinal: true,
        segments: [],
        jobs: [],
        gaps: [],
        gapCount: 0,
        channels: ['microphone', 'system'],
      }],
    })
    vi.mocked(loadMeetingTranscriptPage).mockResolvedValue({
      meetingId: 'long-meeting',
      revision: 1,
      totalSegments: 100_000,
      hasMore: true,
      nextBefore: {
        startMs: 99_750_000,
        endMs: 99_750_900,
        segmentId: 'segment-0',
      },
      segments: page,
      summary: 'Bounded.',
    })

    const store = useMeetingsStore()
    await store.initialize()

    expect(store.selectedMeeting.segments).toHaveLength(250)
    expect(store.selectedMeeting.transcriptTotalSegments).toBe(100_000)
    expect(store.selectedMeeting.summary).toBe('Bounded.')
    expect(store.selectedMeeting.summaryTruncated).toBe(false)
    expect(Object.keys(store.transcriptWindows)).toEqual(['long-meeting'])
  })

  it('coalesces transcript event bursts without reloading the whole library', async () => {
    vi.useFakeTimers()
    vi.mocked(loadMeetingSnapshot).mockResolvedValue({
      ...emptySnapshot,
      meetings: [{
        id: 'live',
        title: 'Live',
        lifecycle: 'capturing',
        transcriptRevision: 1,
        segments: [],
        jobs: [],
        gaps: [],
        gapCount: 0,
        channels: ['microphone', 'system'],
      }],
      activeMeetingId: 'live',
    })
    const store = useMeetingsStore()
    await store.initialize()
    vi.mocked(loadMeetingTranscriptPage).mockClear()
    vi.mocked(loadMeetingSnapshot).mockClear()

    for (let index = 0; index < 1_000; index += 1) {
      eventHandler({ kind: 'transcript', meetingId: 'live', refresh: true })
    }
    await vi.advanceTimersByTimeAsync(125)

    expect(loadMeetingTranscriptPage).toHaveBeenCalledTimes(1)
    expect(loadMeetingSnapshot).not.toHaveBeenCalled()
    vi.useRealTimers()
  })

  it('refreshes worker state instead of leaving a rejected provider on Connecting', async () => {
    vi.mocked(loadMeetingSnapshot).mockResolvedValue({
      ...emptySnapshot,
      meetings: [{
        id: 'live',
        title: 'Live',
        lifecycle: 'capturing',
        transcription: 'connecting',
        transcriptRevision: 1,
        segments: [],
        jobs: [],
        gaps: [],
        gapCount: 0,
        channels: ['microphone', 'system'],
      }],
      activeMeetingId: 'live',
    })
    const store = useMeetingsStore()
    await store.initialize()
    vi.mocked(loadMeetingSnapshot).mockClear()
    vi.mocked(loadMeetingSnapshot).mockResolvedValue({
      ...emptySnapshot,
      revision: 2,
      meetings: [{
        id: 'live',
        title: 'Live',
        lifecycle: 'capturing',
        transcription: 'failed',
        transcriptRevision: 1,
        segments: [],
        jobs: [],
        gaps: [],
        gapCount: 0,
        channels: ['microphone', 'system'],
      }],
      activeMeetingId: 'live',
    })

    eventHandler({ kind: 'transcription-state', meetingId: 'live', refresh: true })
    await vi.waitFor(() => expect(loadMeetingSnapshot).toHaveBeenCalledTimes(1))

    expect(store.activeMeeting.transcription).toBe('failed')
  })

  it('loads older meeting pages without discarding the selected library', async () => {
    const recent = {
      id: 'recent',
      title: 'Recent',
      lifecycle: 'ready',
      segments: [],
      jobs: [],
      gaps: [],
      channels: [],
    }
    const older = { ...recent, id: 'older', title: 'Older' }
    vi.mocked(loadMeetingSnapshot).mockResolvedValue({
      ...emptySnapshot,
      meetings: [recent],
      meetingsTruncated: true,
      nextMeetingsBefore: {
        createdAt: '2026-01-02T00:00:00Z',
        meetingId: 'recent',
      },
    })
    vi.mocked(loadMeetingLibraryPage).mockResolvedValue({
      meetings: [older],
      hasMore: false,
      nextBefore: null,
    })
    const store = useMeetingsStore()
    await store.initialize()

    await store.loadOlderMeetings()

    expect(store.meetings.map(meeting => meeting.id)).toEqual(['recent', 'older'])
    expect(store.meetingsTruncated).toBe(false)
  })
})
