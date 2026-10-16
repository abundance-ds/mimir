import { createApp, h, reactive } from 'vue'
import { createPinia } from 'pinia'
import AppHeader from '../src/editor/components/shell/AppHeader.vue'
import HtmlPreview from '../src/editor/components/workspace/HtmlPreview.vue'
import { useHtmlPreviews } from '../src/editor/composables/useHtmlPreviews.js'
import '../src/shared/styles/app.css'

document.documentElement.dataset.theme = 'studio'
const source = reactive({ id: 1, path: '/sample/report.html', kind: 'text', workspacePath: '', content: `<!doctype html>
<html><head><base href="${location.origin}/harness/html-preview-assets/"><link rel="stylesheet" href="page.css"></head>
<body><h1>Project report</h1><p>Review this page while the source remains open in its own tab.</p>
<label>Review note <input id="note" value="Keep this note"></label>
<button id="counter">Count: 0</button><p id="data"></p><script type="module" src="page.js"></script></body></html>` })
const resources = new Map()
window.__TAURI_INTERNALS__ = { invoke: async (command, args) => {
  if (command === 'html_preview_open') {
    const id = crypto.randomUUID()
    const url = URL.createObjectURL(new Blob([args.content], { type: 'text/html' }))
    resources.set(id, url)
    return { id, url }
  }
  if (command === 'html_preview_close') {
    URL.revokeObjectURL(resources.get(args.id))
    resources.delete(args.id)
    return
  }
  throw new Error(`Unexpected harness command: ${command}`)
} }
createApp({ setup() {
  const model = useHtmlPreviews(reactive({ openFiles: [source], workspaceProjectionEnabled: false, workspaceScope: '' }))
  window.htmlPreviewHarness = { model, source }
  return () => h('main', { class: 'flex h-full min-h-0 flex-col bg-surface' }, [
    h(AppHeader, { embedded: true, tabs: [{ id: 1, name: 'report.html' }, ...model.tabs.value],
      activeTab: model.visible.value ? 1 : 0, htmlAction: model.visible.value ? 'refresh' : 'render',
      htmlBusy: model.active.value?.busy, htmlError: model.active.value?.error,
      onHtmlAction: () => model.visible.value ? model.refresh() : model.render(source),
      onSelectTab: index => { model.activeId.value = index === 0 ? null : model.tabs.value[index - 1].id },
      onCloseTab: index => { if (index > 0) model.close(model.tabs.value[index - 1].id) },
    }),
    ...model.entries.value.map(entry => h(HtmlPreview, { key: entry.id, entry,
      style: { display: model.active.value?.id === entry.id ? undefined : 'none' } })),
    h('textarea', { 'aria-label': 'HTML source', class: 'min-h-0 flex-1 p-7 font-mono text-[13px] text-ink outline-none',
      style: { display: model.visible.value ? 'none' : undefined }, value: source.content,
      onInput: event => { source.content = event.target.value },
    }),
  ])
} }).use(createPinia()).mount('#app')
