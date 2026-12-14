import { beforeEach, describe, expect, it, vi } from 'vitest'
import { flushPromises, mount } from '@vue/test-utils'
import { loadIpcFixture } from '../../test/ipcFixtures.js'
import {
  correctTrackerActivity, undoTrackerCorrection, editTrackerProject,
  listenToTrackerChanges,
  listenToTrackerOpen,
  setTrackerEnabled,
  trackerQuery,
  trackerReport,
  trackerStatus,
} from '../../services/tracker.js'
import TrackerApp from './TrackerApp.vue'
import { dateKey, reportRange } from './tracker/trackerDateRange.js'

vi.mock('../../services/tracker.js', () => ({
  trackerProjectRules: vi.fn().mockResolvedValue([]), editTrackerProject: vi.fn(), undoTrackerProject: vi.fn(),
  endTrackerBreak: vi.fn(),
  trackerClassificationProgress: vi.fn().mockResolvedValue({ pending: 0, pendingDays: 0, running: false, revision: 1 }),
  classifyTrackerNow: vi.fn(), correctTrackerActivity: vi.fn(), undoTrackerCorrection: vi.fn(),
  importArgus: vi.fn(),
  listenToTrackerChanges: vi.fn(),
  listenToTrackerOpen: vi.fn(),
  previewArgusImport: vi.fn(),
  requestTrackerAccessibility: vi.fn(),
  setTrackerArmed: vi.fn(),
  setTrackerEnabled: vi.fn(),
  startTrackerBreak: vi.fn(),
  trackerClassifications: vi.fn(),
  trackerQuery: vi.fn(),
  trackerReport: vi.fn(),
  trackerStatus: vi.fn(),
  updateTrackerClassification: vi.fn(),
  updateTrackerConfig: vi.fn(),
  updateTrackerContext: vi.fn(),
}))

function enabledStatus(overrides = {}) {
  return { ...loadIpcFixture('tracker_status'), ...overrides }
}

function disabledStatus() {
  const fixture = enabledStatus()
  return {
    ...fixture,
    mode: 'disabled',
    config: { ...fixture.config, enabled: false },
    current: null,
  }
}

function mountTracker() {
  return mount(TrackerApp, {
    props: { active: true },
    global: {
      stubs: {
        TrackerTimeline: { name: 'TrackerTimeline', props: ['blocks'], template: '<div data-timeline />' },
        TrackerOverview: { template: '<div data-overview />' },
        TrackerLog: { name: 'TrackerLog', template: '<div data-log />' },
        TrackerClassifications: { template: '<div data-classifications />' },
      },
    },
  })
}

