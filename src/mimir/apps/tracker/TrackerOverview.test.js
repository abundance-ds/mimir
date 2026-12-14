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
    expect(wrapper.get('header').text()).toContain('4h active')
    const rows = wrapper.get('dl').findAll('div').map(row => row.text())
    expect(rows).toEqual(['Work25%1h', 'Leisure13%30m', 'Other50%2h', 'Pending13%30m', 'Break30m', 'Away10h', 'Not recorded5h 33m'])
    expect(wrapper.text()).toContain('Away')
    expect(wrapper.text()).toContain('Pending')
    wrapper.unmount()
  })
})
