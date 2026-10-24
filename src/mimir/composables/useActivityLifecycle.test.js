import { afterEach, describe, expect, it, vi } from 'vitest'
import { nextTick, reactive, ref } from 'vue'
import { isLiveActivity, useActivityLifecycle } from './useActivityLifecycle.js'

let lifecycle
afterEach(() => lifecycle?.dispose())

describe('live CLI response outcomes', () => {
  it.each(['done', 'error'])('closes a %s response through the running process and waits for exit', async status => {
    const record = {
      id: 'pi', kind: 'agent', status, host: { type: 'pty' }, retention: 'durable',
      session: { runId: 'pi-run', exit: null },
    }
    const activities = reactive({ records: [record], byId(id) { return this.records.find(item => item.id === id) } })
    const activityRuntime = { close: vi.fn(), setArchived: vi.fn() }
    const workbench = { activeActivityId: 'pi', closeTab: vi.fn() }
    lifecycle = useActivityLifecycle({
      activities, activityRuntime, workbench, diagnostic: ref(''), coreActivityIds: new Set(),
      getSidebarActivities: () => activities.records, selectActivity: vi.fn(),
    })
    expect(isLiveActivity(record)).toBe(true)
    await lifecycle.closeActivity('pi')
    expect(activityRuntime.close).toHaveBeenCalledWith('pi')
    expect(activityRuntime.setArchived).not.toHaveBeenCalled()

    // The status word can stay the same when the actual process exits.
    activities.records = [{ ...record, session: { ...record.session, exit: { reason: 'completed' } } }]
    await nextTick()
    expect(activityRuntime.setArchived).toHaveBeenCalledWith('pi', true)
    expect(isLiveActivity(activities.records[0])).toBe(false)
  })

  it('keeps interrupted records and records without a running session closed', () => {
    expect(isLiveActivity({ host: { type: 'pty' }, status: 'interrupted', session: { runId: 'old' } })).toBe(false)
    expect(isLiveActivity({ host: { type: 'pty' }, status: 'done' })).toBe(false)
    expect(isLiveActivity({ host: { type: 'pty' }, status: 'working' })).toBe(true)
  })
})
