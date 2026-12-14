// Real Tracker surfaces with disposable native-shaped replies. No provider calls.
import { createApp, h } from 'vue'
import { createPinia } from 'pinia'
import '../src/shared/styles/app.css'
import TrackerApp from '../src/mimir/apps/TrackerApp.vue'
import { dateKey } from '../src/mimir/apps/tracker/trackerDateRange.js'
import statusFixture from '../src-tauri/tests/fixtures/ipc/tracker_status.json'
import queryFixture from '../src-tauri/tests/fixtures/ipc/tracker_query.json'
import reportFixture from '../src-tauri/tests/fixtures/ipc/tracker_report.json'

const status = structuredClone(statusFixture)
status.config.enabled = false
const blocks = []
const names = { atlas: 'Field Atlas', notes: 'Research notes', '': 'Work without a project' }
for (let i = 0; i < 400; i++) {
  const date = new Date()
  date.setDate(date.getDate() - i)
  if (i && (date.getDay() === 0 || (date.getDay() === 6 && i % 3))) continue
  let time = date.setHours(9, i ? (i * 43) % 180 - 60 : 0, 0, 0)
  function record(activity, minutes, appName, projectKey = null) {
    const endMs = time + minutes * 60_000
    blocks.push({
      ...queryFixture.blocks[0], id: blocks.length + 1, startMs: time, endMs,
      durationSeconds: minutes * 60, activity, appName, projectKey,
      projectSource: projectKey && appName === 'Mimir' ? 'direct' : 'inferred',
      canMatchProject: !!appName, domain: appName === 'Chrome' ? 'youtube.com' : null,
      windowTitle: appName === 'Chrome' ? 'SQLite WAL explained' : 'Project notes',
    })
    time = endMs
  }
  record('Work', 60 + (i * 43) % 138, 'Mimir', 'atlas')
  if (!i) record('UNKNOWN', 15, 'Chrome')
  record('Work', 25, 'Safari', 'atlas')
  record('Break', 20, null)
  if (i % 3 !== 2) record('Work', 60 + (i * 37) % 160, 'Mimir', 'notes')
  record('Leisure', 15 + i % 40, 'Music')
  if (i % 4 === 0) record('Work', 35, 'Mail')
}
function matches({ startMs, endMs, projectKey, search }) {
  return blocks.filter(b => b.endMs > startMs && b.startMs < endMs &&
    (projectKey == null || (b.activity === 'Work' && (b.projectKey || '') === projectKey)) &&
    (!search || [b.appName, b.windowTitle, b.activity].join(' ').toLowerCase().includes(search.toLowerCase())))
}
function report(args) {
  const days = new Map()
  const heatmap = new Map()
  const projects = Object.entries(names).map(([key, name]) => ({
    key, name, seconds: 0, directSeconds: 0, inferredSeconds: 0, manualSeconds: 0, dailySeconds: {},
  }))
  const totals = {}
  const sessions = []
  const rows = matches({ startMs: args.startMs, endMs: args.endMs }).sort((a, b) => a.startMs - b.startMs)
  for (const block of rows) {
    const date = dateKey(new Date(block.startMs))
    if (!days.has(date)) days.set(date, { date, totals: {}, clockRanges: [] })
    const seconds = block.durationSeconds
    for (const map of [totals, days.get(date).totals]) map[block.activity] = (map[block.activity] || 0) + seconds
    if (block.activity !== 'Work') continue
    const project = projects.find(p => p.key === (block.projectKey || ''))
    project.seconds += seconds
    project[`${block.projectSource}Seconds`] += seconds
    project.dailySeconds[date] = (project.dailySeconds[date] || 0) + seconds
    if (args.projectKey == null || args.projectKey === project.key) {
      const ranges = days.get(date).clockRanges
      const local = new Date(block.startMs)
      const start = local.getHours() * 3600 + local.getMinutes() * 60
      if (args.endMs - args.startMs <= 32 * 86400000) {
        if (ranges.at(-1)?.[1] === start) ranges.at(-1)[1] += seconds
        else ranges.push([start, start + seconds])
      }
      const weekday = (local.getDay() + 6) % 7
      for (let hour = local.getHours(); hour * 3600 < start + seconds; hour++) {
        const key = weekday * 24 + hour
        const cell = heatmap.get(key) || { weekday, hour, workSeconds: 0 }
        cell.workSeconds += Math.min(start + seconds, (hour + 1) * 3600) - Math.max(start, hour * 3600)
        heatmap.set(key, cell)
      }
    }
    if (args.projectKey !== project.key) continue
    if (sessions.at(-1)?.endMs !== block.startMs) sessions.push({ startMs: block.startMs, seconds: 0, blockIds: [] })
    sessions.at(-1).endMs = block.endMs
    sessions.at(-1).seconds += seconds
    sessions.at(-1).blockIds.push(block.id)
  }
  return { ...reportFixture, ...args, totals, projects, sessions, days: [...days.values()], heatmap: [...heatmap.values()] }
}
let previous
window.__TAURI_INTERNALS__ = {
  metadata: { currentWindow: { label: 'tracker-check' }, currentWebview: { label: 'tracker-check' } },
  transformCallback: () => 0, unregisterCallback: () => {},
  invoke: async (command, args = {}) => {
    switch (command) {
      case 'tracker_status': return structuredClone(status)
      case 'tracker_query': {
        const { offset, limit } = args.query
        const rows = matches(args.query).sort((a, b) => b.startMs - a.startMs)
        return structuredClone({ blocks: rows.slice(offset, offset + limit), total: rows.length, offset, limit })
      }
      case 'tracker_report': return structuredClone(report(args))
      case 'tracker_project_edit': return 'project-edit'
      case 'tracker_project_undo': return null
      case 'tracker_classifications': return []
      case 'tracker_project_rules': return []
      case 'tracker_classification_progress': return { pending: 1800, pendingDays: 30, running: false, revision: 1 }
      case 'tracker_correct_activity': {
        previous = structuredClone(blocks)
        blocks.find(b => b.id === args.request.blockId).activity = args.request.activity
        return { token: 'fixture-undo', affected: 34, scope: 'title', availableScopes: ['occurrence', 'title', 'website', 'app'] }
      }
      case 'tracker_undo_correction': blocks.splice(0, blocks.length, ...previous); return null
      case 'tracker_set_enabled': status.config.enabled = args.enabled; return structuredClone(status)
      default: return null
    }
  },
}
document.documentElement.dataset.theme = 'parchment'
document.body.style.cssText = 'margin:0;height:100vh;overflow:hidden'
createApp({ render: () => h('div', { style: 'height:100vh' }, [h(TrackerApp, { active: true })]) }).use(createPinia()).mount('#app')
