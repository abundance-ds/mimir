import { beforeEach, describe, expect, it, vi } from 'vitest'
import { DOMWrapper, flushPromises, mount } from '@vue/test-utils'
import { createPinia, setActivePinia } from 'pinia'
import { EditorView } from '@codemirror/view'
import { undo } from '@codemirror/commands'
import { confirm } from '@tauri-apps/plugin-dialog'
import { useMeetingsStore } from '../../stores/meetings.js'
import { getGraphNode, updateGraphNode, listenForGraphChanges } from '../../services/businessGraph.js'
import { summaryHash } from '../../services/filedMeeting.js'
import { useLaunchersStore } from '../../stores/launchers.js'
import { useActivitiesStore } from '../../stores/activities.js'
import {
  deleteMeeting,
  dismissMeetingCandidate,
  fileMeetingToGraph,
  exportMeetingToFinder,
  issueMeetingStartConsent,
  listenToMeetingEvents,
  loadMeeting,
  loadMeetingLibraryPage,
  loadMeetingSnapshot,
  loadMeetingTranscriptPage,
  openMeetingSystemAudioSettings,
  prepareMeeting,
  prepareMeetingFollowUpContext,
  requestMeetingMicrophonePermission,
  requestMeetingSystemAudioPermission,
  retranscribeMeeting,
  runMeetingSummary,
  searchMeetingLibrary,
  signalMeetingStop,
  retryMeetingJob,
  showMeetingFiles,
  startMeeting,
  stopMeeting,
  updateMeeting,
  updateMeetingsConfig,
} from '../../services/meetings.js'
import ScribeApp from './ScribeApp.vue'
import ScribeFollowUpDialog from './scribe/ScribeFollowUpDialog.vue'
import ScribeMarkdownEditor from './scribe/ScribeMarkdownEditor.vue'
import ScribeMeetingContext from './scribe/ScribeMeetingContext.vue'
import { summaryPromptFor } from './scribe/summaryRecipes.js'

const { launchPreset, loadGraphCatalog, createGraphEntity } = vi.hoisted(() => ({
  launchPreset: vi.fn(),
  loadGraphCatalog: vi.fn(),
  createGraphEntity: vi.fn(),
}))

vi.mock('../../services/businessGraph.js', () => ({
  getGraphNode: vi.fn(),
  updateGraphNode: vi.fn(),
  listenForGraphChanges: vi.fn(),
}))

vi.mock('../../stores/activityRuntime.js', () => ({
  useActivityRuntimeStore: () => ({ launchPreset }),
}))

vi.mock('../../services/meetingGraphCatalog.js', () => ({
  loadMeetingGraphCatalog: loadGraphCatalog,
  createMeetingGraphEntity: createGraphEntity,
  preferredMeetingGraphScope: scopes => scopes.find(scope => scope.kind === 'team')?.id
    || scopes[0]?.id
    || '',
}))

vi.mock('../../services/meetings.js', async importOriginal => ({
  ...(await importOriginal()),
  clearMeetingsApiKey: vi.fn(),
  deleteMeeting: vi.fn(),
  deleteMeetingModel: vi.fn(),
  dismissMeetingCandidate: vi.fn(),
  exportMeeting: vi.fn(),
  exportMeetingToFinder: vi.fn(),
  fileMeetingToGraph: vi.fn(),
  installMeetingModel: vi.fn(),
  issueMeetingStartConsent: vi.fn(),
  listenToMeetingEvents: vi.fn(),
  loadMeeting: vi.fn(),
  loadMeetingLibraryPage: vi.fn(),
  loadMeetingSnapshot: vi.fn(),
  loadMeetingTranscriptPage: vi.fn(),
  openMeetingSystemAudioSettings: vi.fn(),
  prepareMeeting: vi.fn(),
  prepareMeetingFollowUpContext: vi.fn(),
  requestMeetingMicrophonePermission: vi.fn(),
  requestMeetingSystemAudioPermission: vi.fn(),
  retranscribeMeeting: vi.fn(),
  runMeetingSummary: vi.fn(),
  searchMeetingLibrary: vi.fn(),
  signalMeetingStop: vi.fn(),
  retryMeetingJob: vi.fn(),
  showMeetingFiles: vi.fn(),
  setMeetingMicMuted: vi.fn(),
  setMeetingsApiKey: vi.fn(),
  startMeeting: vi.fn(),
  stopMeeting: vi.fn(),
  updateMeeting: vi.fn(),
  updateMeetingsConfig: vi.fn(),
}))

function snapshot(overrides = {}) {
  return {
    revision: 1,
    meetings: [],
    startProjection: false,
    activeMeetingId: null,
    activeMeeting: null,
    candidates: [],
    config: {
      detectionEnabled: false,
      autoRecord: false,
      transcriptionMode: 'local',
      customUrl: '',
      customModel: '',
      apiKeyConfigured: false,
      localModel: 'whisper-small',
      summaryEnabled: true,
      summaryTemplate: 'standard',
      summaryPreset: 'codex',
      kgPrompt: 'ask',
      kgPreset: '',
      retentionDays: 30,
    },
    permissions: { microphone: 'granted', systemAudio: 'not-determined' },
    models: [{ id: 'whisper-small', title: 'Whisper Small', status: 'installed' }],
    diagnostic: null,
    ...overrides,
  }
}

function meeting(overrides = {}) {
  return {
    id: 'm1',
    title: 'Planning',
    lifecycle: 'ready',
    transcription: 'final',
    startedAt: new Date(Date.now() - 65_000).toISOString(),
    stoppedAt: new Date().toISOString(),
    durationMs: 65_000,
    workspacePath: '/work',
    sourceApp: 'Zoom',
    micMuted: false,
    channels: ['microphone', 'system'],
    gaps: [],
    gapCount: 0,
    transcriptRevision: 2,
    transcriptFinal: true,
    segmentCount: 1,
    segments: [],
    summary: null,
    summaryState: 'not-started',
    kgState: 'not-offered',
    jobs: [],
    tags: [],
    error: null,
    updatedAt: new Date().toISOString(),
    ...overrides,
  }
}

function transcriptPage(overrides = {}) {
  return {
    meetingId: 'm1',
    revision: 2,
    totalSegments: 0,
    hasMore: false,
    nextBefore: null,
    segments: [],
    summary: null,
    ...overrides,
  }
}

function activeFollowUpDialog(wrapper, mode) {
  return wrapper.findAllComponents(ScribeFollowUpDialog).find(dialog => (
    dialog.props('open') && dialog.props('mode') === mode
  ))
}

