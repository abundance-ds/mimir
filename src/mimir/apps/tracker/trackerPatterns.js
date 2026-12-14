import { dateKey } from './trackerDateRange.js'

export function activeTime(totals) {
  return ['Work', 'Leisure', 'Other', 'UNKNOWN'].reduce((sum, key) => sum + (totals[key] || 0), 0)
}

export function workPattern(report, projectKey) {
  const project = report.projects?.find(row => row.key === projectKey)
  const days = report.days.map(({ date, totals, clockRanges = [] }) => {
    const seconds = projectKey === null ? totals.Work || 0 : project?.dailySeconds?.[date] || 0
    return {
      date, seconds, clockRanges,
      active: projectKey === null ? activeTime(totals) : seconds,
      pending: projectKey === null ? totals.UNKNOWN || 0 : 0,
    }
  })
  const seconds = projectKey === null ? report.totals.Work || 0 : project?.seconds || 0
  const count = days.filter(day => day.seconds > 0).length
  return { project, days, seconds, count, average: count ? seconds / count : 0 }
}

function bucket() {
  return { seconds: 0, count: 0, active: 0, pending: 0 }
}

function add(target, day) {
  target.active += day.active
  target.pending += day.pending
  if (day.seconds) {
    target.seconds += day.seconds
    target.count++
  }
}

function weekdayIndex(date) {
  return (date.getDay() + 6) % 7 // Native reports start the week on Monday.
}

export function weekdayAverages(days, heatmap = []) {
  const rows = Array.from({ length: 7 }, () => ({ ...bucket(), hours: Array(24).fill(0) }))
  for (const day of days) {
    add(rows[weekdayIndex(new Date(`${day.date}T12:00:00`))], day)
  }
  // Use the same denominator for every hour. A Monday worked only in the
  // afternoon contributes zero to the morning, not a missing sample.
  for (const cell of heatmap) {
    const row = rows[cell.weekday]
    if (row.count && cell.workSeconds) row.hours[cell.hour] = cell.workSeconds / row.count
  }
  const format = new Intl.DateTimeFormat(undefined, { weekday: 'long' })
  const short = new Intl.DateTimeFormat(undefined, { weekday: 'short' })
  return rows.map((row, i) => {
    const date = new Date(2024, 0, 1 + i) // Jan 1, 2024 was a Monday.
    return {
      label: format.format(date), short: short.format(date), hours: row.hours,
      count: row.count, value: row.count ? row.seconds / row.count : 0,
    }
  })
}

export function clockPosition(seconds) {
  return `${100 * seconds / 86400}%`
}

export function hourLabel(hour) {
  return `${String(hour).padStart(2, '0')}:00`
}

export function clockDescription(ranges, title) {
  const time = seconds => [Math.floor(seconds / 3600), Math.floor(seconds / 60) % 60]
    .map(part => String(part).padStart(2, '0')).join(':')
  const times = ranges.slice(0, 4).map(([start, end]) => `${time(start)}–${time(end)}`)
  if (ranges.length > 4) times.push(`${ranges.length - 4} more`)
  return `${title}: ${times.join(', ')}`
}

// A bar spans one calendar unit, even on a short day or a month with no data.
// A month/year bar is a per-workday average, not a sum of daily averages.
export function chartBars(days, period, range) {
  const unit = period === 'all' ? 'year' : period === 'year' ? 'month' : 'day'
  const size = { year: 4, month: 7, day: 10 }[unit]
  const groups = new Map()
  for (const day of days) {
    const key = day.date.slice(0, size)
    if (!groups.has(key)) groups.set(key, bucket())
    const group = groups.get(key)
    add(group, day)
    if (unit === 'day') group.clockRanges = day.clockRanges
  }
  const format = new Intl.DateTimeFormat(undefined, {
    all: { year: 'numeric' },
    year: { month: 'short' },
    month: { weekday: 'short', day: 'numeric' },
    week: { weekday: 'short', day: 'numeric' },
  }[period])
  const full = new Intl.DateTimeFormat(undefined, {
    year: { month: 'long' }, month: { weekday: 'short', month: 'short', day: 'numeric' },
  }[period] || { dateStyle: 'medium' })
  const cursor = new Date(range.startMs)
  if (period === 'all') {
    const first = days.find(day => day.active)
    if (!first) return []
    cursor.setFullYear(Number(first.date.slice(0, 4)), 0, 1)
  }
  const bars = []
  while (cursor.getTime() < range.endMs) {
    const key = dateKey(cursor).slice(0, size)
    const group = groups.get(key) || bucket()
    bars.push({
      ...group,
      key,
      unit,
      start: cursor.getTime(),
      weekday: weekdayIndex(cursor),
      label: format.format(cursor),
      title: period === 'all' ? key : full.format(cursor),
      value: group.count ? group.seconds / group.count : 0,
    })
    if (unit === 'year') cursor.setFullYear(cursor.getFullYear() + 1)
    else if (unit === 'month') cursor.setMonth(cursor.getMonth() + 1)
    else cursor.setDate(cursor.getDate() + 1)
  }
  return bars
}
