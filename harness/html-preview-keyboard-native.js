import { ref } from 'vue'
import { createPinia, setActivePinia } from 'pinia'
import { invoke } from '@tauri-apps/api/core'
import { installNativeEditorMenu } from '../src/editor/nativeMenu.js'
import { useWorkbenchKeyboardRouting } from '../src/mimir/composables/useWorkbenchKeyboardRouting.js'

// Run inside html_preview_smoke with this file bundled by Bun. No normal app
// services start, and the native fixture owns all files and menu key events.
setActivePinia(createPinia())
const check = (value, message) => { if (!value) throw new Error(message) }
const pause = () => new Promise(resolve => setTimeout(resolve, 20))
async function until(predicate) {
  for (let i = 0; i < 100; i++) { if (predicate()) return; await pause() }
  throw new Error('Native menu action did not arrive.')
}

async function run() {
  document.body.innerHTML = '<div data-pane="editor"><button id="source">Source</button></div><div data-pane="activity"><button id="main">Main</button></div>'
  const source = document.querySelector('#source')
  const frame = document.createElement('iframe')
  frame.sandbox = 'allow-scripts allow-forms allow-modals allow-downloads'
  document.querySelector('[data-pane="editor"]').append(frame)
  let loaded = null
  let retained = null
  let inputFocused = false
  window.addEventListener('message', event => {
    if (event.source !== frame.contentWindow) return
    if (event.data?.ready) loaded = event.data
    if (event.data?.retained) retained = event.data
    if (event.data?.focused) inputFocused = true
  })
  const location = await invoke('html_preview_open', {
    path: window.__HTML_SMOKE_SOURCE__, workspacePath: null,
    content: `<input id="note" value="Initial value"><script>
      const input=document.querySelector('input');input.value='Retain this edit';
      const pageId=Math.random();
      let isolated=false;try {parent.document.body}catch {isolated=true}
      addEventListener('load',()=>{input.focus();parent.postMessage({ready:true,pageId,isolated,focused:document.activeElement===input},'*')});
      addEventListener('message',event=>{
        if(event.data==='focus'){input.focus();parent.postMessage({focused:document.activeElement===input},'*')}
        else parent.postMessage({retained:true,pageId,value:input.value},'*');
      });
    </script>`,
  })
  frame.src = location.url
  await until(() => loaded)
  const pageId = loaded.pageId
  check(loaded.isolated, 'The page must remain isolated.')
  let selected = 'rendered'
  const directions = []
  const quickOpen = ref(false)
  const workbench = { activeActivityId: 'one' }
  const router = useWorkbenchKeyboardRouting({
    quickOpen, settings: {}, editorFiles: {}, workbench,
    editorRef: ref({ mimirCycleTab(direction) {
      directions.push(direction)
      selected = selected === 'rendered' ? 'source' : 'rendered'
      frame.hidden = selected !== 'rendered'
      ;(selected === 'rendered' ? frame : source).focus()
    } }),
    sidebarActivities: ref([{ id: 'one' }, { id: 'two' }]),
    selectActivity: id => { workbench.activeActivityId = id },
  })
  await installNativeEditorMenu({ actions: { cycleTab: router.cycleNativeFocusedSurface } })
  frame.focus()
  check(document.activeElement === frame, 'The parent must see iframe focus.')
  frame.contentWindow.postMessage('focus', '*')
  await until(() => inputFocused)
  for (const direction of [-1, 1, 1, -1]) {
    const count = directions.length
    check(await invoke('smoke_tab_key', { direction }), 'The native accelerator did not match.')
    await until(() => directions.length > count)
    check(directions.length === count + 1 && directions.at(-1) === direction, 'The shortcut must switch once, in the requested direction.')
  }
  check(selected === 'rendered' && document.activeElement === frame, 'Focus must return to the rendered tab.')
  frame.contentWindow.postMessage('inspect', '*')
  await until(() => retained)
  check(retained.pageId === pageId && retained.value === 'Retain this edit', 'Tab switching must retain page state.')

  quickOpen.value = true
  await invoke('smoke_tab_key', { direction: 1 })
  await pause()
  check(directions.length === 4, 'Go to must block tab switching.')
  quickOpen.value = false
  const modal = document.createElement('div')
  modal.setAttribute('aria-modal', 'true')
  document.body.append(modal)
  await invoke('smoke_tab_key', { direction: -1 })
  await pause()
  check(directions.length === 4, 'A modal must block tab switching.')
  modal.remove()
  document.querySelector('#main').focus()
  await invoke('smoke_tab_key', { direction: 1 })
  await until(() => workbench.activeActivityId === 'two')
  check(directions.length === 4, 'Main focus must not switch Editor tabs.')
  await invoke('html_preview_close', { id: location.id })
  return { ok: true, directions, pageStateRetained: true, modalGuards: true, focusedPane: true }
}

setTimeout(() => invoke('smoke_result', { result: { ok: false, error: 'Keyboard smoke timed out.' } }), 15000)
run().then(result => invoke('smoke_result', { result }))
  .catch(error => invoke('smoke_result', { result: { ok: false, error: String(error) } }))