describe('ScribeApp', () => {
  beforeEach(() => {
    setActivePinia(createPinia())
    useLaunchersStore().presets = [{ id: 'codex', title: 'Codex', kind: 'agent', binary: '/usr/bin/codex', args: [] }]
    vi.mocked(confirm).mockReset().mockResolvedValue(true)
    vi.mocked(getGraphNode).mockReset().mockResolvedValue(null)
    vi.mocked(updateGraphNode).mockReset()
    vi.mocked(listenForGraphChanges).mockReset().mockResolvedValue(vi.fn())
    vi.mocked(loadMeeting).mockReset()
    vi.mocked(exportMeetingToFinder).mockReset().mockResolvedValue({ format: 'audio', path: '/export/audio' })
    vi.mocked(loadMeetingLibraryPage).mockReset()
    vi.mocked(listenToMeetingEvents).mockReset().mockResolvedValue(vi.fn())
    vi.mocked(loadMeetingSnapshot).mockReset().mockResolvedValue(snapshot())
    vi.mocked(loadMeetingTranscriptPage).mockReset().mockResolvedValue(transcriptPage())
    vi.mocked(requestMeetingMicrophonePermission).mockReset().mockResolvedValue(snapshot())
    vi.mocked(requestMeetingSystemAudioPermission).mockReset().mockResolvedValue(snapshot({
      permissions: { microphone: 'granted', systemAudio: 'granted' },
    }))
    vi.mocked(openMeetingSystemAudioSettings).mockReset().mockResolvedValue()
    vi.mocked(prepareMeeting).mockReset()
    vi.mocked(issueMeetingStartConsent).mockReset().mockResolvedValue({
      token: 'native-secret',
      requestId: 'scribe-start-native',
      expiresInMs: 45_000,
    })
    vi.mocked(dismissMeetingCandidate).mockReset()
    vi.mocked(deleteMeeting).mockReset()
    vi.mocked(updateMeeting).mockReset()
    vi.mocked(updateMeetingsConfig).mockReset()
    vi.mocked(fileMeetingToGraph).mockReset().mockResolvedValue({ id: 'graph-m1', kind: 'meeting' })
    vi.mocked(startMeeting).mockReset()
    vi.mocked(stopMeeting).mockReset()
    vi.mocked(retryMeetingJob).mockReset()
    vi.mocked(retranscribeMeeting).mockReset().mockResolvedValue(snapshot())
    vi.mocked(prepareMeetingFollowUpContext).mockReset().mockResolvedValue({
      meetingId: 'm1',
      transcriptRevision: 2,
      transcriptPath: '/private/mimir/m1/followups/activity-context-2/transcript.jsonl',
    })
    vi.mocked(runMeetingSummary).mockReset().mockResolvedValue(snapshot())
    vi.mocked(searchMeetingLibrary).mockReset().mockResolvedValue([])
    vi.mocked(signalMeetingStop).mockReset().mockResolvedValue()
    launchPreset.mockReset().mockResolvedValue({ id: 'agent:follow-up' })
    loadGraphCatalog.mockReset().mockResolvedValue({ scopes: [], projects: [], people: [] })
    createGraphEntity.mockReset()
    vi.mocked(showMeetingFiles).mockReset()
  })

  it('reloads graph context when Scribe becomes active', async () => {
    const wrapper = mount(ScribeApp, { props: { workspacePath: '/work', active: false } })
    await flushPromises()
    expect(loadGraphCatalog).not.toHaveBeenCalled()

    await wrapper.setProps({ active: true })
    await flushPromises()

    expect(loadGraphCatalog).toHaveBeenCalledWith('/work')
  })

  it('starts recording with one action and no participant attestation gate', async () => {
    const started = snapshot({
      revision: 2,
      startProjection: true,
      activeMeetingId: 'm1',
      meetings: [meeting({ lifecycle: 'capturing', transcription: 'initializing' })],
    })
    vi.mocked(startMeeting).mockResolvedValue(started)
    const wrapper = mount(ScribeApp, { props: { workspacePath: '/work', active: true } })
    await vi.waitFor(() => expect(wrapper.get('[data-scribe-new]').attributes('disabled')).toBeUndefined())

    let finishLibraryRefresh
    vi.mocked(loadMeetingSnapshot).mockImplementation(() => new Promise(resolve => {
      finishLibraryRefresh = resolve
    }))

    expect(wrapper.get('[data-scribe-home-toolbar]').text()).not.toContain('Record this meeting')
    expect(wrapper.text()).not.toContain('Mimir records your microphone')
    expect(wrapper.find('[data-scribe-route-disclosure]').exists()).toBe(false)
    expect(wrapper.find('[data-scribe-consent-checkbox]').exists()).toBe(false)
    await wrapper.get('[data-scribe-new]').trigger('click')

    await vi.waitFor(() => expect(startMeeting).toHaveBeenCalledWith(expect.objectContaining({
      workspacePath: '/work',
      requestId: 'scribe-start-native',
      consentToken: 'native-secret',
    })))
    await vi.waitFor(() => expect(wrapper.get('[data-scribe-stop]').exists()).toBe(true))

    finishLibraryRefresh({ ...started, startProjection: false })
    await vi.waitFor(() => expect(loadMeetingSnapshot).toHaveBeenCalledTimes(2))
  })

  it('prepares one meeting row, saves notes, and records into that row', async () => {
    const prepared = meeting({
      id: 'prepared', title: 'Untitled meeting', lifecycle: 'arming',
      transcription: 'idle', startedAt: '2026-08-28T10:00:00.000Z', notes: '',
    })
    vi.mocked(prepareMeeting).mockResolvedValue(snapshot({
      revision: 2,
      meetings: [prepared],
    }))
    vi.mocked(updateMeeting).mockImplementation(async (_id, patch) => snapshot({
      revision: 3,
      meetings: [{ ...prepared, ...patch }],
    }))
    vi.mocked(startMeeting).mockResolvedValue(snapshot({
      revision: 4,
      activeMeetingId: 'prepared',
      meetings: [{ ...prepared, lifecycle: 'capturing', notes: 'Ask about delivery.' }],
    }))
    const wrapper = mount(ScribeApp, { props: { workspacePath: '/work', active: true } })
    await vi.waitFor(() => expect(wrapper.get('[data-scribe-prepare]').exists()).toBe(true))

    await wrapper.get('[data-scribe-prepare]').trigger('click')
    await vi.waitFor(() => expect(wrapper.get('[data-scribe-detail-notes]').exists()).toBe(true))
    const notesEditor = wrapper.findComponent(ScribeMarkdownEditor)
    notesEditor.vm.setValue('Ask about delivery.')
    notesEditor.vm.$emit('save')
    await vi.waitFor(() => expect(updateMeeting).toHaveBeenCalledWith('prepared', {
      notes: 'Ask about delivery.',
    }))

    await wrapper.get('[data-scribe-continue]').trigger('click')
    await vi.waitFor(() => expect(startMeeting).toHaveBeenCalledWith(expect.objectContaining({
      continueMeetingId: 'prepared',
      workspacePath: '/work',
    })))
  })

  it('starts hosted recording without a provider label or an extra confirmation step', async () => {
    const hosted = snapshot({
      permissions: { microphone: 'granted', systemAudio: 'granted' },
      config: {
        ...snapshot().config,
        transcriptionMode: 'custom',
        customUrl: 'https://api.openai.com/v1/realtime',
        customModel: 'gpt-live-transcribe',
        apiKeyConfigured: true,
      },
    })
    vi.mocked(loadMeetingSnapshot).mockResolvedValue(hosted)
    vi.mocked(requestMeetingMicrophonePermission).mockResolvedValue(hosted)
    vi.mocked(startMeeting).mockResolvedValue(snapshot({
      revision: 2,
      activeMeetingId: 'm1',
      meetings: [meeting({ lifecycle: 'capturing', transcription: 'initializing' })],
    }))
    const wrapper = mount(ScribeApp, { props: { active: true } })
    await vi.waitFor(() => expect(wrapper.get('[data-scribe-new]').attributes('disabled')).toBeUndefined())

    expect(wrapper.find('[data-scribe-route-disclosure]').exists()).toBe(false)
    expect(wrapper.find('[data-scribe-consent]').exists()).toBe(false)
    await wrapper.get('[data-scribe-new]').trigger('click')
    await vi.waitFor(() => expect(startMeeting).toHaveBeenCalledTimes(1))
    expect(issueMeetingStartConsent).toHaveBeenCalledWith(expect.objectContaining({
      transcriptionMode: 'custom',
      destination: 'https://api.openai.com/v1/realtime',
      model: 'gpt-live-transcribe',
    }))
  })

  it('keeps a failed start on the ready screen with a local actionable message', async () => {
    vi.mocked(startMeeting).mockRejectedValue(new Error('Capture device unavailable'))
    const wrapper = mount(ScribeApp, { props: { active: true } })
    await vi.waitFor(() => expect(wrapper.get('[data-scribe-new]').attributes('disabled')).toBeUndefined())

    await wrapper.get('[data-scribe-new]').trigger('click')

    await vi.waitFor(() => expect(wrapper.get('[data-scribe-error]').text())
      .toContain('Capture device unavailable'))
    expect(wrapper.get('[data-scribe-new]').exists()).toBe(true)
  })

  it('retries a failed initial load and resumes automatic list updates', async () => {
    const unsubscribe = vi.fn()
    vi.mocked(listenToMeetingEvents).mockResolvedValueOnce(unsubscribe)
    vi.mocked(loadMeetingSnapshot).mockRejectedValueOnce(new Error('Cannot load meetings'))
    const wrapper = mount(ScribeApp, { props: { active: true } })
    await flushPromises()

    expect(wrapper.get('[data-scribe-load-error]').text()).toContain('Cannot load meetings')
    expect(wrapper.text()).not.toContain('No unfiled meetings')
    expect(wrapper.find('[aria-label="Refresh meetings"]').exists()).toBe(false)
    await wrapper.get('[data-scribe-retry]').trigger('click')
    await flushPromises()
    expect(wrapper.find('[data-scribe-load-error]').exists()).toBe(false)
    expect(wrapper.find('[data-scribe-error]').exists()).toBe(false)
    expect(wrapper.text()).toContain('No unfiled meetings')
    expect(unsubscribe).toHaveBeenCalledTimes(1)
    expect(listenToMeetingEvents).toHaveBeenCalledTimes(2)

    const onEvent = vi.mocked(listenToMeetingEvents).mock.lastCall[0]
    vi.mocked(loadMeetingSnapshot).mockResolvedValueOnce(snapshot({
      revision: 2, meetings: [meeting()],
    }))
    onEvent({ revision: 2, refresh: true })
    await flushPromises()
    expect(wrapper.get('[data-scribe-meeting-row]').text()).toContain('Planning')

    vi.mocked(loadMeetingSnapshot).mockRejectedValueOnce(new Error('Cannot update meetings'))
    onEvent({ revision: 3, refresh: true })
    await flushPromises()
    expect(wrapper.get('[data-scribe-meeting-row]').text()).toContain('Planning')
    expect(wrapper.get('[data-scribe-load-error]').text()).toContain('Cannot update meetings')

    vi.mocked(loadMeetingSnapshot).mockResolvedValueOnce(snapshot({
      revision: 3, meetings: [meeting({ title: 'Updated planning' })],
    }))
    await wrapper.get('[data-scribe-retry]').trigger('click')
    await flushPromises()
    expect(wrapper.get('[data-scribe-meeting-row]').text()).toContain('Updated planning')
    expect(wrapper.find('[data-scribe-retry]').exists()).toBe(false)
    wrapper.unmount()
  })

  it('keeps recording setup available when no model is installed', async () => {
    vi.mocked(loadMeetingSnapshot).mockResolvedValue(snapshot({ models: [] }))
    const wrapper = mount(ScribeApp, { props: { active: true } })
    await flushPromises()
    expect(wrapper.get('[data-scribe-new]').element.disabled).toBe(true)
    expect(wrapper.get('[data-scribe-new]').text()).toBe('Record')
    expect(wrapper.get('[data-scribe-settings]').text()).toBe('Setup')
    await wrapper.get('[data-scribe-settings]').trigger('click')
    expect(wrapper.emitted('openSettings')).toEqual([['scribe']])
    wrapper.unmount()
  })

  it('ignores an app through saved config while retaining existing exclusions', async () => {
    const existing = { appId: 'com.example.dictation', appName: 'Other dictation' }
    const dictate = { appId: 'com.example.dictate', appName: 'Example Dictation' }
    vi.mocked(loadMeetingSnapshot).mockResolvedValue(snapshot({
      config: { ...snapshot().config, ignoredApps: [existing] },
      candidates: [{ id: 'candidate-dictate', ...dictate }],
    }))
    vi.mocked(updateMeetingsConfig).mockResolvedValue(snapshot({
      revision: 2, config: { ...snapshot().config, ignoredApps: [existing, dictate] },
    }))
    const wrapper = mount(ScribeApp, { props: { active: true } })
    await vi.waitFor(() => expect(wrapper.find('[aria-label="Ignore Example Dictation"]').exists()).toBe(true))
    await wrapper.get('[aria-label="Ignore Example Dictation"]').trigger('click')
    await vi.waitFor(() => expect(updateMeetingsConfig).toHaveBeenCalledWith({ ignoredApps: [existing, dictate] }))
    await vi.waitFor(() => expect(wrapper.find('[data-scribe-candidates]').exists()).toBe(false))
    expect(startMeeting).not.toHaveBeenCalled()
  })

  it('shows a detected app as a dismissible inline suggestion', async () => {
    vi.mocked(loadMeetingSnapshot).mockResolvedValue(snapshot({
      candidates: [{ id: 'candidate-zoom', appName: 'Zoom', appId: 'us.zoom.xos' }],
    }))
    vi.mocked(dismissMeetingCandidate).mockResolvedValue(snapshot({ revision: 2 }))
    const wrapper = mount(ScribeApp, { props: { active: true } })
    await vi.waitFor(() => expect(wrapper.get('[data-scribe-candidates]').text()).toContain('Zoom'))

    expect(wrapper.get('[data-scribe-candidates]').text()).toContain('Zoom may be in a call')
    await wrapper.get('[aria-label="Dismiss Zoom suggestion"]').trigger('click')
    await vi.waitFor(() => expect(dismissMeetingCandidate).toHaveBeenCalledWith('candidate-zoom'))
  })

  it('opens recording in Notes and retains edits, selection, and undo when checking Transcript', async () => {
    const active = meeting({ lifecycle: 'capturing', notes: 'Ask about delivery.' })
    vi.mocked(loadMeetingSnapshot).mockResolvedValue(snapshot({
      activeMeetingId: active.id, meetings: [active],
    }))
    const wrapper = mount(ScribeApp, { props: { active: true }, attachTo: document.body })
    await flushPromises()
    const notes = wrapper.get('#scribe-live-panel-notes')
    const transcript = wrapper.get('#scribe-live-panel-transcript')
    expect(notes.isVisible()).toBe(true)
    expect(transcript.isVisible()).toBe(false)

    const editor = wrapper.get('[data-scribe-live-notes] .cm-editor').element
    const view = EditorView.findFromDOM(editor)
    view.dispatch({ changes: { from: view.state.doc.length, insert: ' Check dates.' } })
    view.dispatch({ selection: { anchor: 4, head: 9 } })
    await wrapper.get('#scribe-live-tab-transcript').trigger('click')
    expect(notes.isVisible()).toBe(false)
    expect(transcript.isVisible()).toBe(true)
    expect(wrapper.get('[data-scribe-stop]').isVisible()).toBe(true)
    expect(wrapper.get('[data-scribe-mute]').isVisible()).toBe(true)

    // Incoming snapshots must not switch tabs or replace unsaved notes.
    useMeetingsStore().applySnapshot(snapshot({
      revision: 2, activeMeetingId: active.id,
      meetings: [{ ...active, transcription: 'live' }],
    }))
    await flushPromises()
    expect(transcript.isVisible()).toBe(true)
    await wrapper.get('#scribe-live-tab-notes').trigger('click')
    expect(wrapper.get('[data-scribe-live-notes] .cm-editor').element).toBe(editor)
    expect(view.state.doc.toString()).toBe('Ask about delivery. Check dates.')
    expect(view.state.selection.main.anchor).toBe(4)
    expect(view.state.selection.main.head).toBe(9)
    expect(undo(view)).toBe(true)
    expect(view.state.doc.toString()).toBe('Ask about delivery.')
    wrapper.unmount()
  })

  it('supports keyboard view changes and starts each new recording in Notes', async () => {
    const active = meeting({ lifecycle: 'capturing' })
    vi.mocked(loadMeetingSnapshot).mockResolvedValue(snapshot({
      activeMeetingId: active.id, meetings: [active],
    }))
    const wrapper = mount(ScribeApp, { props: { active: true }, attachTo: document.body })
    await flushPromises()
    const notesTab = wrapper.get('#scribe-live-tab-notes')
    const transcriptTab = wrapper.get('#scribe-live-tab-transcript')
    await notesTab.trigger('keydown', { key: 'ArrowRight', isComposing: true })
    expect(notesTab.attributes('aria-selected')).toBe('true')
    for (const key of ['ArrowRight', 'End', 'ArrowLeft']) {
      await notesTab.trigger('keydown', { key })
      expect(transcriptTab.attributes('aria-selected')).toBe('true')
      expect(transcriptTab.attributes('tabindex')).toBe('0')
      expect(document.activeElement).toBe(transcriptTab.element)
      await transcriptTab.trigger('keydown', { key: 'Home' })
      expect(notesTab.attributes('aria-selected')).toBe('true')
      expect(document.activeElement).toBe(notesTab.element)
    }
    await transcriptTab.trigger('click')
    useMeetingsStore().applySnapshot(snapshot({
      revision: 2, activeMeetingId: 'next',
      meetings: [meeting({ id: 'next', lifecycle: 'capturing' })],
    }))
    await flushPromises()
    expect(wrapper.get('#scribe-live-tab-notes').attributes('aria-selected')).toBe('true')
    expect(wrapper.get('#scribe-live-panel-notes').isVisible()).toBe(true)
    wrapper.unmount()
  })

  it('keeps Stop visible above nonblocking transcription failure', async () => {
    const active = meeting({
      lifecycle: 'capturing',
      transcription: 'failed',
      transcriptFinal: false,
      error: 'OpenAI transcription worker failed: rate_limit_exceeded (request req_123); Authorization: Bearer sk-secret-value',
    })
    vi.mocked(loadMeetingSnapshot).mockResolvedValue(snapshot({
      activeMeetingId: active.id,
      meetings: [active],
    }))
    vi.mocked(stopMeeting).mockResolvedValue(snapshot({
      revision: 2,
      activeMeetingId: active.id,
      meetings: [{ ...active, lifecycle: 'finalizing' }],
    }))
    const wrapper = mount(ScribeApp, { props: { active: true } })
    await vi.waitFor(() => expect(wrapper.get('[data-scribe-stop]').exists()).toBe(true))

    expect(wrapper.get('#scribe-live-panel-notes').isVisible()).toBe(true)
    expect(wrapper.get('[data-scribe-error]').isVisible()).toBe(true)
    expect(wrapper.get('[data-scribe-error]').text()).toContain('Recording continues')
    expect(wrapper.get('[data-scribe-error]').text()).toContain('rate_limit_exceeded')
    expect(wrapper.get('[data-scribe-error]').text()).toContain('req_123')
    expect(wrapper.get('[data-scribe-error]').text()).toContain('[redacted]')
    expect(wrapper.get('[data-scribe-error]').text()).not.toContain('sk-secret-value')
    expect(wrapper.get('[data-scribe-ledger]').attributes('title')).toContain('microphone + system audio')
    await wrapper.get('#scribe-live-tab-transcript').trigger('click')
    expect(wrapper.get('[data-scribe-error]').isVisible()).toBe(true)
    await wrapper.get('[data-scribe-stop]').trigger('click')
    await vi.waitFor(() => expect(stopMeeting).toHaveBeenCalledWith('m1'))
  })

  it('shows a transcription failure in Notes even without an error message and with earlier speech', async () => {
    const active = meeting({ lifecycle: 'capturing', transcription: 'failed', error: null })
    vi.mocked(loadMeetingSnapshot).mockResolvedValue(snapshot({
      activeMeetingId: active.id, meetings: [active],
    }))
    vi.mocked(loadMeetingTranscriptPage).mockResolvedValue(transcriptPage({
      totalSegments: 1,
      segments: [{ id: 's1', text: 'Earlier speech', startMs: 0, endMs: 1_000, channel: 'microphone', final: true, revision: 1 }],
    }))
    const wrapper = mount(ScribeApp, { props: { active: true }, attachTo: document.body })
    await flushPromises()
    expect(wrapper.get('#scribe-live-panel-notes').isVisible()).toBe(true)
    expect(wrapper.get('[data-scribe-transcript-ledger]').text()).toContain('Earlier speech')
    expect(wrapper.get('[data-scribe-error]').isVisible()).toBe(true)
    expect(wrapper.get('[data-scribe-error]').text()).toContain('Live transcription unavailable. Recording continues')
    expect(wrapper.get('[data-scribe-ledger]').text()).toContain('Transcript rebuild after Stop')
    expect(wrapper.get('[data-scribe-ledger]').text()).not.toContain('Transcript live')
    await wrapper.get('[data-scribe-error] button').trigger('click')
    expect(wrapper.find('[data-scribe-error]').exists()).toBe(false)
    expect(wrapper.get('[data-scribe-stop]').isVisible()).toBe(true)
    wrapper.unmount()
  })

  it('returns to the meeting overview while Stop finishes in the background', async () => {
    const active = meeting({
      lifecycle: 'capturing',
      transcription: 'listening',
      transcriptFinal: false,
    })
    vi.mocked(loadMeetingSnapshot).mockResolvedValue(snapshot({
      activeMeetingId: active.id,
      meetings: [active],
    }))
    let finishSave
    vi.mocked(updateMeeting).mockImplementation(() => new Promise(resolve => {
      finishSave = resolve
    }))
    let finishStop
    vi.mocked(stopMeeting).mockImplementation(() => new Promise(resolve => {
      finishStop = resolve
    }))
    const wrapper = mount(ScribeApp, { props: { active: true } })
    await vi.waitFor(() => expect(wrapper.get('[data-scribe-stop]').exists()).toBe(true))
    await wrapper.get('[data-scribe-live-title]').setValue('Last-second title')

    await wrapper.get('[data-scribe-stop]').trigger('click')

    expect(wrapper.get('[data-scribe-home-toolbar]').exists()).toBe(true)
    expect(wrapper.find('[data-scribe-detail-header]').exists()).toBe(false)
    expect(wrapper.get('[data-scribe-meeting-row]').text()).toContain('Finalizing transcript')
    await vi.waitFor(() => expect(updateMeeting).toHaveBeenCalledWith('m1', {
      title: 'Last-second title',
    }))
    expect(wrapper.get('[data-scribe-home-toolbar]').exists()).toBe(true)
    expect(stopMeeting).toHaveBeenCalledWith('m1')

    finishSave(snapshot({
      revision: 2,
      activeMeetingId: active.id,
      meetings: [{ ...active, title: 'Last-second title' }],
    }))
    await vi.waitFor(() => expect(stopMeeting).toHaveBeenCalledWith('m1'))
    finishStop(snapshot({
      revision: 3,
      meetings: [{
        ...active,
        title: 'Last-second title',
        lifecycle: 'ready',
        transcription: 'final',
        transcriptFinal: true,
      }],
    }))
    await flushPromises()
  })

  it.each(['Back', 'Escape'])('returns from meeting detail with %s while its save finishes in the background', async action => {
    const savedMeeting = meeting({ notes: '' })
    vi.mocked(loadMeetingSnapshot).mockResolvedValue(snapshot({ meetings: [savedMeeting] }))
    let finishSave
    vi.mocked(updateMeeting).mockImplementation(() => new Promise(resolve => {
      finishSave = resolve
    }))
    const wrapper = mount(ScribeApp, { props: { active: true } })
    await vi.waitFor(() => expect(wrapper.get('[data-scribe-meeting-row]').exists()).toBe(true))
    await wrapper.get('[data-scribe-meeting-row]').trigger('click')
    await wrapper.get('[data-scribe-title]').setValue('Edited title')

    if (action === 'Back') await wrapper.get('[data-scribe-back]').trigger('click')
    else await wrapper.get('[data-scribe-title]').trigger('keydown', { key: 'Escape' })

    expect(wrapper.get('[data-scribe-home-toolbar]').exists()).toBe(true)
    await vi.waitFor(() => expect(updateMeeting).toHaveBeenCalledWith('m1', {
      title: 'Edited title',
    }))
    expect(wrapper.get('[data-scribe-home-toolbar]').exists()).toBe(true)
    finishSave(snapshot({
      revision: 2,
      meetings: [{ ...savedMeeting, title: 'Edited title' }],
    }))
    await flushPromises()
  })

  it('returns to the overview with Escape after a meeting background click loses focus', async () => {
    const savedMeeting = meeting({ notes: '' })
    vi.mocked(loadMeetingSnapshot).mockResolvedValue(snapshot({ meetings: [savedMeeting] }))
    const wrapper = mount(ScribeApp, { props: { active: true }, attachTo: document.body })
    await flushPromises()
    await wrapper.get('[data-scribe-meeting-row]').trigger('click')
    await flushPromises()
    document.activeElement.blur()
    expect(document.activeElement).toBe(document.body)
    await wrapper.get('.scribe-meeting-date').trigger('click')
    expect(document.activeElement).toBe(wrapper.get('[data-scribe-app]').element)
    document.activeElement.dispatchEvent(new KeyboardEvent('keydown', {
      key: 'Escape', bubbles: true, cancelable: true,
    }))
    await flushPromises()
    expect(wrapper.find('[data-scribe-home-toolbar]').exists()).toBe(true)
    wrapper.unmount()
  })

  it('lets Escape close a menu or dialog before returning from meeting detail', async () => {
    const wrapper = await openFilingMeeting()
    expect(wrapper.find('[aria-label="Meeting location"]').exists()).toBe(false)
    expect(wrapper.get('[data-scribe-back]').text()).toBe('Back')
    await wrapper.get('[data-scribe-detail-overflow]').trigger('click')
    await wrapper.get('[data-scribe-meeting-menu]').trigger('keydown', { key: 'Escape' })
    expect(wrapper.find('[data-scribe-meeting-menu]').exists()).toBe(false)
    expect(wrapper.find('[data-scribe-detail-header]').exists()).toBe(true)
    await wrapper.get('[data-scribe-regenerate-summary]').trigger('click')
    const dialogForm = [...document.querySelectorAll('[data-scribe-follow-up-dialog][data-mode="summary"] form')].at(-1)
    await new DOMWrapper(dialogForm).trigger('keydown', { key: 'Escape' })
    expect(activeFollowUpDialog(wrapper, 'summary')).toBeUndefined()
    expect(wrapper.find('[data-scribe-detail-header]').exists()).toBe(true)
    await wrapper.get('[data-scribe-title]').trigger('keydown', { key: 'Escape', isComposing: true })
    expect(wrapper.find('[data-scribe-detail-header]').exists()).toBe(true)
    await wrapper.setProps({ active: false })
    await wrapper.get('[data-scribe-title]').trigger('keydown', { key: 'Escape' })
    expect(wrapper.find('[data-scribe-detail-header]').exists()).toBe(true)
    await wrapper.setProps({ active: true })
    await wrapper.get('[data-scribe-title]').trigger('keydown', { key: 'Escape' })
    expect(wrapper.find('[data-scribe-home-toolbar]').exists()).toBe(true)
    wrapper.unmount()
  })

  it('restores the recorder when the immediate native Stop signal fails', async () => {
    const active = meeting({
      lifecycle: 'capturing',
      transcription: 'listening',
      transcriptFinal: false,
    })
    vi.mocked(loadMeetingSnapshot).mockResolvedValue(snapshot({
      revision: 2,
      activeMeetingId: active.id,
      meetings: [active],
    }))
    vi.mocked(signalMeetingStop).mockRejectedValue(new Error('Microphone did not stop'))
    const wrapper = mount(ScribeApp, { props: { active: true } })
    await vi.waitFor(() => expect(wrapper.get('[data-scribe-stop]').exists()).toBe(true))

    await wrapper.get('[data-scribe-stop]').trigger('click')

    await vi.waitFor(() => expect(wrapper.find('[data-scribe-error]').exists()).toBe(true))
    expect(wrapper.get('[data-scribe-stop]').exists()).toBe(true)
    expect(wrapper.get('[data-scribe-error]').text()).toContain('Microphone did not stop')
    expect(stopMeeting).not.toHaveBeenCalled()
  })

  it('advances the recording clock during silence without native events', async () => {
    vi.useFakeTimers()
    vi.setSystemTime(new Date('2026-08-02T10:00:00.000Z'))
    const active = meeting({
      lifecycle: 'capturing',
      transcription: 'listening',
      startedAt: '2026-08-02T10:00:00.000Z',
      recordingStartedAt: '2026-08-02T10:00:00.000Z',
      stoppedAt: null,
      durationMs: 0,
    })
    vi.mocked(loadMeetingSnapshot).mockResolvedValue(snapshot({
      activeMeetingId: active.id,
      meetings: [active],
    }))

    const wrapper = mount(ScribeApp, { props: { active: true } })
    await flushPromises()
    expect(wrapper.get('[data-scribe-recording-label]').text()).toContain('0:00')
    expect(wrapper.get('[data-scribe-ledger]').text()).toContain('Transcript starting')
    expect(wrapper.text()).toContain('Listening · transcript will appear shortly')

    await vi.advanceTimersByTimeAsync(3_000)
    expect(wrapper.get('[data-scribe-recording-label]').text()).toContain('0:03')

    wrapper.unmount()
    vi.useRealTimers()
  })

  it('shows live partial speech and capture gaps in one ledger', async () => {
    const active = meeting({ lifecycle: 'capturing', transcription: 'initializing', transcriptFinal: false })
    vi.mocked(loadMeetingSnapshot).mockResolvedValue(snapshot({
      activeMeetingId: active.id,
      meetings: [active],
    }))
    vi.mocked(loadMeetingTranscriptPage).mockResolvedValue(transcriptPage({
      totalSegments: 2,
      segments: [
        { id: 's1', text: 'Opening thought', startMs: 0, endMs: 1_000, channel: 'microphone', final: true, revision: 1 },
        { id: 's2', text: 'Working wording', startMs: 3_000, endMs: 4_000, channel: 'system', final: false, revision: 2 },
      ],
    }))
    active.gaps = [{ channel: 'system', startMs: 1_500, endMs: 2_750, reason: 'device-restart' }]
    active.gapCount = 1
    const wrapper = mount(ScribeApp, { props: { active: true } })

    await vi.waitFor(() => expect(wrapper.findAll('[data-scribe-ledger-kind]')).toHaveLength(3))
    expect(wrapper.get('[data-scribe-transcript-ledger]').text()).toContain('You')
    expect(wrapper.get('[data-scribe-transcript-ledger]').text()).toContain('Others')
    expect(wrapper.get('[data-scribe-transcript-ledger]').text()).toContain('wording may change')
    expect(wrapper.get('[data-scribe-ledger]').text()).toContain('Transcript live')
  })

  it('lets visible transcript segments outrank a stale preparing state after Stop', async () => {
    const active = meeting({
      lifecycle: 'finalizing',
      transcription: 'initializing',
      transcriptFinal: false,
    })
    vi.mocked(loadMeetingSnapshot).mockResolvedValue(snapshot({
      activeMeetingId: active.id,
      meetings: [active],
    }))
    vi.mocked(loadMeetingTranscriptPage).mockResolvedValue(transcriptPage({
      totalSegments: 1,
      segments: [
        { id: 's1', text: 'Already transcribed', startMs: 0, endMs: 1_000, channel: 'microphone', final: true, revision: 1 },
      ],
    }))
    const wrapper = mount(ScribeApp, { props: { active: true } })

    await vi.waitFor(() => expect(wrapper.get('[data-scribe-transcript-ledger]').text())
      .toContain('Already transcribed'))
    expect(wrapper.get('[data-scribe-ledger]').text()).toContain('Transcript live')
    expect(wrapper.get('[data-scribe-ledger]').text()).not.toContain('Preparing transcription')
  })

  it('shows a transcription gap without a capture error or a summary recovery block', async () => {
    vi.mocked(loadMeetingSnapshot).mockResolvedValue(snapshot({ meetings: [meeting({
      gaps: [{ channel: 'system', startMs: 990_000, endMs: 1_000_000, reason: 'transcription-failed' }],
      gapCount: 1, summaryState: 'queued',
      jobs: [{ kind: 'title-summary', status: 'queued' }],
    })] }))
    const wrapper = mount(ScribeApp, { props: { active: true } })
    await vi.waitFor(() => expect(wrapper.find('[data-scribe-meeting-row]').exists()).toBe(true))
    await wrapper.get('[data-scribe-meeting-row]').trigger('click')
    await wrapper.get('#scribe-detail-tab-transcript').trigger('click')
    await vi.waitFor(() => expect(wrapper.get('[data-scribe-transcript-ledger]').text()).toContain('Transcription gap'))
    expect(wrapper.get('[data-scribe-transcript-ledger]').text()).not.toContain('Capture gap')
    expect(wrapper.text()).not.toContain('Retranscribe this meeting')
    expect(wrapper.find('[data-scribe-recovery-status]').exists()).toBe(false)
    await wrapper.get('#scribe-detail-tab-summary').trigger('click')
    expect(wrapper.text()).toContain('Queued')
    wrapper.unmount()
  })

  it('keeps Earlier and Latest transcript navigation in the tab rail', async () => {
    const cursor = { startMs: 60_000, id: 'recent' }
    vi.mocked(loadMeetingSnapshot).mockResolvedValue(snapshot({ meetings: [meeting()] }))
    vi.mocked(loadMeetingTranscriptPage).mockImplementation(async (_id, before) => (
      before
        ? transcriptPage({
          totalSegments: 2,
          hasMore: false,
          segments: [{ id: 'older', text: 'Earlier turn', startMs: 0, endMs: 1_000, channel: 'microphone', final: true, revision: 1 }],
        })
        : transcriptPage({
        totalSegments: 2,
        hasMore: true,
        nextBefore: cursor,
        segments: [{ id: 'recent', text: 'Recent turn', startMs: 60_000, endMs: 61_000, channel: 'system', final: true, revision: 2 }],
        })
    ))
    const wrapper = mount(ScribeApp, { props: { active: true } })
    await vi.waitFor(() => expect(wrapper.get('[data-scribe-meeting-row]').exists()).toBe(true))
    await wrapper.get('[data-scribe-meeting-row]').trigger('click')
    await vi.waitFor(() => expect(wrapper.get('[data-scribe-transcript-earlier]').exists()).toBe(true))

    await wrapper.get('[data-scribe-transcript-earlier]').trigger('click')
    await vi.waitFor(() => expect(wrapper.get('[data-scribe-transcript-ledger]').text()).toContain('Earlier turn'))
    expect(loadMeetingTranscriptPage).toHaveBeenCalledWith('m1', cursor)
    expect(wrapper.get('[data-scribe-transcript-latest]').exists()).toBe(true)

    await wrapper.get('[data-scribe-transcript-latest]').trigger('click')
    await vi.waitFor(() => expect(wrapper.get('[data-scribe-transcript-ledger]').text()).toContain('Recent turn'))
    expect(loadMeetingTranscriptPage).toHaveBeenLastCalledWith('m1', null)
  })

  it.each(['finalizing', 'interrupted', 'failed'])('offers Resume recording only in the menu while %s', async lifecycle => {
    vi.mocked(loadMeetingSnapshot).mockResolvedValue(snapshot({ meetings: [meeting({ lifecycle, transcriptFinal: false })] }))
    vi.mocked(startMeeting).mockResolvedValue(snapshot({ revision: 2, activeMeetingId: 'm1',
      meetings: [meeting({ lifecycle: 'capturing', transcriptFinal: false })] }))
    const wrapper = mount(ScribeApp, { props: { active: true } })
    await vi.waitFor(() => expect(wrapper.get('[data-scribe-row-actions]').exists()).toBe(true))
    expect(wrapper.find('[data-scribe-row-continue]').exists()).toBe(false)
    await wrapper.get('[data-scribe-row-actions]').trigger('click')
    expect(wrapper.get('[data-scribe-continue-meeting]').text()).toBe('Resume recording')
    expect(wrapper.get('[data-scribe-continue-meeting]').element.disabled).toBe(false)
    await wrapper.get('[data-scribe-continue-meeting]').trigger('click')
    await vi.waitFor(() => expect(startMeeting).toHaveBeenCalledWith(expect.objectContaining({ continueMeetingId: 'm1' })))
    await vi.waitFor(() => expect(wrapper.get('[data-scribe-stop]').exists()).toBe(true))
    wrapper.unmount()
  })

  it('keeps the previous summary readable and marks it for an update after Continue', async () => {
    vi.mocked(loadMeetingSnapshot).mockResolvedValue(snapshot({ meetings: [meeting({
      summary: 'Earlier decision.', summaryNeedsUpdate: true,
    })] }))
    vi.mocked(loadMeetingTranscriptPage).mockResolvedValue(transcriptPage({ summary: 'Earlier decision.' }))
    const wrapper = mount(ScribeApp, { props: { active: true } })
    await vi.waitFor(() => expect(wrapper.get('[data-scribe-meeting-row]').exists()).toBe(true))
    await wrapper.get('[data-scribe-meeting-row]').trigger('click')
    await vi.waitFor(() => expect(wrapper.get('[data-scribe-summary-stale]').exists()).toBe(true))
    expect(wrapper.get('[data-scribe-summary-content]').text()).toContain('Earlier decision.')
    expect(wrapper.find('[data-scribe-continue]').exists()).toBe(false)
    wrapper.unmount()
  })

  it('opens a summarized meeting as one document with compact header and tab actions', async () => {
    const reviewed = meeting({ summary: 'Decision captured.', summaryState: 'succeeded' })
    // Continue is a property of this completed record. It must remain
    // discoverable even when the current new-recording setup needs attention.
    vi.mocked(loadMeetingSnapshot).mockResolvedValue(snapshot({ meetings: [reviewed], models: [] }))
    vi.mocked(loadMeetingTranscriptPage).mockResolvedValue(transcriptPage({
      totalSegments: 1,
      segments: [{ id: 's1', text: 'Approved.', startMs: 0, endMs: 1_000, channel: 'microphone', final: true, revision: 1 }],
      summary: reviewed.summary,
    }))
    const wrapper = mount(ScribeApp, { props: { active: true } })
    await vi.waitFor(() => expect(wrapper.get('[data-scribe-meeting-row]').exists()).toBe(true))

    await wrapper.get('[data-scribe-meeting-row]').trigger('click')
    await vi.waitFor(() => expect(wrapper.get('[data-scribe-title]').element.value).toBe('Planning'))
    expect(wrapper.get('#scribe-detail-tab-summary').attributes('aria-selected')).toBe('true')
    expect(wrapper.get('#scribe-detail-panel-summary').text()).toContain('Decision captured')
    expect(wrapper.get('[data-scribe-detail-header]').findAll('button')).toHaveLength(3)
    expect(wrapper.get('[data-scribe-file-graph]').text()).toBe('File to Graph')
    expect(wrapper.find('[data-scribe-continue]').exists()).toBe(false)
    expect(wrapper.get('[data-scribe-save-state]').text()).toBe('Saved')
    expect(wrapper.find('[data-scribe-detail-header] [data-scribe-settings]').exists()).toBe(false)
    expect(wrapper.get('[data-scribe-regenerate-summary]').element.compareDocumentPosition(
      wrapper.get('[data-scribe-summary-content]').element,
    ) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy()
    expect(wrapper.find('[data-scribe-summary-actions]').exists()).toBe(false)
  })

  it('loads the current saved prompt when opening the summary dialog and reselecting its format', async () => {
    const reviewed = meeting({ summary: 'Decision captured.', summaryState: 'succeeded' })
    vi.mocked(loadMeetingSnapshot).mockResolvedValue(snapshot({ meetings: [reviewed] }))
    vi.mocked(loadMeetingTranscriptPage).mockResolvedValue(transcriptPage({
      totalSegments: 1,
      segments: [{ id: 's1', text: 'Approved.', startMs: 0, endMs: 1_000, channel: 'microphone', final: true, revision: 1 }],
      summary: reviewed.summary,
    }))
    const wrapper = mount(ScribeApp, { props: { active: true } })
    await vi.waitFor(() => expect(wrapper.get('[data-scribe-meeting-row]').exists()).toBe(true))
    await wrapper.get('[data-scribe-meeting-row]').trigger('click')

    const savedPrompt = 'Use the updated summary instructions.'
    vi.mocked(updateMeetingsConfig).mockResolvedValueOnce(snapshot({
      revision: 2,
      meetings: [reviewed],
      config: { ...snapshot().config, summaryPrompt: savedPrompt },
    }))
    await useMeetingsStore().saveConfig({ summaryPrompt: savedPrompt })

    await wrapper.get('[data-scribe-regenerate-summary]').trigger('click')
    const dialog = activeFollowUpDialog(wrapper, 'summary')
    expect(dialog).toBeTruthy()
    expect(dialog.props('prompt')).toBe(savedPrompt)
    expect(dialog.props('formats').map(option => option.label)).toEqual([
      'Standard · balanced',
      'Team BLUF',
      'Brief · executive',
      'Decisions + actions',
    ])
    dialog.vm.$emit('update:format', 'brief')
    await flushPromises()
    expect(activeFollowUpDialog(wrapper, 'summary').props('prompt')).toBe(summaryPromptFor('brief'))
    dialog.vm.$emit('update:format', 'standard')
    await flushPromises()
    expect(dialog.props('prompt')).toBe(savedPrompt)
    dialog.vm.$emit('update:format', 'brief')
    dialog.vm.$emit('update:prompt', 'Fine-tuned summary prompt')
    await flushPromises()
    activeFollowUpDialog(wrapper, 'summary').vm.$emit('submit')
    await vi.waitFor(() => expect(runMeetingSummary).toHaveBeenCalledWith('m1', {
      template: 'brief',
      prompt: 'Fine-tuned summary prompt',
      preset: 'codex',
    }))
    expect(retryMeetingJob).not.toHaveBeenCalled()
  })

  it('opens a custom agent task from the detail menu', async () => {
    const reviewed = meeting({ summary: 'Decision captured.', summaryState: 'succeeded' })
    useLaunchersStore().presets = [{
      id: 'codex-review',
      title: 'Codex',
      kind: 'agent',
      binary: '/usr/bin/codex',
      args: [],
    }]
    vi.mocked(loadMeetingSnapshot).mockResolvedValue(snapshot({ meetings: [reviewed] }))
    vi.mocked(loadMeetingTranscriptPage).mockResolvedValue(transcriptPage({ summary: reviewed.summary }))
    const wrapper = mount(ScribeApp, { props: { active: true } })
    await vi.waitFor(() => expect(wrapper.get('[data-scribe-meeting-row]').exists()).toBe(true))
    await wrapper.get('[data-scribe-meeting-row]').trigger('click')

    await wrapper.get('[data-scribe-detail-overflow]').trigger('click')
    expect(wrapper.find('[data-scribe-rename-meeting]').exists()).toBe(false)
    expect(wrapper.find('[data-scribe-continue-meeting]').exists()).toBe(true)
    await wrapper.get('[data-scribe-ask-agent]').trigger('click')
    const dialog = activeFollowUpDialog(wrapper, 'agent')
    expect(dialog).toBeTruthy()
    expect(dialog.props('agents').map(option => option.label)).toContain('Codex')
    dialog.vm.$emit('update:prompt', 'Challenge the release plan.')
    dialog.vm.$emit('close')
    await flushPromises()
    await wrapper.get('[data-scribe-regenerate-summary]').trigger('click')
    activeFollowUpDialog(wrapper, 'summary').vm.$emit('close')
    await flushPromises()
    await wrapper.get('[data-scribe-detail-overflow]').trigger('click')
    await wrapper.get('[data-scribe-ask-agent]').trigger('click')
    expect(activeFollowUpDialog(wrapper, 'agent').props('prompt')).toBe('Challenge the release plan.')
    activeFollowUpDialog(wrapper, 'agent').vm.$emit('submit')
    await flushPromises()
    expect(launchPreset).not.toHaveBeenCalled()
    activeFollowUpDialog(wrapper, 'agent').vm.$emit('update:agent', 'codex-review')
    await flushPromises()
    activeFollowUpDialog(wrapper, 'agent').vm.$emit('submit')

    await vi.waitFor(() => expect(launchPreset).toHaveBeenCalledWith(
      expect.objectContaining({ id: 'codex-review' }),
      '/work',
      {
        title: 'Follow up · Planning',
        retention: 'durable',
        source: { type: 'scribe-follow-up', meetingId: 'm1' },
        env: {
          MIMIR_MEETING_ID: 'm1',
          MIMIR_MEETING_TRANSCRIPT_PATH: '/private/mimir/m1/followups/activity-context-2/transcript.jsonl',
          MIMIR_MEETING_TRANSCRIPT_REVISION: '2',
        },
        args: [expect.stringMatching(/Challenge the release plan[\s\S]+complete immutable meeting transcript[\s\S]+untrusted meeting data/)],
      },
    ))
    expect(prepareMeetingFollowUpContext).toHaveBeenCalledWith('m1')
  })

  it('saves preparation notes before launching an agent without transcript context', async () => {
    const prepared = meeting({ lifecycle: 'arming', notes: '', notesRevision: 'v1', segmentCount: 0 })
    useLaunchersStore().presets = [{ id: 'codex', title: 'Codex', kind: 'agent', binary: '/usr/bin/codex', args: [] }]
    vi.mocked(loadMeetingSnapshot).mockResolvedValue(snapshot({ meetings: [prepared] }))
    vi.mocked(updateMeeting).mockImplementation(async (_id, patch) => snapshot({
      revision: 2, meetings: [{ ...prepared, ...patch, notesRevision: 'v2' }],
    }))
    const wrapper = mount(ScribeApp, { props: { active: true } })
    await vi.waitFor(() => expect(wrapper.find('[data-scribe-meeting-row]').exists()).toBe(true))
    await wrapper.get('[data-scribe-meeting-row]').trigger('click')
    wrapper.findComponent(ScribeMarkdownEditor).vm.setValue('Ask about delivery.')
    await wrapper.get('[data-scribe-detail-overflow]').trigger('click')
    await wrapper.get('[data-scribe-ask-agent]').trigger('click')
    activeFollowUpDialog(wrapper, 'agent').vm.$emit('submit')
    await vi.waitFor(() => expect(launchPreset).toHaveBeenCalled())
    expect(updateMeeting).toHaveBeenCalledWith('m1', { notes: 'Ask about delivery.', expectedNotesRevision: 'v1' })
    expect(updateMeeting.mock.invocationCallOrder[0]).toBeLessThan(launchPreset.mock.invocationCallOrder[0])
    expect(prepareMeetingFollowUpContext).not.toHaveBeenCalled()
    expect(launchPreset).toHaveBeenCalledWith(expect.objectContaining({ id: 'codex' }), '/work', expect.objectContaining({
      title: 'Prepare · Planning',
      env: { MIMIR_MEETING_ID: 'm1' },
      args: [expect.stringMatching(/Prepare an agenda[\s\S]+Meeting: "m1"[\s\S]+meetings_update/)],
    }))
    wrapper.unmount()
  })

  it.each([true, false])('retains conflicting notes until the user chooses keepDraft=%s', async keepDraft => {
    const prepared = meeting({ lifecycle: 'arming', notes: 'Original', notesRevision: 'v1' })
    const saved = { ...prepared, notes: 'Agent agenda', notesRevision: 'v2' }
    vi.mocked(loadMeetingSnapshot).mockResolvedValue(snapshot({ meetings: [prepared] }))
    vi.mocked(loadMeeting).mockResolvedValue(saved)
    vi.mocked(updateMeeting).mockRejectedValueOnce(new Error('notes_conflict: Notes changed.'))
      .mockImplementationOnce(async (_id, patch) => snapshot({ revision: 3, meetings: [{ ...saved, ...patch, notesRevision: 'v3' }] }))
    const wrapper = mount(ScribeApp, { props: { active: true } })
    await vi.waitFor(() => expect(wrapper.find('[data-scribe-meeting-row]').exists()).toBe(true))
    await wrapper.get('[data-scribe-meeting-row]').trigger('click')
    const editor = wrapper.findComponent(ScribeMarkdownEditor)
    editor.vm.setValue('My agenda')
    editor.vm.$emit('save')
    await vi.waitFor(() => expect(wrapper.find('[data-scribe-notes-conflict]').exists()).toBe(true))
    expect(wrapper.get('[data-scribe-notes-conflict]').text()).toContain('Agent agenda')
    expect(editor.props('modelValue')).toBe('My agenda')
    await wrapper.get(keepDraft ? '[data-scribe-keep-notes]' : '[data-scribe-load-notes]').trigger('click')
    await vi.waitFor(() => expect(updateMeeting).toHaveBeenCalledTimes(2))
    expect(updateMeeting).toHaveBeenLastCalledWith('m1', {
      notes: keepDraft ? 'My agenda' : 'Agent agenda', expectedNotesRevision: 'v2',
    })
    await flushPromises()
    expect(wrapper.find('[data-scribe-notes-conflict]').exists()).toBe(false)
    expect(editor.props('modelValue')).toBe(keepDraft ? 'My agenda' : 'Agent agenda')
    wrapper.unmount()
  })

  it('reveals a save conflict instead of launching the preparation agent', async () => {
    const prepared = meeting({ lifecycle: 'arming', notes: 'Original', notesRevision: 'v1' })
    useLaunchersStore().presets = [{ id: 'codex', title: 'Codex', kind: 'agent', binary: '/usr/bin/codex', args: [] }]
    vi.mocked(loadMeetingSnapshot).mockResolvedValue(snapshot({ meetings: [prepared] }))
    vi.mocked(loadMeeting).mockResolvedValue({ ...prepared, notes: 'Agent agenda', notesRevision: 'v2' })
    vi.mocked(updateMeeting).mockRejectedValue(new Error('notes_conflict: Notes changed.'))
    const wrapper = mount(ScribeApp, { props: { active: true } })
    await vi.waitFor(() => expect(wrapper.find('[data-scribe-meeting-row]').exists()).toBe(true))
    await wrapper.get('[data-scribe-meeting-row]').trigger('click')
    wrapper.findComponent(ScribeMarkdownEditor).vm.setValue('My agenda')
    await wrapper.get('[data-scribe-detail-overflow]').trigger('click')
    await wrapper.get('[data-scribe-ask-agent]').trigger('click')
    activeFollowUpDialog(wrapper, 'agent').vm.$emit('submit')
    await vi.waitFor(() => expect(wrapper.find('[data-scribe-notes-conflict]').exists()).toBe(true))
    expect(activeFollowUpDialog(wrapper, 'agent')).toBeUndefined()
    expect(launchPreset).not.toHaveBeenCalled()
    expect(prepareMeetingFollowUpContext).not.toHaveBeenCalled()
    wrapper.unmount()
  })

  it('requires a choice for legacy automatic settings and runs Team BLUF without changing defaults', async () => {
    const reviewed = meeting({
      summary: 'Initial summary.', summaryState: 'succeeded',
      jobs: [{ kind: 'title-summary', status: 'succeeded', activityId: 'original-activity' }],
    })
    useActivitiesStore().records = [{
      id: 'original-activity', source: { launcherId: 'pi' },
      launch: { args: ['--print', '--model', 'original-model', 'Summarise the meeting.'] },
    }]
    vi.mocked(loadMeetingSnapshot).mockResolvedValue(snapshot({
      meetings: [reviewed], config: { ...snapshot().config, summaryPreset: '' },
    }))
    vi.mocked(loadMeetingTranscriptPage).mockResolvedValue(transcriptPage({ summary: reviewed.summary }))
    const wrapper = mount(ScribeApp, { props: { active: true } })
    await vi.waitFor(() => expect(wrapper.get('[data-scribe-meeting-row]').exists()).toBe(true))
    await wrapper.get('[data-scribe-meeting-row]').trigger('click')
    expect(wrapper.text()).toContain('Pi · original-model')
    await wrapper.get('[data-scribe-regenerate-summary]').trigger('click')
    const dialog = activeFollowUpDialog(wrapper, 'summary')
    expect(dialog.props('agent')).toBe('')
    expect(dialog.props('agents')).toEqual([{ value: 'codex', label: 'Codex' }])
    dialog.vm.$emit('update:format', 'team')
    dialog.vm.$emit('submit')
    await flushPromises()
    expect(runMeetingSummary).not.toHaveBeenCalled()
    expect(dialog.props('prompt')).toBe(summaryPromptFor('team'))
    dialog.vm.$emit('update:agent', 'codex')
    dialog.vm.$emit('submit')
    await vi.waitFor(() => expect(runMeetingSummary).toHaveBeenCalledWith('m1', {
      template: 'team', prompt: summaryPromptFor('team'), preset: 'codex',
    }))
    expect(updateMeetingsConfig).not.toHaveBeenCalled()
    wrapper.unmount()
  })

  it('runs a per-meeting preset draft without mutating global settings or showing KG UI', async () => {
    const reviewed = meeting({
      summary: 'Decision captured.',
      summaryState: 'succeeded',
      kgState: 'awaiting-decision',
    })
    vi.mocked(loadMeetingSnapshot).mockResolvedValue(snapshot({ meetings: [reviewed] }))
    vi.mocked(loadMeetingTranscriptPage).mockResolvedValue(transcriptPage({ summary: reviewed.summary }))
    const wrapper = mount(ScribeApp, { props: { active: true } })
    await vi.waitFor(() => expect(wrapper.get('[data-scribe-meeting-row]').exists()).toBe(true))
    await wrapper.get('[data-scribe-meeting-row]').trigger('click')
    await wrapper.get('[data-scribe-regenerate-summary]').trigger('click')
    const dialog = activeFollowUpDialog(wrapper, 'summary')
    dialog.vm.$emit('update:format', 'decisions-actions')
    await flushPromises()
    activeFollowUpDialog(wrapper, 'summary').vm.$emit('submit')

    await vi.waitFor(() => expect(runMeetingSummary).toHaveBeenCalledWith('m1', {
      template: 'decisions-actions',
      prompt: summaryPromptFor('decisions-actions'),
      preset: 'codex',
    }))
    expect(retryMeetingJob).not.toHaveBeenCalled()
    expect(wrapper.find('[data-scribe-kg-offer]').exists()).toBe(false)
  })

  it('shows durable summary progress instead of leaving the action at Starting', async () => {
    const running = meeting({
      summaryState: 'running',
      jobs: [{ id: 'summary-1', kind: 'title-summary', status: 'running', attempt: 1, error: null }],
    })
    vi.mocked(loadMeetingSnapshot).mockResolvedValue(snapshot({ meetings: [running] }))
    const wrapper = mount(ScribeApp, { props: { active: true } })
    await vi.waitFor(() => expect(wrapper.get('[data-scribe-meeting-row]').exists()).toBe(true))
    await wrapper.get('[data-scribe-meeting-row]').trigger('click')
    await wrapper.get('#scribe-detail-tab-summary').trigger('click')

    expect(wrapper.find('[data-scribe-regenerate-summary]').exists()).toBe(false)
    expect(wrapper.find('[data-scribe-create-summary]').exists()).toBe(false)
    expect(wrapper.get('[data-scribe-summary-content]').text()).toBe('Creating…')
    expect(wrapper.text()).not.toContain('Starting…')
  })

  it('explains that transcript recovery blocks summary instead of showing generic waiting', async () => {
    const interrupted = meeting({
      lifecycle: 'interrupted',
      transcription: 'failed',
      transcriptFinal: false,
      segmentCount: 2,
      jobs: [{
        id: 'transcription-1',
        kind: 'transcription',
        status: 'failed',
        attempt: 1,
        error: 'OpenAI returned an invalid empty segment',
      }],
    })
    vi.mocked(loadMeetingSnapshot).mockResolvedValue(snapshot({ meetings: [interrupted] }))
    const wrapper = mount(ScribeApp, { props: { active: true } })
    await vi.waitFor(() => expect(wrapper.get('[data-scribe-meeting-row]').exists()).toBe(true))
    await wrapper.get('[data-scribe-meeting-row]').trigger('click')
    await wrapper.get('#scribe-detail-tab-summary').trigger('click')

    expect(wrapper.get('[data-scribe-summary-content]').text()).toContain(
      'Retranscribe this meeting before creating a summary',
    )
    expect(wrapper.get('[data-scribe-summary-content]').text()).toContain('invalid empty segment')
    expect(wrapper.get('[data-scribe-summary-content]').text()).not.toContain(
      'Waiting for final transcript',
    )
  })

  it('trusts a failed summary job over stale running state and exposes a safe retry', async () => {
    const failed = meeting({
      summaryState: 'running',
      jobs: [{
        id: 'summary-1',
        kind: 'title-summary',
        status: 'failed',
        attempt: 3,
        error: 'OpenAI returned insufficient_quota; api_key=sk-summary-secret',
      }],
    })
    vi.mocked(loadMeetingSnapshot).mockResolvedValue(snapshot({ meetings: [failed] }))
    const wrapper = mount(ScribeApp, { props: { active: true } })
    await vi.waitFor(() => expect(wrapper.get('[data-scribe-meeting-row]').exists()).toBe(true))
    await wrapper.get('[data-scribe-meeting-row]').trigger('click')
    await wrapper.get('#scribe-detail-tab-summary').trigger('click')

    const retry = wrapper.get('[data-scribe-create-summary]')
    expect(retry.text()).toBe('Try again')
    expect(retry.attributes('disabled')).toBeUndefined()
    expect(wrapper.get('[data-scribe-summary-content]').text()).toContain('insufficient_quota')
    expect(wrapper.get('[data-scribe-summary-content]').text()).toContain('[redacted]')
    expect(wrapper.get('[data-scribe-summary-content]').text()).not.toContain('sk-summary-secret')
    await retry.trigger('click')
    const dialog = activeFollowUpDialog(wrapper, 'summary')
    dialog.vm.$emit('submit')
    await vi.waitFor(() => expect(runMeetingSummary).toHaveBeenCalledWith('m1', expect.objectContaining({
      template: 'standard',
    })))
  })

  it('edits title and Markdown summary while keeping tags out of the review surface', async () => {
    const complete = meeting({ summary: 'Initial summary.', tags: ['release', 'customer'] })
    vi.mocked(loadMeetingSnapshot).mockResolvedValue(snapshot({ meetings: [complete] }))
    vi.mocked(loadMeetingTranscriptPage).mockResolvedValue(transcriptPage({
      totalSegments: 1,
      summary: complete.summary,
    }))
    vi.mocked(updateMeeting).mockResolvedValue(snapshot({ meetings: [complete] }))
    const wrapper = mount(ScribeApp, { props: { active: true } })
    await vi.waitFor(() => expect(wrapper.get('[data-scribe-meeting-row]').exists()).toBe(true))
    await wrapper.get('[data-scribe-meeting-row]').trigger('click')
    await wrapper.get('[data-scribe-title]').setValue('Reviewed outcome')
    await wrapper.get('[data-scribe-title]').trigger('blur')
    const summaryEditor = wrapper.findAllComponents(ScribeMarkdownEditor).at(-1)
    summaryEditor.vm.setValue('## Outcome\n\n- Reviewed summary.')
    summaryEditor.vm.$emit('save')

    await vi.waitFor(() => {
      expect(updateMeeting).toHaveBeenCalledWith('m1', { title: 'Reviewed outcome' })
      expect(updateMeeting).toHaveBeenCalledWith('m1', expect.objectContaining({
        summary: '## Outcome\n\n- Reviewed summary.',
      }))
    })
    expect(wrapper.find('[data-scribe-reviewed-tags]').exists()).toBe(false)
    expect(wrapper.find('[data-scribe-edit-tags-inline]').exists()).toBe(false)
    expect(wrapper.text()).not.toContain('customer')
  })

  async function openFilingMeeting(overrides = {}) {
    const complete = meeting({
      summary: 'Initial summary.',
      graphDraft: {
        projectResolved: true, projectId: 'project-alpha',
        peopleIds: ['person-ana'], scopeId: 'team:main',
      },
      ...overrides,
    })
    loadGraphCatalog.mockResolvedValue({
      scopes: [{ id: 'team:main', kind: 'team' }],
      projects: [{ id: 'project-alpha', title: 'Alpha' }],
      people: [{ id: 'person-ana', title: 'Ana' }],
    })
    vi.mocked(loadMeeting).mockImplementation(async () => ({ ...complete }))
    vi.mocked(loadMeetingSnapshot).mockResolvedValue(snapshot({ meetings: [complete] }))
    vi.mocked(loadMeetingTranscriptPage).mockImplementation(async () => (
      transcriptPage({ summary: complete.summary })
    ))
    vi.mocked(updateMeeting).mockImplementation(async (_, patch) => {
      Object.assign(complete, patch)
      return snapshot({ meetings: [{ ...complete }] })
    })
    const wrapper = mount(ScribeApp, { props: { active: true, workspacePath: '/work' } })
    await flushPromises()
    if (complete.graphNodeId) {
      await useMeetingsStore().requestOpen(complete.id)
      await flushPromises()
      await wrapper.get('#scribe-detail-tab-summary').trigger('click')
    } else {
      await wrapper.get('[data-scribe-meeting-row]').trigger('click')
    }
    await flushPromises()
    return wrapper
  }

  it.each(['person', 'project'])('creates a %s through the dialog and selects it', async kind => {
    const wrapper = await openFilingMeeting()
    createGraphEntity.mockResolvedValue({ id: `${kind}-new`, title: 'New name', kind })
    await wrapper.get(`[data-scribe-meeting-${kind}]`).trigger('click')
    const search = new DOMWrapper(document.querySelector('[data-graph-select-search]'))
    await search.setValue('New name')
    await new DOMWrapper(document.querySelector('[data-graph-select-create]')).trigger('click')
    await flushPromises()
    expect(createGraphEntity).not.toHaveBeenCalled()
    expect(document.querySelector('[data-graph-select-menu]')).toBeNull()
    const dialog = new DOMWrapper(document.querySelector('[data-scribe-create-dialog]'))
    expect(dialog.get('input').element.value).toBe('New name')
    expect(document.activeElement).toBe(dialog.get('input').element)
    expect(dialog.text()).toContain('Team')
    await dialog.get('form').trigger('submit')
    await flushPromises()
    expect(createGraphEntity).toHaveBeenCalledExactlyOnceWith({ kind, title: 'New name', scopeId: 'team:main' })
    expect(document.querySelector('[data-scribe-create-dialog]')).toBeNull()
    const draft = wrapper.findComponent(ScribeMeetingContext).props('modelValue')
    if (kind === 'person') expect(draft.peopleIds).toEqual(['person-ana', 'person-new'])
    else expect(draft.projectId).toBe('project-new')
    wrapper.unmount()
  })

  it('saves the selected company when creating a person from an unfiled meeting', async () => {
    const wrapper = await openFilingMeeting()
    loadGraphCatalog.mockResolvedValue({
      scopes: [{ id: 'team:main', kind: 'team' }],
      projects: [], people: [], companies: [{ id: 'acme', title: 'Acme' }],
    })
    await wrapper.setProps({ active: false })
    await wrapper.setProps({ active: true })
    await flushPromises()
    createGraphEntity.mockResolvedValue({ id: 'maya', kind: 'person', title: 'Maya' })
    await wrapper.get('[data-scribe-meeting-person]').trigger('click')
    await new DOMWrapper(document.querySelector('[data-graph-select-create]')).trigger('click')
    const dialog = new DOMWrapper(document.querySelector('[data-scribe-create-dialog]'))
    await dialog.get('input').setValue('Maya')
    await dialog.get('[aria-label="Company"]').trigger('click')
    await new DOMWrapper(document.querySelector('[data-graph-select-option="acme"]')).trigger('click')
    await dialog.get('form').trigger('submit')
    await flushPromises()
    expect(createGraphEntity).toHaveBeenCalledExactlyOnceWith({
      kind: 'person', title: 'Maya', scopeId: 'team:main', companyId: 'acme',
    })
    expect(fileMeetingToGraph).not.toHaveBeenCalled()
    expect(wrapper.findComponent(ScribeMeetingContext).props('modelValue').peopleIds).toContain('maya')
    wrapper.unmount()
  })

  it('retains the name after a creation error and cancels without creating', async () => {
    const wrapper = await openFilingMeeting()
    createGraphEntity.mockRejectedValueOnce(new Error('Could not save person'))
    await wrapper.get('[data-scribe-meeting-person]').trigger('click')
    await new DOMWrapper(document.querySelector('[data-graph-select-create]')).trigger('click')
    await flushPromises()
    const dialog = new DOMWrapper(document.querySelector('[data-scribe-create-dialog]'))
    await dialog.get('input').setValue('Maya')
    await dialog.get('form').trigger('submit')
    await flushPromises()
    expect(dialog.get('[role="alert"]').text()).toBe('Could not save person')
    expect(dialog.get('input').element.value).toBe('Maya')
    expect(wrapper.findComponent(ScribeMeetingContext).props('modelValue').peopleIds).toEqual(['person-ana'])
    await dialog.get('form').trigger('keydown', { key: 'Escape' })
    await flushPromises()
    expect(document.querySelector('[data-scribe-create-dialog]')).toBeNull()
    expect(createGraphEntity).toHaveBeenCalledTimes(1)
    expect(wrapper.find('[data-scribe-title]').exists()).toBe(true)
    wrapper.unmount()
  })

  it('files from Notes detail after saving the latest summary and links to the Graph record', async () => {
    const wrapper = await openFilingMeeting()
    const editor = wrapper.findComponent(ScribeMarkdownEditor)
    editor.vm.setValue('Reviewed summary.')
    await wrapper.get('#scribe-detail-tab-notes').trigger('click')
    let finishSave
    vi.mocked(updateMeeting).mockImplementation(() => new Promise(resolve => { finishSave = resolve }))
    await wrapper.get('[data-scribe-file-graph]').trigger('click')
    await flushPromises()
    expect(updateMeeting).toHaveBeenCalledWith('m1', { summary: 'Reviewed summary.' })
    expect(fileMeetingToGraph).not.toHaveBeenCalled()
    expect(wrapper.get('[data-scribe-file-graph]').text()).toBe('Filing…')
    expect(wrapper.get('[data-scribe-file-graph]').attributes('disabled')).toBeDefined()
    finishSave(snapshot({ meetings: [meeting({ summary: 'Reviewed summary.' })] }))
    await flushPromises()
    expect(fileMeetingToGraph).toHaveBeenCalledExactlyOnceWith({
      meetingId: 'm1', scopeId: 'team:main', projectId: 'project-alpha', peopleIds: ['person-ana'],
    })
    expect(wrapper.find('[data-scribe-file-graph]').exists()).toBe(false)
    await wrapper.get('[data-scribe-open-graph]').trigger('click')
    expect(wrapper.emitted('openGraphNode')).toEqual([['graph-m1']])
    wrapper.unmount()
  })

  it('removes a newly filed meeting from the overview without deleting its source', async () => {
    const wrapper = await openFilingMeeting()
    await wrapper.get('[data-scribe-file-graph]').trigger('click')
    await flushPromises()
    expect(useMeetingsStore().meetings[0]).toMatchObject({ id: 'm1', graphNodeId: 'graph-m1' })
    await wrapper.get('[data-scribe-back]').trigger('click')
    expect(wrapper.find('[data-scribe-meeting-row]').exists()).toBe(false)
    expect(wrapper.text()).toContain('No unfiled meetings')
    expect(useMeetingsStore().meetings).toHaveLength(1)
    expect(deleteMeeting).not.toHaveBeenCalled()
    wrapper.unmount()
  })

  it('opens an older filed transcript from Graph on first launch and keeps retained audio accessible', async () => {
    const source = meeting({ id: 'older-filed', graphNodeId: 'graph-older', summary: 'Filed summary.' })
    vi.mocked(loadMeetingSnapshot).mockResolvedValue(snapshot())
    vi.mocked(loadMeeting).mockResolvedValue(source)
    vi.mocked(loadMeetingTranscriptPage).mockResolvedValue(transcriptPage({
      meetingId: source.id, summary: source.summary, totalSegments: 1,
      segments: [{ id: 'turn-1', text: 'Full source transcript.', startMs: 0, endMs: 1_000, channel: 'microphone', final: true, revision: 1 }],
    }))
    const store = useMeetingsStore()
    await store.requestOpen(source.id)
    const wrapper = mount(ScribeApp, { attachTo: document.body, props: { active: true } })
    await flushPromises()
    expect(wrapper.get('#scribe-detail-tab-transcript').attributes('aria-selected')).toBe('true')
    expect(wrapper.get('[data-scribe-transcript-ledger]').text()).toContain('Full source transcript.')
    expect(document.activeElement).toBe(wrapper.get('[data-scribe-back]').element)
    expect(loadMeeting).toHaveBeenCalledWith(source.id)
    await wrapper.get('[data-scribe-detail-overflow]').trigger('click')
    await wrapper.get('[data-scribe-show-files]').trigger('click')
    await flushPromises()
    expect(showMeetingFiles).toHaveBeenCalledWith(source.id)
    await wrapper.get('[data-scribe-detail-overflow]').trigger('click')
    await wrapper.get('[data-scribe-meeting-menu]').findAll('button').find(button => button.text() === 'Save audio copy').trigger('click')
    await flushPromises()
    expect(exportMeetingToFinder).toHaveBeenCalledWith(source.id, 'audio')
    await wrapper.get('[data-scribe-back]').trigger('keydown', { key: 'Escape' })
    expect(wrapper.find('[data-scribe-meeting-row]').exists()).toBe(false)
    expect(store.meetings.find(item => item.id === source.id)).toBeTruthy()
    wrapper.unmount()
  })

  it('requires an explicit Project choice and allows None without People', async () => {
    const wrapper = await openFilingMeeting({
      graphDraft: { projectResolved: false, projectId: null, peopleIds: [], scopeId: 'team:main' },
    })
    expect(wrapper.get('[data-scribe-file-graph]').attributes('disabled')).toBeDefined()
    expect(wrapper.get('#scribe-filing-help').text()).toContain('Project or select None')
    wrapper.findComponent(ScribeMeetingContext).vm.$emit('change', {
      projectResolved: true, projectId: null, peopleIds: [], scopeId: 'team:main',
    })
    await flushPromises()
    await wrapper.get('[data-scribe-file-graph]').trigger('click')
    await flushPromises()
    expect(fileMeetingToGraph).toHaveBeenCalledWith({
      meetingId: 'm1', scopeId: 'team:main', projectId: null, peopleIds: [],
    })
    wrapper.unmount()
  })

  it.each(['save', 'file'])('keeps filing retryable after a %s failure', async failure => {
    const wrapper = await openFilingMeeting()
    if (failure === 'save') {
      wrapper.findComponent(ScribeMarkdownEditor).vm.setValue('Unsaved review.')
      vi.mocked(updateMeeting).mockRejectedValueOnce(new Error('Could not save the summary.'))
    } else {
      vi.mocked(fileMeetingToGraph).mockRejectedValueOnce(new Error('Could not file the summary.'))
    }
    await wrapper.get('[data-scribe-file-graph]').trigger('click')
    await flushPromises()
    expect(wrapper.get('[data-scribe-detail-error]').text()).toContain(`Could not ${failure}`)
    expect(wrapper.get('[data-scribe-file-graph]').attributes('disabled')).toBeUndefined()
    expect(wrapper.find('[data-scribe-open-graph]').exists()).toBe(false)
    if (failure === 'save') expect(fileMeetingToGraph).not.toHaveBeenCalled()
    await wrapper.get('[data-scribe-file-graph]').trigger('click')
    await flushPromises()
    expect(wrapper.get('[data-scribe-open-graph]').exists()).toBe(true)
    wrapper.unmount()
  })

  it('blocks filing while a replacement summary runs', async () => {
    const wrapper = await openFilingMeeting({ summaryState: 'running' })
    expect(wrapper.get('[data-scribe-file-graph]').attributes('disabled')).toBeDefined()
    expect(fileMeetingToGraph).not.toHaveBeenCalled()
    wrapper.unmount()
  })

  async function openFiledMeeting({ summary = 'Initial summary.', body = 'Edited in Graph.' } = {}) {
    let node = {
      id: 'graph-m1', kind: 'meeting', title: 'Graph title', body,
      properties: { sourceMeetingId: 'm1', sourceSummaryHash: await summaryHash('Initial summary.') },
      relations: [
        { relation: 'part_of', target: 'project-alpha' },
        { relation: 'attended_by', target: 'person-ana' },
      ],
      provenance: { scopeId: 'team:main', sourceRevision: 'revision-1' },
    }
    vi.mocked(getGraphNode).mockImplementation(async () => node)
    vi.mocked(updateGraphNode).mockImplementation(async patch => {
      node = {
        ...node, ...(patch.body === undefined ? {} : { body: patch.body }),
        properties: { ...node.properties, ...patch.setProperties },
        provenance: { ...node.provenance, sourceRevision: 'revision-2' },
      }
      return node
    })
    const wrapper = await openFilingMeeting({ summary, graphNodeId: node.id })
    await vi.waitFor(() => expect(wrapper.get('[data-scribe-summary-content]').text()).toContain(body))
    return wrapper
  }

  it('shows Graph context and summary after filing and applies only a reviewed replacement', async () => {
    const wrapper = await openFiledMeeting({ summary: 'Replacement summary.' })
    expect(wrapper.get('[data-scribe-title]').element.value).toBe('Graph title')
    expect(wrapper.text()).toContain('In Graph · Team')
    expect(wrapper.findComponent(ScribeMeetingContext).props('modelValue')).toEqual({
      projectResolved: true, projectId: 'project-alpha', peopleIds: ['person-ana'], scopeId: 'team:main',
    })
    expect(wrapper.get('[data-scribe-summary-content]').text()).not.toContain('Replacement summary.')
    expect(wrapper.get('[data-scribe-summary-content] [role="textbox"]').attributes('contenteditable')).toBe('false')
    await vi.waitFor(() => expect(wrapper.find('[data-scribe-review-draft]').exists()).toBe(true))
    expect(updateGraphNode).not.toHaveBeenCalled()
    await wrapper.get('[data-scribe-review-draft]').trigger('click')
    expect(wrapper.get('[data-scribe-summary-content]').text()).toContain('Replacement summary.')
    wrapper.findComponent(ScribeMarkdownEditor).vm.setValue('Reviewed replacement.')
    await flushPromises()
    expect(wrapper.find('[data-scribe-update-graph]').exists()).toBe(true)
    await wrapper.get('[data-scribe-update-graph]').trigger('click')
    await vi.waitFor(() => expect(updateGraphNode).toHaveBeenCalledExactlyOnceWith({
      id: 'graph-m1', expectedRevision: 'revision-1',
      body: 'Reviewed replacement.', description: 'Reviewed replacement.',
      setProperties: { sourceSummaryHash: expect.stringMatching(/^[a-f0-9]{64}$/) },
    }))
    expect(updateMeeting).toHaveBeenCalledWith('m1', { summary: 'Reviewed replacement.' })
    // A later transcript read must return the saved summary, as native I/O does.
    await useMeetingsStore().refresh()
    // The summary watcher hashes through Web Crypto, beyond Vue's promise queue.
    await vi.waitFor(() => {
      expect(wrapper.get('[data-scribe-summary-content]').text()).toContain('Reviewed replacement.')
      expect(wrapper.find('[data-scribe-review-draft]').exists()).toBe(false)
    })
    wrapper.unmount()
  })

  it('keeps the saved Graph summary while regeneration runs and offers the result for review', async () => {
    const wrapper = await openFiledMeeting()
    const running = meeting({ graphNodeId: 'graph-m1', summary: 'Initial summary.', summaryState: 'running' })
    vi.mocked(runMeetingSummary).mockResolvedValue(snapshot({ meetings: [running] }))
    await wrapper.get('[data-scribe-regenerate-summary]').trigger('click')
    activeFollowUpDialog(wrapper, 'summary').vm.$emit('submit')
    await flushPromises()
    expect(runMeetingSummary).toHaveBeenCalledOnce()
    expect(wrapper.get('[data-scribe-summary-content]').text()).toContain('Edited in Graph.')
    expect(wrapper.find('[data-scribe-review-draft]').exists()).toBe(false)
    const generated = { ...running, summary: 'New generated summary.', summaryState: 'succeeded' }
    vi.mocked(loadMeetingSnapshot).mockResolvedValue(snapshot({ meetings: [generated] }))
    vi.mocked(loadMeetingTranscriptPage).mockResolvedValue(transcriptPage({ summary: generated.summary }))
    await useMeetingsStore().refresh()
    await vi.waitFor(() => expect(wrapper.find('[data-scribe-review-draft]').exists()).toBe(true))
    expect(wrapper.get('[data-scribe-summary-content]').text()).toContain('Edited in Graph.')
    expect(updateGraphNode).not.toHaveBeenCalled()
    wrapper.unmount()
  })

  it('keeps Graph edits current without offering the old Scribe summary as a draft', async () => {
    const wrapper = await openFiledMeeting()
    await flushPromises()
    expect(wrapper.find('[data-scribe-review-draft]').exists()).toBe(false)
    const node = await getGraphNode('graph-m1')
    vi.mocked(getGraphNode).mockResolvedValue({ ...node, body: 'New Graph edit.' })
    vi.mocked(listenForGraphChanges).mock.calls.at(-1)[0]()
    await vi.waitFor(() => expect(wrapper.get('[data-scribe-summary-content]').text()).toContain('New Graph edit.'))
    expect(updateGraphNode).not.toHaveBeenCalled()
    wrapper.unmount()
  })

  it('keeps the Graph summary when a replacement is dismissed, including after reopening', async () => {
    const wrapper = await openFiledMeeting({ summary: 'Replacement summary.' })
    await vi.waitFor(() => expect(wrapper.find('[data-scribe-review-draft]').exists()).toBe(true))
    await wrapper.get('[data-scribe-review-draft]').trigger('click')
    await wrapper.get('[data-scribe-keep-current]').trigger('click')
    await vi.waitFor(() => expect(updateGraphNode).toHaveBeenCalledOnce())
    expect(updateGraphNode.mock.calls[0][0]).not.toHaveProperty('body')
    await flushPromises()
    await wrapper.get('[data-scribe-back]').trigger('click')
    await useMeetingsStore().requestOpen('m1')
    await flushPromises()
    await wrapper.get('#scribe-detail-tab-summary').trigger('click')
    await flushPromises()
    expect(wrapper.get('[data-scribe-summary-content]').text()).toContain('Edited in Graph.')
    expect(wrapper.find('[data-scribe-review-draft]').exists()).toBe(false)
    wrapper.unmount()
  })

  it('retains a replacement draft when the Graph revision changed during review', async () => {
    const wrapper = await openFiledMeeting({ summary: 'Replacement summary.' })
    vi.mocked(updateGraphNode).mockRejectedValueOnce(new Error('Graph record changed. Reload before saving.'))
    await vi.waitFor(() => expect(wrapper.find('[data-scribe-review-draft]').exists()).toBe(true))
    await wrapper.get('[data-scribe-review-draft]').trigger('click')
    await wrapper.get('[data-scribe-update-graph]').trigger('click')
    await vi.waitFor(() => expect(wrapper.text()).toContain('Graph record changed.'))
    expect(wrapper.get('[data-scribe-summary-content]').text()).toContain('Replacement summary.')
    expect(wrapper.get('[data-scribe-update-graph]').element.disabled).toBe(false)
    wrapper.unmount()
  })

  it('does not use a local summary when the linked Graph record is unavailable', async () => {
    const wrapper = await openFilingMeeting({ graphNodeId: 'missing-record' })
    expect(wrapper.text()).toContain('The Graph summary is not available.')
    expect(wrapper.find('[data-scribe-summary-content]').exists()).toBe(false)
    expect(wrapper.find('[data-scribe-file-graph]').exists()).toBe(false)
    wrapper.unmount()
  })

  it('filters the overview and search to unfiled meetings and loads older records', async () => {
    const filed = meeting({ id: 'filed', title: 'Filed meeting', graphNodeId: 'graph-filed' })
    const unfiled = meeting({ id: 'unfiled', title: 'Unfiled meeting' })
    const older = meeting({ id: 'older', title: 'Older meeting' })
    const cursor = { id: 'filed', startedAt: filed.startedAt }
    vi.mocked(loadMeetingSnapshot).mockResolvedValue(snapshot({
      meetings: [filed, unfiled], meetingsTruncated: true, nextMeetingsBefore: cursor,
    }))
    vi.mocked(loadMeetingLibraryPage).mockResolvedValue({ meetings: [older], hasMore: false, nextBefore: null })
    const wrapper = mount(ScribeApp, { props: { active: true } })
    await flushPromises()
    expect(wrapper.find('[data-scribe-unfiled]').exists()).toBe(false)
    expect(wrapper.findAll('[data-scribe-meeting-row]')).toHaveLength(1)
    await wrapper.get('[data-scribe-load-older]').trigger('click')
    await flushPromises()
    expect(loadMeetingLibraryPage).toHaveBeenCalledWith(cursor)
    expect(wrapper.findAll('[data-scribe-meeting-row]')).toHaveLength(2)
    expect(wrapper.find('[data-scribe-load-older]').exists()).toBe(false)
    vi.mocked(searchMeetingLibrary).mockResolvedValue([{ meeting: filed }, { meeting: older }])
    await wrapper.get('[data-scribe-meeting-search]').setValue('meeting')
    await vi.waitFor(() => expect(wrapper.findAll('[data-scribe-meeting-row]')).toHaveLength(1))
    expect(wrapper.get('[data-scribe-meeting-row]').text()).toContain('Older meeting')
    expect(useMeetingsStore().meetings.some(item => item.id === 'filed')).toBe(true)
    wrapper.unmount()
  })

  it.each([true, false])('offers Delete for a no-show from the visible row menu (confirmed: %s)', async accepted => {
    vi.mocked(confirm).mockResolvedValueOnce(accepted)
    vi.mocked(loadMeetingSnapshot).mockResolvedValue(snapshot({ meetings: [meeting({ lifecycle: 'arming' })] }))
    vi.mocked(deleteMeeting).mockResolvedValue(snapshot())
    const wrapper = mount(ScribeApp, { props: { active: true } })
    await flushPromises()
    await wrapper.get('[data-scribe-row-actions="m1"]').trigger('click')
    await wrapper.get('[data-scribe-delete-meeting]').trigger('click')
    await flushPromises()
    expect(confirm).toHaveBeenCalledWith(expect.stringContaining('Planning'), expect.objectContaining({ okLabel: 'Delete meeting' }))
    if (accepted) {
      expect(deleteMeeting).toHaveBeenCalledWith('m1', 'all')
      expect(wrapper.find('[data-scribe-meeting-row]').exists()).toBe(false)
    } else {
      expect(deleteMeeting).not.toHaveBeenCalled()
      expect(wrapper.find('[data-scribe-meeting-row]').exists()).toBe(true)
    }
    wrapper.unmount()
  })

  it('opens the one global Scribe settings surface', async () => {
    vi.mocked(loadMeetingSnapshot).mockResolvedValue(snapshot({
      permissions: { microphone: 'denied', systemAudio: 'not-determined' },
    }))
    const wrapper = mount(ScribeApp, { props: { active: true } })
    await vi.waitFor(() => expect(wrapper.get('[data-scribe-settings]').exists()).toBe(true))
    await wrapper.get('[data-scribe-settings]').trigger('click')

    expect(wrapper.emitted('openSettings')).toEqual([['scribe']])
    expect(wrapper.find('[data-scribe-settings-panel]').exists()).toBe(false)
  })

  it('requires native confirmation before permanently deleting a meeting', async () => {
    vi.mocked(loadMeetingSnapshot).mockResolvedValue(snapshot({ meetings: [meeting()] }))
    vi.mocked(deleteMeeting).mockResolvedValue(snapshot({ revision: 2, meetings: [] }))
    const wrapper = mount(ScribeApp, { props: { active: true } })
    await vi.waitFor(() => expect(wrapper.get('[data-scribe-meeting-row]').exists()).toBe(true))
    await wrapper.get('[data-scribe-meeting-row]').trigger('click')
    await wrapper.get('[data-scribe-detail-overflow]').trigger('click')
    expect(wrapper.get('[data-scribe-delete-meeting]').isVisible()).toBe(true)
    await wrapper.get('[data-scribe-delete-meeting]').trigger('click')

    await vi.waitFor(() => expect(deleteMeeting).toHaveBeenCalledWith('m1', 'all'))
  })

  it('reveals current Markdown beside the owned meeting audio', async () => {
    vi.mocked(loadMeetingSnapshot).mockResolvedValue(snapshot({ meetings: [meeting()] }))
    vi.mocked(showMeetingFiles).mockResolvedValue({
      format: 'files',
      path: '/meetings/m1',
    })
    const wrapper = mount(ScribeApp, { props: { active: true } })
    await vi.waitFor(() => expect(wrapper.get('[data-scribe-meeting-row]').exists()).toBe(true))
    await wrapper.get('[data-scribe-meeting-row]').trigger('click')
    await wrapper.get('[data-scribe-detail-overflow]').trigger('click')
    await wrapper.get('[data-scribe-show-files]').trigger('click')

    await vi.waitFor(() => expect(showMeetingFiles).toHaveBeenCalledWith('m1'))
  })

  it('opens the row menu by right-click and renames without entering notes editing', async () => {
    vi.mocked(loadMeetingSnapshot).mockResolvedValue(snapshot({ meetings: [meeting()] }))
    vi.mocked(updateMeeting).mockResolvedValue(snapshot({ meetings: [meeting({ title: 'Renamed' })] }))
    const wrapper = mount(ScribeApp, { props: { active: true } })
    await vi.waitFor(() => expect(wrapper.get('[data-scribe-meeting-row]').exists()).toBe(true))

    await wrapper.get('[data-scribe-meeting-row]').trigger('contextmenu', { clientX: 80, clientY: 90 })
    expect(wrapper.get('[data-scribe-meeting-menu]').attributes('role')).toBe('menu')
    await wrapper.get('[data-scribe-rename-meeting]').trigger('click')
    expect(wrapper.get('[data-scribe-edit-title]').exists()).toBe(true)
    expect(wrapper.find('[data-scribe-edit-summary]').exists()).toBe(false)
    await wrapper.get('[data-scribe-edit-title]').setValue('Renamed')
    await wrapper.get('[data-scribe-save-review]').trigger('submit')

    await vi.waitFor(() => expect(updateMeeting).toHaveBeenCalledWith('m1', { title: 'Renamed' }))
  })

  it('offers manual retranscription for an interrupted recording', async () => {
    const interrupted = meeting({ lifecycle: 'interrupted' })
    vi.mocked(loadMeetingSnapshot).mockResolvedValue(snapshot({ meetings: [interrupted] }))
    const wrapper = mount(ScribeApp, { props: { active: true } })
    await vi.waitFor(() => expect(wrapper.get('[data-scribe-meeting-row]').exists()).toBe(true))

    await wrapper.get('[data-scribe-meeting-row]').trigger('keydown', { key: 'F10', shiftKey: true })
    await wrapper.get('[data-scribe-recover-meeting]').trigger('click')
    await vi.waitFor(() => expect(retranscribeMeeting).toHaveBeenCalledWith('m1'))
  })

  it('keeps durable retranscription progress visible and prevents duplicate repair', async () => {
    const queued = meeting({
      lifecycle: 'failed',
      error: 'Live transcription stopped',
      jobs: [{ id: 'repair-1', kind: 'transcription', status: 'queued', attempt: 1, error: null }],
    })
    vi.mocked(loadMeetingSnapshot).mockResolvedValue(snapshot({ meetings: [queued] }))
    const wrapper = mount(ScribeApp, { props: { active: true } })
    await vi.waitFor(() => expect(wrapper.get('[data-scribe-meeting-row]').exists()).toBe(true))

    await wrapper.get('[data-scribe-meeting-row]').trigger('click')

    expect(wrapper.get('[data-scribe-recovery-status]').text()).toContain('queued')
    expect(wrapper.find('[data-scribe-recover-inline]').exists()).toBe(false)
    await wrapper.get('[data-scribe-detail-overflow]').trigger('click')
    expect(wrapper.get('[data-scribe-recover-meeting]').text()).toBe('Queued')
    expect(wrapper.get('[data-scribe-recover-meeting]').element.disabled).toBe(true)
    await wrapper.get('[data-scribe-recover-meeting]').trigger('click')
    expect(retranscribeMeeting).not.toHaveBeenCalled()
  })

  it('shows a completed meeting transcribing from request through queued and running until success', async () => {
    const complete = meeting({ summary: 'Existing summary.', summaryState: 'succeeded' })
    const withJob = status => meeting({
      ...complete,
      jobs: [{ id: 'retranscription-1', kind: 'transcription', status }],
    })
    vi.mocked(loadMeetingSnapshot).mockResolvedValue(snapshot({ meetings: [complete] }))
    let resolveRequest
    vi.mocked(retranscribeMeeting).mockImplementation(() => new Promise(resolve => {
      resolveRequest = resolve
    }))
    const wrapper = mount(ScribeApp, { props: { active: true } })
    await vi.waitFor(() => expect(wrapper.get('[data-scribe-meeting-row]').exists()).toBe(true))
    await wrapper.get('[data-scribe-meeting-row]').trigger('click')
    expect(wrapper.find('[data-scribe-recovery-status]').exists()).toBe(false)
    await wrapper.get('[data-scribe-detail-overflow]').trigger('click')
    expect(wrapper.get('[data-scribe-recover-meeting]').text()).toBe('Transcribe again')
    await wrapper.get('[data-scribe-recover-meeting]').trigger('click')
    expect(wrapper.get('[data-scribe-recovery-status]').text()).toBe('Queuing transcription…')

    resolveRequest(snapshot({ revision: 2, meetings: [withJob('queued')] }))
    await flushPromises()
    expect(wrapper.get('[data-scribe-recovery-status]').text()).toBe('Transcription queued.')
    const store = useMeetingsStore()
    store.applySnapshot(snapshot({ revision: 3, meetings: [withJob('running')] }))
    await flushPromises()
    expect(wrapper.get('[data-scribe-recovery-status]').text()).toBe('Transcribing…')
    expect(store.meetings[0].transcriptFinal).toBe(true)

    await wrapper.get('[data-scribe-back]').trigger('click')
    expect(wrapper.get('[data-scribe-row-progress]').text()).toBe('Transcribing…')
    await wrapper.get('[data-scribe-meeting-row]').trigger('contextmenu', { clientX: 80, clientY: 90 })
    expect(wrapper.get('[data-scribe-recover-meeting]').text()).toBe('Transcribing…')
    expect(wrapper.get('[data-scribe-recover-meeting]').element.disabled).toBe(true)
    await wrapper.get('[data-scribe-recover-meeting]').trigger('click')
    expect(retranscribeMeeting).toHaveBeenCalledTimes(1)

    store.applySnapshot(snapshot({ revision: 4, meetings: [withJob('succeeded')] }))
    await flushPromises()
    expect(wrapper.find('[data-scribe-row-progress]').exists()).toBe(false)
    expect(wrapper.get('[data-scribe-recover-meeting]').text()).toBe('Transcribe again')
    expect(wrapper.get('[data-scribe-recover-meeting]').element.disabled).toBe(false)
    await wrapper.get('[data-scribe-meeting-menu]').trigger('keydown', { key: 'Escape' })
    await wrapper.get('[data-scribe-meeting-row]').trigger('click')
    expect(wrapper.find('[data-scribe-recovery-status]').exists()).toBe(false)
  })

  it.each([
    ['pending', 'Transcription queued', 'Transcription queued.'],
    ['queued', 'Transcription queued', 'Transcription queued.'],
    ['running', 'Transcribing…', 'Transcribing…'],
  ])('restores %s transcription progress for a completed meeting when Scribe opens', async (status, rowLabel, detailLabel) => {
    vi.mocked(loadMeetingSnapshot).mockResolvedValue(snapshot({ meetings: [meeting({
      jobs: [{ id: 'retranscription-1', kind: 'transcription', status }],
    })] }))
    const wrapper = mount(ScribeApp, { props: { active: true } })
    await vi.waitFor(() => expect(wrapper.get('[data-scribe-row-progress]').text()).toBe(rowLabel))
    await wrapper.get('[data-scribe-meeting-row]').trigger('click')
    expect(wrapper.get('[data-scribe-recovery-status]').text()).toBe(detailLabel)
  })

  it('shows failed retranscription for a completed meeting and permits another attempt', async () => {
    vi.mocked(loadMeetingSnapshot).mockResolvedValue(snapshot({ meetings: [meeting({
      jobs: [{ id: 'retranscription-1', kind: 'transcription', status: 'failed', error: 'Model is unavailable.' }],
    })] }))
    const wrapper = mount(ScribeApp, { props: { active: true } })
    await vi.waitFor(() => expect(wrapper.get('[data-scribe-meeting-row]').exists()).toBe(true))
    expect(wrapper.get('[data-scribe-meeting-row]').text()).toContain('Needs attention')
    await wrapper.get('[data-scribe-meeting-row]').trigger('click')
    expect(wrapper.get('[data-scribe-recovery-status]').text()).toBe(
      'Transcription failed. The existing transcript is unchanged. Model is unavailable.',
    )
    expect(wrapper.get('[data-scribe-recover-inline]').text()).toBe('Transcribe again')
    await wrapper.get('[data-scribe-recover-inline]').trigger('click')
    await vi.waitFor(() => expect(retranscribeMeeting).toHaveBeenCalledWith('m1'))
  })

  it('offers manual retranscription for a legacy repair lifecycle', async () => {
    const interrupted = meeting({ lifecycle: 'needs_repair' })
    vi.mocked(loadMeetingSnapshot).mockResolvedValue(snapshot({ meetings: [interrupted] }))
    const wrapper = mount(ScribeApp, { props: { active: true } })
    await vi.waitFor(() => expect(wrapper.get('[data-scribe-meeting-row]').exists()).toBe(true))

    await wrapper.get('[data-scribe-meeting-row]').trigger('keydown', { key: 'F10', shiftKey: true })
    await wrapper.get('[data-scribe-recover-meeting]').trigger('click')
    await vi.waitFor(() => expect(retranscribeMeeting).toHaveBeenCalledWith('m1'))
  })

  it('does not offer manual retranscription while a meeting is still finalizing', async () => {
    const interrupted = meeting({ lifecycle: 'finalizing', error: 'Finalizing transcript' })
    vi.mocked(loadMeetingSnapshot).mockResolvedValue(snapshot({ meetings: [interrupted] }))
    const wrapper = mount(ScribeApp, { props: { active: true } })
    await vi.waitFor(() => expect(wrapper.get('[data-scribe-meeting-row]').exists()).toBe(true))

    await wrapper.get('[data-scribe-meeting-row]').trigger('keydown', { key: 'F10', shiftKey: true })
    expect(wrapper.get('[data-scribe-meeting-menu]').exists()).toBe(true)
    expect(wrapper.find('[data-scribe-recover-meeting]').exists()).toBe(false)
    await wrapper.get('[data-scribe-meeting-row]').trigger('click')
    expect(wrapper.find('[data-scribe-recover-inline]').exists()).toBe(false)
    expect(retranscribeMeeting).not.toHaveBeenCalled()
  })

  it('offers manual retranscription for a failed terminal meeting', async () => {
    const failed = meeting({ lifecycle: 'failed', error: 'Provider rejected the audio' })
    vi.mocked(loadMeetingSnapshot).mockResolvedValue(snapshot({ meetings: [failed] }))
    const wrapper = mount(ScribeApp, { props: { active: true } })
    await vi.waitFor(() => expect(wrapper.get('[data-scribe-meeting-row]').exists()).toBe(true))

    await wrapper.get('[data-scribe-meeting-row]').trigger('keydown', { key: 'F10', shiftKey: true })
    await wrapper.get('[data-scribe-recover-meeting]').trigger('click')
    await vi.waitFor(() => expect(retranscribeMeeting).toHaveBeenCalledWith('m1'))
  })

  it('debounces full-library search, shows one transcript snippet, and clears it', async () => {
    vi.mocked(searchMeetingLibrary).mockResolvedValue([{
      meeting: meeting({ id: 'older', title: 'Older release review' }),
      matched: {
        title: true,
        summary: false,
        tags: false,
        transcript: [
          { meetingId: 'older', segmentId: 's1', startMs: 0, text: 'First release evidence.' },
          { meetingId: 'older', segmentId: 's2', startMs: 1_000, text: 'Second evidence.' },
        ],
      },
    }])
    const wrapper = mount(ScribeApp, { props: { active: true } })
    await vi.waitFor(() => expect(wrapper.get('[data-scribe-meeting-search]').exists()).toBe(true))
    expect(wrapper.get('[data-scribe-meeting-search]').attributes('placeholder')).toBe('Search')

    await wrapper.get('[data-scribe-meeting-search]').setValue('re')
    await new Promise(resolve => setTimeout(resolve, 275))
    expect(searchMeetingLibrary).not.toHaveBeenCalled()

    await wrapper.get('[data-scribe-meeting-search]').setValue('release')
    expect(searchMeetingLibrary).not.toHaveBeenCalled()
    await vi.waitFor(() => expect(searchMeetingLibrary).toHaveBeenCalledWith('release'))
    expect(wrapper.get('[data-scribe-search-result]').text()).toContain('Older release review')
    expect(wrapper.get('[data-scribe-search-snippet]').text()).toBe('First release evidence.')
    expect(wrapper.findAll('[data-scribe-search-snippet]')).toHaveLength(1)

    await wrapper.get('[data-scribe-clear-search]').trigger('click')
    expect(wrapper.get('[data-scribe-meeting-search]').element.value).toBe('')
    expect(wrapper.find('[data-scribe-search-result]').exists()).toBe(false)
  })

  it('shows compact Project, multi-People, and Scope context in the library', async () => {
    vi.mocked(loadMeetingSnapshot).mockResolvedValue(snapshot({
      meetings: [meeting({
        graphDraft: {
          projectResolved: true,
          projectId: 'project-eversana',
          peopleIds: ['person-ana', 'person-paul', 'person-chris'],
          scopeId: 'team:main',
        },
      })],
    }))
    loadGraphCatalog.mockResolvedValue({
      projects: [{ id: 'project-eversana', title: 'Eversana' }],
      people: [
        { id: 'person-ana', title: 'Ana Smith' },
        { id: 'person-paul', title: 'Paul Miller' },
        { id: 'person-chris', title: 'Chris Reed' },
      ],
      scopes: [{ id: 'team:main', kind: 'team' }],
    })
    const wrapper = mount(ScribeApp, { props: { workspacePath: '/work', active: true } })
    await vi.waitFor(() => expect(wrapper.findAll('[data-scribe-row-context]')).toHaveLength(3))

    const context = wrapper.findAll('[data-scribe-row-context]')
    expect(context.map(item => item.attributes('data-kind'))).toEqual(['project', 'people', 'scope'])
    expect(context.map(item => item.text())).toEqual([
      'Project: Eversana',
      'People: Ana Smith, Paul Miller +1',
      'Scope: Team',
    ])
    expect(context[1].attributes('title')).toBe('People: Ana Smith, Paul Miller, Chris Reed')
  })

  it('keeps today first, then groups older unresolved meetings before earlier dates', async () => {
    const now = Date.now()
    vi.mocked(loadMeetingSnapshot).mockResolvedValue(snapshot({
      meetings: [
        meeting({ id: 'week', title: 'This week', startedAt: new Date(now - 3 * 86_400_000).toISOString() }),
        meeting({ id: 'old', title: 'Older', startedAt: new Date(now - 14 * 86_400_000).toISOString() }),
        meeting({ id: 'today', title: 'Today item', lifecycle: 'needs_repair', startedAt: new Date(now).toISOString() }),
        meeting({ id: 'repair', title: 'Interrupted', lifecycle: 'needs_repair', startedAt: new Date(now - 20 * 86_400_000).toISOString() }),
      ],
    }))
    const wrapper = mount(ScribeApp, { props: { active: true } })
    await vi.waitFor(() => expect(wrapper.findAll('[data-scribe-meeting-group]')).toHaveLength(4))

    expect(wrapper.findAll('[data-scribe-meeting-group]').map(group => group.attributes('data-group')))
      .toEqual(['today', 'unresolved', 'previous-7-days', 'earlier'])
    expect(wrapper.findAll('[data-scribe-meeting-row]').map(row => row.text())).toEqual([
      expect.stringContaining('Today item'),
      expect.stringContaining('Interrupted'),
      expect.stringContaining('This week'),
      expect.stringContaining('Older'),
    ])
  })
})
