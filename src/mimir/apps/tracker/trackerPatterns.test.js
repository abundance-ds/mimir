import { describe, expect, it } from 'vitest'
import { mount } from '@vue/test-utils'
import TrackerPatterns from './TrackerPatterns.vue'
import { chartBars, weekdayAverages, workPattern } from './trackerPatterns.js'
import { reportRange } from './trackerDateRange.js'

const hour = 3600
const timeline = '[data-tracker-view="timeline"]'
const weekdays = '[data-tracker-view="weekdays"]'
const report = {
  totals: { Work: 12 * hour, UNKNOWN: hour, Leisure: 3 * hour },
  days: [
    { date: '2024-01-01', totals: { Work: 8 * hour } },
    { date: '2024-01-04', totals: { OFF: hour } },
    { date: '2024-02-05', totals: { Work: 3 * hour, Leisure: 3 * hour } },
    { date: '2024-02-11', totals: { UNKNOWN: hour } },
    { date: '2024-02-29', totals: { Work: hour } },
  ],
  projects: [
    { key: 'one', name: 'One', seconds: 5 * hour, dailySeconds: { '2024-01-01': 4 * hour, '2024-02-05': hour } },
    { key: '', name: 'Work without a project', seconds: 7 * hour, dailySeconds: { '2024-01-01': 4 * hour, '2024-02-05': 2 * hour, '2024-02-29': hour } },
  ],
}
const range = reportRange('year', new Date(2024, 1, 29))

