import { createApp, h, nextTick } from 'vue'
import { createPinia } from 'pinia'
import { EditorView } from '@codemirror/view'
import { Chunk } from '@codemirror/merge'
import { useDiffStore } from '../src/stores/diff.js'
import DiffView from '../src/editor/components/workspace/DiffView.vue'
import '../src/shared/styles/app.css'

document.documentElement.dataset.theme = 'studio'
const pinia = createPinia()
createApp({ render: () => h('main', { class: 'flex h-full min-h-0 flex-col' }, [h(DiffView)]) }).use(pinia).mount('#app')
const diff = useDiffStore(pinia)

// Repeated prose with edits throughout the file exercises the costly full
// comparison. This fixture contains no user document or saved review data.
const original = Array.from({ length: 60 }, (_, i) => `## Section ${i}\n\nThe project team will review the current document and keep the approved proposal. This paragraph describes the existing process, its inputs, and the expected result. Check the source before you apply the next change.\n`).join('\n')
const modified = original.replace(/project team/g, 'review group').replace(/current document/g, 'updated document')
  .replace(/existing process/g, 'revised procedure').replace(/expected result/g, 'required outcome')

async function run({ layout = 'unified', fullCount = false, count = 100 } = {}) {
  diff.activate({ original, modified })
  diff.setLayout(layout)
  await nextTick()
  const editor = EditorView.findFromDOM([...document.querySelectorAll('.cm-editor')].at(-1))
  const record = diff.recordReviewChange
  const build = Chunk.build
  const updateB = Chunk.updateB
  let fullBuilds = 0
  let mergeMs = 0, recordMs = 0
  const times = []
  const costs = []
  Chunk.build = function (...args) { fullBuilds++; return build.apply(this, args) }
  Chunk.updateB = function (...args) {
    const start = performance.now()
    try { return updateB.apply(this, args) } finally { mergeMs += performance.now() - start }
  }
  // Diagnostic baseline: reproduce the old full-count path while keeping the
  // same editor, fixture, and history code for a controlled comparison.
  diff.recordReviewChange = (session, base, result, action, update) => {
    const start = performance.now()
    try { return record(session, base, result, action, fullCount ? { ...update, chunkCount: undefined } : update) }
    finally { recordMs += performance.now() - start }
  }
  let pos = modified.indexOf('review group')
  try {
    for (let i = 0; i < count; i++) {
      const start = performance.now()
      mergeMs = 0; recordMs = 0
      editor.dispatch({ changes: { from: pos, insert: 'x' }, selection: { anchor: ++pos }, userEvent: 'input.type' })
      const dispatchMs = performance.now() - start
      await nextTick()
      times.push(performance.now() - start)
      costs.push({ index: i, totalMs: times.at(-1), dispatchMs, mergeMs, recordMs })
    }
    const result = diff.currentReview.result
    if (result !== editor.state.doc.toString()) throw new Error('The review text is stale.')
    if (!fullCount && fullBuilds) throw new Error('Typing rebuilt the full diff.')
    const sorted = times.slice().sort((a, b) => a - b)
    return { layout, fullCount, count, fullBuilds, historyEntries: diff.currentReview.past.length,
      historyBytes: new TextEncoder().encode(JSON.stringify(diff.currentReview.past)).length,
      slowest: costs.reduce((a, b) => a.totalMs > b.totalMs ? a : b),
      medianMs: sorted[Math.floor(sorted.length / 2)], p95Ms: sorted[Math.floor(sorted.length * .95)], maxMs: sorted.at(-1) }
  } finally {
    diff.recordReviewChange = record
    Chunk.build = build
    Chunk.updateB = updateB
  }
}

window.reviewPerformance = { run, diff }
if (new URLSearchParams(location.search).has('run')) {
  try {
    const results = []
    for (const layout of ['unified', 'split']) {
      results.push(await run({ layout, fullCount: true, count: 5 }))
      results.push(await run({ layout, count: 100 }))
    }
    window.reviewPerformance.results = results
    window.webkit?.messageHandlers?.reviewProbe?.postMessage(JSON.stringify({ results }))
  } catch (error) {
    window.reviewPerformance.error = error.stack || String(error)
    window.webkit?.messageHandlers?.reviewProbe?.postMessage(JSON.stringify({ error: window.reviewPerformance.error }))
  }
}