describe('TrackerApp', () => {
  let emitTrackerChange

  beforeEach(() => {
    vi.clearAllMocks()
    emitTrackerChange = null
    vi.mocked(listenToTrackerChanges).mockImplementation(async (callback) => {
      emitTrackerChange = callback
      return vi.fn()
    })
    vi.mocked(listenToTrackerOpen).mockResolvedValue(vi.fn())
    vi.mocked(trackerStatus).mockResolvedValue(enabledStatus())
    vi.mocked(trackerQuery).mockResolvedValue(loadIpcFixture('tracker_query'))
    vi.mocked(trackerReport).mockResolvedValue(loadIpcFixture('tracker_report'))
    vi.mocked(setTrackerEnabled).mockResolvedValue(enabledStatus())
  })

  it('applies a direct correction, changes its scope atomically, and supports Undo', async () => {
    vi.mocked(correctTrackerActivity).mockResolvedValueOnce({ token: 'first', affected: 34, scope: 'title' })
      .mockResolvedValueOnce({ token: 'second', affected: 1, scope: 'occurrence' })
    vi.mocked(undoTrackerCorrection).mockResolvedValue()
    const wrapper = mountTracker()
    await flushPromises()
    const details = wrapper.get('details.extra')
    details.element.open = true
    await details.trigger('toggle')
    await flushPromises()
    const block = { ...loadIpcFixture('tracker_query').blocks[0], windowTitle: 'A useful page title', domain: 'youtube.com' }
    wrapper.findComponent({ name: 'TrackerLog' }).vm.$emit('correct', { block, activity: 'Leisure' })
    await flushPromises()
    expect(correctTrackerActivity).toHaveBeenLastCalledWith({ blockId: block.id, activity: 'Leisure', scope: null, replaces: null })
    expect(wrapper.get('[data-tracker-correction-result]').text()).toContain('Updated 34 matching activities.')
    const button = text => wrapper.findAll('[data-tracker-correction-result] button').find(b => b.text() === text)
    await button('Change scope').trigger('click')
    await button('Only this occurrence').trigger('click')
    await flushPromises()
    expect(correctTrackerActivity).toHaveBeenLastCalledWith({ blockId: block.id, activity: 'Leisure', scope: 'occurrence', replaces: 'first' })
    await button('Undo').trigger('click')
    await flushPromises()
    expect(undoTrackerCorrection).toHaveBeenCalledWith('second')
    expect(wrapper.find('[data-tracker-correction-result]').exists()).toBe(false)
    wrapper.unmount()
  })

  it('renders the native report surface from golden Rust response shapes', async () => {
    const wrapper = mountTracker()
    await flushPromises()

    expect(wrapper.get('[data-tracker-app]').attributes('data-tracker-mode')).toBe('armed')
    expect(wrapper.get('[data-tracker-report]').exists()).toBe(true)
    expect(wrapper.get('[data-tracker-projects]').text()).toContain('Work by project')
    expect(wrapper.find('[data-timeline]').exists()).toBe(false)
    expect(wrapper.get('[data-tracker-tab="month"]').attributes('aria-current')).toBe('page')
    const headline = wrapper.get('[data-tracker-headline]')
    expect(headline.get('.average').text()).toBe('4h')
    expect(headline.text()).toContain('per workday')
    expect(trackerReport).toHaveBeenCalledTimes(1)
    expect(trackerQuery).not.toHaveBeenCalled()

    wrapper.unmount()
  })

  it('keeps the project on year → month → day and edits only the chosen session', async () => {
    const today = new Date()
    const key = dateKey(today)
    const range = reportRange('day', today)
    const report = loadIpcFixture('tracker_report')
    report.days[0].date = key
    report.projects[0].dailySeconds = { [key]: 14400 }
    trackerReport.mockResolvedValue(report)
    const blocks = [0, 1, 2].map(n => ({
      ...loadIpcFixture('tracker_query').blocks[0], projectKey: 'atlas', id: n + 1,
      startMs: range.startMs + (n === 2 ? 3000 : n * 1000),
      endMs: range.startMs + (n === 2 ? 4000 : n * 1000 + 1000),
    }))
    trackerQuery.mockResolvedValue({ blocks: [...blocks].reverse(), total: blocks.length })
    editTrackerProject.mockResolvedValue('undo-token')
    const wrapper = mountTracker()
    await flushPromises()
    await wrapper.get('.project-row').trigger('click')
    await flushPromises()
    expect(wrapper.get('[data-tracker-patterns]').text()).toContain('Field Atlas')
    await wrapper.get('[data-tracker-tab="year"]').trigger('click')
    await flushPromises()
    await wrapper.get(`[data-tracker-bar="${key.slice(0, 7)}"]`).trigger('click')
    await flushPromises()
    await wrapper.get(`[data-tracker-bar="${key}"]`).trigger('click')
    await flushPromises()
    expect(trackerReport).toHaveBeenLastCalledWith(expect.objectContaining({ ...range, projectKey: 'atlas' }))
    expect(trackerQuery).toHaveBeenLastCalledWith(expect.objectContaining({ ...range, projectKey: 'atlas' }))
    expect(wrapper.findAll('.session')).toHaveLength(2)
    await wrapper.get('.session').trigger('click')
    await flushPromises()
    expect(trackerQuery).toHaveBeenLastCalledWith(expect.objectContaining({
      startMs: range.startMs, endMs: range.startMs + 2000, projectKey: 'atlas',
    }))
    wrapper.getComponent({ name: 'TrackerCategorySelect' }).vm.$emit('update:modelValue', '')
    await flushPromises()
    expect(editTrackerProject).toHaveBeenCalledWith([1, 2], '', false)
    await wrapper.get('[data-tracker-clear-project]').trigger('click')
    await flushPromises()
    expect(trackerQuery).toHaveBeenLastCalledWith(expect.objectContaining({ ...range, projectKey: null }))
    wrapper.unmount()
  })

  it('requests only the selected period and ignores late replies during week navigation', async () => {
    const wrapper = mountTracker()
    await flushPromises()
    for (const tab of ['all', 'year', 'week']) {
      trackerReport.mockClear()
      await wrapper.get(`[data-tracker-tab="${tab}"]`).trigger('click')
      await flushPromises()
      expect(trackerReport).toHaveBeenCalledTimes(1)
      expect(wrapper.get('[data-tracker-headline]').text()).not.toContain('Previous')
    }
    const [week] = trackerReport.mock.calls[0]
    let resolveEarlierWeek
    trackerReport.mockImplementationOnce(() => new Promise(resolve => { resolveEarlierWeek = resolve }))
    await wrapper.get('[aria-label="Previous range"]').trigger('click')
    expect(trackerReport).toHaveBeenNthCalledWith(2, expect.objectContaining({ endMs: week.startMs }))
    await wrapper.get('[aria-label="Next range"]').trigger('click')
    await flushPromises()
    expect(trackerReport).toHaveBeenCalledTimes(3)
    expect(trackerReport).toHaveBeenLastCalledWith(week)
    const lateReport = loadIpcFixture('tracker_report')
    lateReport.totals.Work = 3600
    resolveEarlierWeek(lateReport)
    await flushPromises()
    expect(wrapper.get('[data-tracker-headline] .average').text()).toBe('4h')
    wrapper.unmount()
  })

  it('paginates the complete day timeline instead of silently stopping at 500 blocks', async () => {
    const blocks = Array.from({ length: 500 }, (_, index) => ({
      ...loadIpcFixture('tracker_query').blocks[0],
      id: index + 1,
      startMs: index * 1_000,
      endMs: index * 1_000 + 500,
    }))
    vi.mocked(trackerQuery).mockImplementation(async (query) => {
      if (query.limit !== 500) return loadIpcFixture('tracker_query')
      if (query.offset === 0) return { blocks, total: 501, offset: 0, limit: 500 }
      return {
        blocks: [{ ...blocks[0], id: 501, startMs: 501_000, endMs: 501_500 }],
        total: 501,
        offset: 500,
        limit: 500,
      }
    })

    const wrapper = mountTracker()
    await flushPromises()

    vi.mocked(trackerQuery).mockClear()
    await wrapper.get('[data-tracker-tab="day"]').trigger('click')
    await flushPromises()
    expect(trackerQuery).toHaveBeenCalledWith(expect.objectContaining({ offset: 500, limit: 500 }))
    expect(trackerQuery).toHaveBeenCalledTimes(2)
    const details = wrapper.get('details.extra')
    details.element.open = true
    await details.trigger('toggle')
    await flushPromises()
    expect(wrapper.getComponent({ name: 'TrackerTimeline' }).props('blocks')).toHaveLength(501)
    wrapper.unmount()
  })

  it('keeps the classifications surface mounted so edits survive tab switches', async () => {
    const wrapper = mountTracker()
    await flushPromises()
    const classifications = wrapper.get('[data-classifications]').element

    await wrapper.get('[data-tracker-tab="classifications"]').trigger('click')
    await flushPromises()
    await wrapper.get('[data-tracker-tab="day"]').trigger('click')
    await flushPromises()

    expect(wrapper.get('[data-classifications]').element).toBe(classifications)
    wrapper.unmount()
  })

  it('does not rebuild lifetime reports for every live sampling revision', async () => {
    const wrapper = mountTracker()
    await flushPromises()
    await wrapper.get('[data-tracker-tab="all"]').trigger('click')
    await flushPromises()
    vi.mocked(trackerReport).mockClear()
    vi.mocked(trackerQuery).mockClear()

    emitTrackerChange({ status: enabledStatus({ revision: 99 }) })
    await flushPromises()

    expect(trackerReport).not.toHaveBeenCalled()
    expect(trackerQuery).not.toHaveBeenCalled()
    wrapper.unmount()
  })

  it('names queued unknown activity as classification work in progress', async () => {
    vi.mocked(trackerStatus).mockResolvedValue(enabledStatus({
      queuedClassifications: 1,
      current: {
        ...enabledStatus().current,
        activity: 'UNKNOWN',
        appName: 'Ghostty',
        domain: null,
      },
    }))
    const wrapper = mountTracker()
    await flushPromises()

    expect(wrapper.get('[data-tracker-app]').attributes('data-tracker-mode')).toBe('armed')
    wrapper.unmount()
  })

  it('keeps saved history available with recording off', async () => {
    vi.mocked(trackerStatus)
      .mockResolvedValueOnce(disabledStatus())
      .mockResolvedValue(enabledStatus())
    const wrapper = mountTracker()
    await flushPromises()

    expect(wrapper.get('[data-tracker-enable-empty]').text()).toContain('Record activity')
    expect(trackerReport).toHaveBeenCalled()

    await wrapper.get('[data-tracker-enable-empty]').trigger('click')
    await flushPromises()

    expect(setTrackerEnabled).toHaveBeenCalledWith(true)
    expect(wrapper.find('[data-tracker-report]').exists()).toBe(true)

    wrapper.unmount()
  })
})
