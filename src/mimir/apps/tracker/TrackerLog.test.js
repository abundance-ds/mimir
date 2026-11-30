import { mount } from '@vue/test-utils'
import { describe, expect, it } from 'vitest'
import TrackerLog from './TrackerLog.vue'
import TrackerCategorySelect from './TrackerCategorySelect.vue'
import { loadIpcFixture } from '../../../test/ipcFixtures.js'

describe('Tracker correction controls', () => {
  it('does not present one saved title as verified page history for a long interval', () => {
    const fixture = loadIpcFixture('tracker_query')
    const block = { ...fixture.blocks[0], windowTitle: 'Google Password Manager', durationSeconds: 6630 }
    const wrapper = mount(TrackerLog, { props: { page: { ...fixture, blocks: [block] } } })
    expect(wrapper.text()).toContain('page changes within this interval are not verified')
    expect(wrapper.text()).toContain('1h 51m')
    wrapper.unmount()
  })
  it('edits a category directly and leaves system intervals read-only', async () => {
    const fixture = loadIpcFixture('tracker_query')
    const block = { ...fixture.blocks[0], activity: 'UNKNOWN' }
    const wrapper = mount(TrackerLog, { props: { page: { ...fixture, blocks: [block, { ...block, id: 2, activity: 'AFK' }] } } })
    const controls = wrapper.findAllComponents(TrackerCategorySelect)
    expect(controls).toHaveLength(1)
    expect(controls[0].props('modelValue')).toBe('Pending')
    controls[0].vm.$emit('update:modelValue', 'Leisure')
    expect(wrapper.emitted('correct')).toEqual([[{ block, activity: 'Leisure' }]])
    wrapper.unmount()
  })
})