describe('Work patterns', () => {
  it('weights the period by days with work, not by months or all active days', () => {
    const pattern = workPattern(report, null)
    expect(pattern).toMatchObject({ average: 4 * hour, count: 3 })
    const bars = chartBars(pattern.days, 'year', range)
    expect(bars).toHaveLength(12)
    expect(bars[0]).toMatchObject({ value: 8 * hour, count: 1 })
    expect(bars[1]).toMatchObject({ value: 2 * hour, count: 2 })
    expect(bars[2]).toMatchObject({ value: 0, count: 0, active: 0 })
    const weekdays = weekdayAverages(pattern.days)
    expect(weekdays[0]).toMatchObject({ count: 2, value: 5.5 * hour })
    expect(weekdays[3]).toMatchObject({ count: 1, value: hour })
    expect(weekdays[6].count).toBe(0)
  })

  it('averages each local hour over all worked dates of that weekday, never over other activity', () => {
    // Two Mondays on the same project: one morning and one afternoon.
    const days = workPattern(report, 'one').days
    const cells = [
      { weekday: 0, hour: 9, seconds: 7200, workSeconds: 3600 },
      { weekday: 0, hour: 10, seconds: 1800, workSeconds: 1800 },
      { weekday: 0, hour: 12, seconds: 7200, workSeconds: 0 },
      { weekday: 0, hour: 15, seconds: 3600, workSeconds: 3600 },
    ]
    const rows = weekdayAverages(days, cells)
    expect(rows[0].count).toBe(2)
    expect(rows[0].hours[9]).toBe(1800)
    expect(rows[0].hours[10]).toBe(900)
    expect(rows[0].hours[12]).toBe(0)
    expect(rows[0].hours[15]).toBe(1800)
    expect(rows[1].hours).toEqual(Array(24).fill(0))
  })

  it('shows equal, low averages as equal cells and uses the same hourly scale in each row', async () => {
    const heatmap = Array.from({ length: 24 }, (_, hour) => ({ weekday: 0, hour, workSeconds: 120 }))
    const thursday = [0, 1, 60, 900, 901, 1800, 1801, 2700, 2701, 3600, 4200]
    heatmap.push(...thursday.map((workSeconds, hour) => ({ weekday: 3, hour, workSeconds })))
    const wrapper = mount(TrackerPatterns, { props: { report: { ...report, heatmap }, period: 'year', range, averages: true } })
    const cells = weekday => wrapper.findAll(`[data-weekday="${weekday}"]`)
    expect(cells(0).map(cell => cell.attributes('data-level'))).toEqual(Array(24).fill('1'))
    expect(cells(3).slice(0, thursday.length).map(cell => cell.attributes('data-level')))
      .toEqual(['0', '1', '1', '1', '2', '2', '3', '3', '4', '4', '4'])
    const detail = wrapper.get('[data-tracker-hour-detail]')
    await cells(0)[23].trigger('mouseenter')
    expect(detail.text()).toContain('23:00–24:00 · 1 min')
    await cells(3)[1].trigger('mouseenter')
    expect(detail.text()).toContain('<1 min')
    await cells(3)[10].trigger('mouseenter')
    expect(detail.text()).toContain('70 min')
    await wrapper.get('ul').trigger('mouseleave')
    expect(detail.text()).toBe('Average work per hour')
    wrapper.unmount()
  })

  it('uses the selected project’s own days, including the empty key for unassigned work', () => {
    const one = workPattern(report, 'one')
    expect(one).toMatchObject({ count: 2, average: 2.5 * hour })
    expect(chartBars(one.days, 'year', range)[1].value).toBe(hour)
    expect(workPattern(report, '')).toMatchObject({ count: 3, average: 7 * hour / 3 })
    expect(workPattern(report, 'absent')).toMatchObject({ count: 0, average: 0, seconds: 0 })
  })

  it('keeps leap days and distinguishes a pending day from a gap', () => {
    const month = reportRange('month', new Date(2024, 1, 29))
    const bars = chartBars(workPattern(report, null).days, 'month', month)
    expect(bars).toHaveLength(29)
    expect(bars[0]).toMatchObject({ active: 0, value: 0 })
    expect(bars[10]).toMatchObject({ active: hour, pending: hour, value: 0 })
    expect(bars[28]).toMatchObject({ key: '2024-02-29', value: hour })
    const all = chartBars(workPattern(report, null).days, 'all', reportRange('all', null, new Date(2025, 0, 1)))
    expect(all.map(bar => bar.key)).toEqual(['2024', '2025'])
  })

  it.each(['week', 'month'])('plots separate sessions at wall times on the %s clock', async period => {
    const date = new Date(2026, 11, 14)
    const ranges = [[9 * hour, 10 * hour], [15 * hour, 17 * hour]]
    const totals = { Work: 3 * hour }
    const current = {
      totals, days: [{ date: '2026-12-14', totals, clockRanges: ranges }],
      heatmap: [9, 15, 16].map(hour => ({ weekday: 0, hour, workSeconds: 3600 })),
    }
    const wrapper = mount(TrackerPatterns, { props: {
      report: current, period, range: reportRange(period, date),
    } })
    const grid = wrapper.get('[data-tracker-clock]')
    expect(grid.get('.guide').text()).toBe('00:00')
    expect(grid.findAll('.guide').at(-1).text()).toBe('24:00')
    const row = grid.get('[data-tracker-bar="2026-12-14"]')
    const slots = row.findAll('.segment')
    expect(slots.map(slot => slot.element.style.left)).toEqual(['37.5%', '62.5%'])
    expect(parseFloat(slots[0].element.style.width)).toBeCloseTo(100 / 24)
    expect(row.attributes('aria-description')).toContain('09:00–10:00, 15:00–17:00')
    expect(row.get('.value').text()).toBe('3h')
    await row.trigger('click')
    expect(wrapper.emitted('open')).toEqual([['day', date.getTime()]])
    if (period === 'month') {
      expect(wrapper.get(timeline).element.checked).toBe(true)
      expect(wrapper.find('[data-tracker-weekdays]').exists()).toBe(false)
      await wrapper.get(weekdays).setValue()
      expect(wrapper.find('[data-tracker-clock]').exists()).toBe(false)
      expect(wrapper.find('[data-tracker-bar]').exists()).toBe(false)
      expect(wrapper.findAll('[data-tracker-weekdays] li')).toHaveLength(7)
      const monday = wrapper.get('[data-tracker-weekdays] li').findAll('[data-hour]')
      expect(monday).toHaveLength(24)
      expect(monday[9].attributes('data-level')).toBe('4')
      expect(monday[12].attributes('data-level')).toBe('0')
      await wrapper.get(timeline).setValue()
      expect(wrapper.find('[data-tracker-weekdays]').exists()).toBe(false)
      expect(wrapper.findAll('[data-tracker-clock] .segment')).toHaveLength(2)
    } else {
      expect(wrapper.find(weekdays).exists()).toBe(false)
    }
    wrapper.unmount()
  })

  it('shows the active-time fallback through 24:00 on the day strip', () => {
    const totals = { UNKNOWN: 2 * hour }
    const current = { totals, days: [{ date: '2024-02-29', totals, clockRanges: [[22 * hour, 24 * hour]] }] }
    const wrapper = mount(TrackerPatterns, { props: {
      report: current, period: 'day', range: reportRange('day', new Date(2024, 1, 29)),
    } })
    const strip = wrapper.get('[data-tracker-clock="day"]')
    expect(strip.get('[role=img]').attributes('aria-label')).toBe('Active hours: 22:00–24:00')
    expect(parseFloat(strip.get('.segment').element.style.left)).toBeCloseTo(100 * 22 / 24)
    expect(parseFloat(strip.get('.segment').element.style.width)).toBeCloseTo(100 * 2 / 24)
    wrapper.unmount()
  })

  it('uses a common hour scale and opens the selected month at local midnight', async () => {
    const wrapper = mount(TrackerPatterns, { props: { report, period: 'year', range } })
    const columns = wrapper.findAll('[data-tracker-bar]')
    const height = i => parseFloat(columns[i].get('.bar').element.style.height)
    expect(height(0) / height(1)).toBeCloseTo(4)
    expect(columns[2].element.disabled).toBe(true)
    await columns[1].trigger('click')
    expect(wrapper.emitted('open')).toEqual([['month', new Date(2024, 1, 1).getTime()]])
    const heatmap = [{ weekday: 0, hour: 8, workSeconds: 3600 }]
    await wrapper.setProps({ projectKey: 'one', report: { ...report, heatmap } })
    expect(wrapper.get('[data-tracker-headline]').text()).toContain('2h 30m')
    await wrapper.get(weekdays).setValue()
    expect(wrapper.get(weekdays).element.checked).toBe(true)
    expect(wrapper.find('[data-tracker-bar]').exists()).toBe(false)
    expect(wrapper.text()).not.toContain('Monthly averages')
    const eight = wrapper.get('[data-weekday="0"][data-hour="8"]')
    expect(eight.attributes('data-level')).toBe('2')
    expect(eight.attributes('aria-label')).toContain('08:00–09:00 · 30 min')
    expect(wrapper.get('[data-weekday="1"][data-hour="8"]').attributes('data-level')).toBe('empty')
    expect(wrapper.findAll('li')).toHaveLength(7)
    expect(wrapper.get('li').text()).toContain('2h 30m')
    await wrapper.get(timeline).setValue()
    expect(wrapper.find('[data-tracker-weekdays]').exists()).toBe(false)
    expect(wrapper.findAll('[data-tracker-bar]')).toHaveLength(12)
    await wrapper.get('[data-tracker-clear-project]').trigger('click')
    expect(wrapper.emitted('clear')).toHaveLength(1)
    wrapper.unmount()
  })

  it('keeps the weekday choice for All time and shows only a timeline for Week', async () => {
    const props = { report, period: 'all', range: reportRange('all', null, new Date(2025, 0, 1)), averages: true }
    const wrapper = mount(TrackerPatterns, { props })
    expect(wrapper.get(weekdays).element.checked).toBe(true)
    expect(wrapper.find('[data-tracker-bar]').exists()).toBe(false)
    await wrapper.setProps({ period: 'week', range: reportRange('week', new Date(2024, 0, 1)) })
    expect(wrapper.find(weekdays).exists()).toBe(false)
    expect(wrapper.find('[data-tracker-weekdays]').exists()).toBe(false)
    expect(wrapper.get('[data-tracker-clock="week"]').findAll('[data-tracker-bar]')).toHaveLength(7)
    expect(wrapper.emitted('update:averages')).toBeUndefined()
    wrapper.unmount()
  })

  it('does not present missing or unclassified time as a zero-hour workday', () => {
    const empty = { days: [{ date: '2024-01-03', totals: { UNKNOWN: hour } }], totals: { UNKNOWN: hour } }
    const wrapper = mount(TrackerPatterns, { props: { report: empty, period: 'year', range, averages: true } })
    expect(wrapper.find(weekdays).exists()).toBe(false)
    expect(wrapper.find('[data-tracker-weekdays]').exists()).toBe(false)
    expect(wrapper.text()).toContain('1h active')
    expect(wrapper.text()).toContain('1h pending')
    expect(wrapper.text()).not.toContain('per workday')
    expect(wrapper.get('[data-tracker-bar="2024-01"]').element.disabled).toBe(false)
    expect(wrapper.get('[data-tracker-bar="2024-02"]').element.disabled).toBe(true)
    wrapper.unmount()
  })
})
