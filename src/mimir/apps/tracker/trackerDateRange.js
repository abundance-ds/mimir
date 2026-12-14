export function moveRangeAnchor(value, tab, direction) {
  const date = new Date(value)
  if (tab === 'day') date.setDate(date.getDate() + direction)
  else if (tab === 'week') date.setDate(date.getDate() + direction * 7)
  else if (tab === 'month') {
    date.setDate(1)
    date.setMonth(date.getMonth() + direction)
  } else if (tab === 'year') {
    date.setFullYear(date.getFullYear() + direction, 0, 1)
  }
  return date
}

export function reportRange(tab, value, now = new Date()) {
  const anchor = new Date(value)
  if (tab === 'all') {
    const tomorrow = startOfDay(now)
    tomorrow.setDate(tomorrow.getDate() + 1)
    return {
      startMs: new Date(2000, 0, 1).getTime(),
      endMs: tomorrow.getTime(),
    }
  }
  let start
  let end
  if (tab === 'year') {
    start = new Date(anchor.getFullYear(), 0, 1)
    end = new Date(anchor.getFullYear() + 1, 0, 1)
  } else if (tab === 'month') {
    start = new Date(anchor.getFullYear(), anchor.getMonth(), 1)
    end = new Date(anchor.getFullYear(), anchor.getMonth() + 1, 1)
  } else if (tab === 'week') {
    start = startOfDay(anchor)
    const weekday = (start.getDay() + 6) % 7
    start.setDate(start.getDate() - weekday)
    end = new Date(start)
    end.setDate(end.getDate() + 7)
  } else {
    start = startOfDay(anchor)
    end = new Date(start)
    end.setDate(end.getDate() + 1)
  }
  return { startMs: start.getTime(), endMs: end.getTime() }
}

export function rangeLabel(tab, range) {
  if (tab === 'all') return 'All recorded time'
  const start = new Date(range.startMs)
  if (tab === 'year') return String(start.getFullYear())
  if (tab === 'month') return start.toLocaleDateString(undefined, { month: 'long', year: 'numeric' })
  if (tab === 'day') return start.toLocaleDateString(undefined, { dateStyle: 'full' })
  const dates = new Intl.DateTimeFormat(undefined, { day: 'numeric', month: 'short', year: 'numeric' })
  return dates.formatRange(start, range.endMs - 1)
}

// Native reports use calendar dates in the system timezone, not UTC instants.
export function dateKey(date) {
  const two = value => String(value).padStart(2, '0')
  return `${date.getFullYear()}-${two(date.getMonth() + 1)}-${two(date.getDate())}`
}

function startOfDay(value) {
  const date = new Date(value)
  date.setHours(0, 0, 0, 0)
  return date
}
