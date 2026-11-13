// Real Tracker surfaces with deterministic native-shaped replies. No provider calls.
import { createApp, h } from 'vue'
import { createPinia } from 'pinia'
import '../src/shared/styles/app.css'
import TrackerApp from '../src/mimir/apps/TrackerApp.vue'
import statusFixture from '../src-tauri/tests/fixtures/ipc/tracker_status.json'
import queryFixture from '../src-tauri/tests/fixtures/ipc/tracker_query.json'
import reportFixture from '../src-tauri/tests/fixtures/ipc/tracker_report.json'
const status = structuredClone(statusFixture)
status.config.enabled = false
const page = structuredClone(queryFixture)
const start = new Date().setHours(9, 0, 0, 0)
page.blocks = Array.from({ length: 5 }, (_, index) => ({ ...page.blocks[0], id: index + 1,
  startMs: start + index * 900000, endMs: start + (index + 1) * 900000,
  activity: index === 0 ? 'Work' : 'UNKNOWN', appName: index === 0 ? 'Mimir' : 'Google Chrome',
  domain: index === 0 ? null : 'youtube.com', windowTitle: index === 0 ? 'Project notes' : 'SQLite WAL explained',
}))
page.total = page.blocks.length
const report = { ...reportFixture, days: [], heatmap: [], totals: { Work: 3600, Leisure: 1800, Other: 7200, UNKNOWN: 1800, AFK: 36000 } }
let previous
window.__TAURI_INTERNALS__ = {
  metadata: { currentWindow: { label: 'tracker-check' }, currentWebview: { label: 'tracker-check' } },
  transformCallback: () => 0, unregisterCallback: () => {},
  invoke: async (command, args = {}) => {
    switch (command) {
      case 'tracker_status': return structuredClone(status)
      case 'tracker_query': return structuredClone(page)
      case 'tracker_report': return structuredClone(report)
      case 'tracker_classifications': return []
      case 'tracker_classification_progress': return { pending: 1800, pendingDays: 30, running: false, revision: 1 }
      case 'tracker_correct_activity': {
        previous = structuredClone(page.blocks)
        const block = page.blocks.find(b => b.id === args.request.blockId)
        block.activity = args.request.activity
        return { token: 'fixture-undo', affected: 34, scope: args.request.scope || 'title' }
      }
      case 'tracker_undo_correction': page.blocks = previous; return null
      case 'tracker_set_enabled': status.config.enabled = args.enabled; return structuredClone(status)
      default: return null
    }
  },
}
document.documentElement.dataset.theme = 'light'
document.body.style.cssText = 'margin:0;height:100vh;overflow:hidden'
createApp({ render: () => h('div', { style: 'height:100vh' }, [h(TrackerApp, { active: true })]) }).use(createPinia()).mount('#app')
