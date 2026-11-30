import { mount } from '@vue/test-utils'
import { describe, expect, it } from 'vitest'
import TrackerOverview from './TrackerOverview.vue'
import { loadIpcFixture } from '../../../test/ipcFixtures.js'

describe('Tracker active totals', () => {
  it('includes Other and Pending but excludes Away, Break and Off from active time', () => {
    const report = { ...loadIpcFixture('tracker_report'), totals: {
      Work: 3600, Leisure: 1800, Other: 7200, UNKNOWN: 1800,
      AFK: 36000, Break: 1800, OFF: 20000,
    } }
    const wrapper = mount(TrackerOverview, { props: { report } })
    const metrics = wrapper.findAll('.tracker-metric')
    expect(metrics[0].text()).toContain('Active4h')
    expect(metrics[0].text()).toContain('Work + Leisure + Other + Pending')
    expect(metrics[1].text()).toContain('25% of active time')
    expect(metrics[3].text()).toContain('Other2h')
    expect(metrics[4].text()).toContain('Pending30m')
    expect(wrapper.text()).toContain('Away')
    expect(wrapper.text()).toContain('Pending')
    wrapper.unmount()
  })
})
