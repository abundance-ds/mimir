import { defineComponent, h } from 'vue'
import { createPinia } from 'pinia'
import { mount } from '@vue/test-utils'
import { describe, expect, it } from 'vitest'
import { useActivitiesStore } from '../../stores/activities.js'
import ActivityHost from './ActivityHost.vue'

const StatefulActivity = defineComponent({
  props: { label: String },
  setup(props) {
    return () => h('input', {
      'data-stateful-activity': props.label,
      value: props.label,
    })
  },
})

describe('ActivityHost', () => {
  it('lazily mounts a surface on first visit, then preserves it while switching', async () => {
    const wrapper = mount(ActivityHost, {
      props: {
        activities: [
          { id: 'files', title: 'Files' },
          { id: 'agent:one', title: 'Codex' },
        ],
        activeId: 'files',
      },
      slots: {
        'activity-files': () => h(StatefulActivity, { label: 'files' }),
        'activity-agent:one': () => h(StatefulActivity, { label: 'agent' }),
      },
    })
    const files = wrapper.get('[data-stateful-activity="files"]').element
    expect(wrapper.find('[data-stateful-activity="agent"]').exists()).toBe(false)

    await wrapper.setProps({ activeId: 'agent:one' })
    const agent = wrapper.get('[data-stateful-activity="agent"]').element

    expect(wrapper.get('[data-stateful-activity="files"]').element).toBe(files)
    expect(wrapper.get('[data-stateful-activity="agent"]').element).toBe(agent)
    expect(wrapper.get('[data-activity-surface="files"]').attributes('aria-hidden')).toBe('true')
    expect(wrapper.get('[data-activity-surface="agent:one"]').attributes('aria-hidden')).toBe('false')
  })

  it('mounts O(1) surfaces for a large unvisited Activity history', () => {
    const activities = Array.from({ length: 100 }, (_, index) => ({
      id: `terminal:${index}`,
      title: `Terminal ${index}`,
    }))
    const wrapper = mount(ActivityHost, {
      props: { activities, activeId: 'terminal:42' },
      slots: Object.fromEntries(activities.map((activity) => [
        `activity-${activity.id}`,
        () => h(StatefulActivity, { label: activity.id }),
      ])),
    })

    expect(wrapper.findAll('[data-activity-surface]')).toHaveLength(1)
    expect(wrapper.get('[data-activity-surface="terminal:42"]').exists()).toBe(true)
  })

  it('keeps mounted surfaces in place when a returning project receives a status update', async () => {
    const store = useActivitiesStore(createPinia())
    const ids = ['agent:one', 'agent:two', 'agent:three']
    ids.forEach((id, index) => store.upsert({
      id, kind: 'agent', title: id, status: 'idle', retention: 'durable',
      workspacePath: `/project-${index}`,
      createdAt: '2026-07-25T10:00:00Z',
      updatedAt: `2026-07-25T1${index}:00:00Z`,
    }))
    const wrapper = mount(ActivityHost, {
      attachTo: document.body,
      props: { activities: store.visibleActivities, activeId: ids[0] },
      slots: Object.fromEntries(ids.map((id) => [
        `activity-${id}`,
        ({ activity }) => h('div', { 'data-status': activity.status }, [
          h(StatefulActivity, { label: activity.id }),
        ]),
      ])),
    })

    try {
      for (const activeId of [ids[1], ids[2], ids[0]]) {
        await wrapper.setProps({ activeId })
      }
      const surfaces = wrapper.findAll('[data-activity-surface]').map((item) => item.element)
      const input = wrapper.get('[data-stateful-activity="agent:one"]')
      await input.setValue('draft')
      input.element.focus()

      store.reconcileStatus(ids[0], 'working', '2026-07-25T13:00:00Z')
      expect(store.visibleActivities[0].id).toBe(ids[0])
      await wrapper.setProps({ activities: store.visibleActivities })

      // Moving a keyed ancestor can blur its input in a real browser, even
      // when Vue retains the component. Check order as well as node identity.
      expect(wrapper.findAll('[data-activity-surface]')).toHaveLength(surfaces.length)
      wrapper.findAll('[data-activity-surface]').forEach((item, index) => {
        expect(item.element).toBe(surfaces[index])
      })
      expect(document.activeElement).toBe(input.element)
      expect(input.element.value).toBe('draft')
      expect(wrapper.get('[data-activity-surface="agent:one"] [data-status]')
        .attributes('data-status')).toBe('working')

      store.setArchived(ids[1], true)
      await wrapper.setProps({ activities: store.visibleActivities })
      expect(wrapper.find('[data-activity-surface="agent:two"]').exists()).toBe(false)
      expect(wrapper.get('[data-stateful-activity="agent:one"]').element).toBe(input.element)
      expect(document.activeElement).toBe(input.element)
    } finally {
      wrapper.unmount()
    }
  })

  it('renders an actionable missing state for an unknown selection', () => {
    const wrapper = mount(ActivityHost, {
      props: { activities: [], activeId: 'missing' },
    })

    expect(wrapper.get('[data-activity-missing]').text()).toContain('could not be restored')
    expect(wrapper.get('[data-activity-recover]').exists()).toBe(true)
  })

  it('emits recovery without manufacturing an Activity', async () => {
    const wrapper = mount(ActivityHost, {
      props: { activities: [], activeId: 'missing' },
    })

    await wrapper.get('[data-activity-recover]').trigger('click')

    expect(wrapper.emitted('recover')).toHaveLength(1)
  })

  it('shows an explicit state while an automatic session restore is not usable', async () => {
    const wrapper = mount(ActivityHost, {
      props: {
        activities: [{ id: 'agent:one', title: 'Codex' }],
        activeId: 'agent:one',
        restoringActivityIds: new Set(['agent:one']),
      },
      slots: {
        'activity-agent:one': () => h(StatefulActivity, { label: 'agent' }),
      },
    })

    expect(wrapper.get('[data-activity-restoring="agent:one"]').text())
      .toBe('Restoring session…')
    expect(wrapper.get('[data-stateful-activity="agent"]').exists()).toBe(true)

    await wrapper.setProps({ restoringActivityIds: new Set() })
    expect(wrapper.find('[data-activity-restoring]').exists()).toBe(false)
  })
})
