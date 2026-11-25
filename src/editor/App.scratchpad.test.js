import { nextTick, watch } from 'vue'
import { enableAutoUnmount, flushPromises, mount } from '@vue/test-utils'
import { afterEach, beforeEach, expect, it, vi } from 'vitest'
import { invoke } from '@tauri-apps/api/core'
import { redo, undo } from '@codemirror/commands'
import App from './App.vue'
import EditorSurface from './components/workspace/EditorSurface.vue'
import { useFileStore } from '../stores/files.js'
import { useScratchpadStore } from '../stores/scratchpad.js'
import { useDiffStore } from '../stores/diff.js'
import previousInstructions from '../test/fixtures/agents-starter-before-context-guide.md?raw'
import { executeToolRequest } from '../services/toolRuntime.js'

vi.mock('../services/session.js', () => ({ loadSession: vi.fn(async () => null), saveSession: vi.fn(async () => {}) }))
vi.mock('./nativeMenu.js', () => ({ installNativeEditorMenu: vi.fn(async () => true), shouldInstallNativeEditorMenu: () => false }))
enableAutoUnmount(afterEach)

const path = '/work/.mimir/scratchpad.md'
const otherPath = '/other/.mimir/scratchpad.md'
function update(content, target = path, external = false) {
  const store = useScratchpadStore()
  const history = [...store.get(target).history, { time: store.get(target).history.length + 1, content }]
  store.apply({ path: target, content, history }, { external })
}

beforeEach(() => {
  vi.mocked(invoke).mockImplementation(async (command, args) => {
    const store = useScratchpadStore()
    if (command === 'read_text_file') return { content: store.entries[args.path]?.content ?? 'Ordinary note' }
    if (command === 'scratchpad_snapshot') return { ...store.get(args.path) }
    if (command === 'scratchpad_resolve') return [path, otherPath].includes(args.path) ? args.path : null
    if (command === 'scratchpad_prepare') return `${args.workspace}/.mimir/scratchpad.md`
    if (command === 'scratchpad_save') return { path: args.path, content: args.content, history: [...store.get(args.path).history, { time: Date.now(), content: args.content }] }
    return null
  })
  update('Scratchpad text')
  update('Other project text', otherPath)
})

async function setup() {
  const files = useFileStore()
  await files.openFile(path, 'Scratchpad text', { meta: { scratchpad: true } })
  const scratchpad = files.currentFile
  await files.openFile(otherPath, 'Other project text', { meta: { scratchpad: true } })
  const other = files.currentFile
  await files.openFile('/work/ordinary.md', 'Ordinary note')
  const wrapper = mount(App, {
    props: { embedded: true, workspacePath: '/work', workspacePaths: ['/work', '/other'] },
    global: { stubs: { AppHeader: true, AppFooter: true, SettingsDialog: true, NewTabPage: true, InlineAI: true, GitDiffView: true } },
  })
  await flushPromises()
  await wrapper.vm.mimirOpen('/work/ordinary.md')
  const surface = wrapper.findComponent(EditorSurface)
  expect(surface.vm.getContent()).toBe('Ordinary note')
  return { wrapper, files, scratchpad, other, surface, store: useScratchpadStore() }
}

it('restores a closed Scratchpad proposal when the file first opens', async () => {
  const { wrapper, files, scratchpad, store } = await setup()
  files.closeFile(files.openFiles.indexOf(scratchpad))
  await flushPromises()
  const native = invoke.getMockImplementation()
  const proposals = []
  invoke.mockImplementation(async (command, args) => {
    if (command === 'document_file_read') return { path: args.path, content: store.get(args.path).content, openPaths: [] }
    if (command === 'proposal_create') { proposals.push(args.proposal); return args.proposal }
    if (command === 'get_proposals_for_path') return proposals.filter(proposal => proposal.path === args.path)
    return native(command, args)
  })
  window.__TAURI_INTERNALS__ = true
  try {
    await executeToolRequest({ tool: 'editor.propose', input: { path, old_text: 'Scratchpad text', new_text: 'Reviewed draft' } }, { editor: wrapper.vm })
    expect(files.currentFile.path).toBe('/work/ordinary.md')
    expect(files.openFiles.some(file => file.path === path)).toBe(false)
    await wrapper.vm.mimirOpen(path, { source: true })
    await flushPromises()
    const diff = useDiffStore()
    expect(diff.active).toBe(true)
    expect(diff.modifiedContent).toBe('Reviewed draft')
    expect(files.currentFile.content).toBe('Scratchpad text')
    expect(store.get(path).content).toBe('Scratchpad text')
  } finally { delete window.__TAURI_INTERNALS__ }
})

it('shows a hidden Scratchpad review only when its project is selected', async () => {
  const { wrapper, files, scratchpad } = await setup()
  await wrapper.setProps({ workspacePath: '/other' })
  await flushPromises()
  await executeToolRequest({ tool: 'editor.propose', input: { path, old_text: 'Scratchpad text', new_text: 'Reviewed draft' } }, { editor: wrapper.vm })
  expect(files.currentFile.path).toBe(otherPath)
  expect(scratchpad.reviews).toHaveLength(1)
  expect(useDiffStore().active).toBe(false)
  await wrapper.setProps({ workspacePath: '/work' })
  await wrapper.vm.mimirOpen(path)
  await flushPromises()
  expect(useDiffStore().active).toBe(true)
  expect(useDiffStore().modifiedContent).toBe('Reviewed draft')
  expect(scratchpad.content).toBe('Scratchpad text')
})

it('updates a hidden Scratchpad without replacing the destination project document', async () => {
  const { wrapper, scratchpad, other, surface, files } = await setup()
  const switching = wrapper.setProps({ workspacePath: '/other' })
  update('Latest A text', path, true)
  await switching
  await flushPromises()
  expect(files.currentFile).toBe(other)
  expect(scratchpad).toMatchObject({ content: 'Latest A text', dirty: false })
  expect(surface.vm.getContent()).toBe('Other project text')
  undo(surface.vm.getView())
  await nextTick()
  expect(surface.vm.getContent()).not.toContain('Latest A text')
})

it('keeps a refresh separate from the file shown before a tab switch', async () => {
  const { scratchpad, surface, files } = await setup()
  files.setActiveTab(files.openFiles.indexOf(scratchpad))
  update('Latest scratchpad text')
  await nextTick()
  expect(files.currentFile).toBe(scratchpad)
  expect(surface.vm.getContent()).toBe('Latest scratchpad text')
  expect(scratchpad.dirty).toBe(false)
})

it.each([false, true])('retains the Scratchpad view on an external update (background tab: %s)', async background => {
  const { wrapper, scratchpad, surface, store } = await setup()
  update(Array.from({ length: 100 }, (_, index) => `Line ${index + 1}`).join('\n'))
  await wrapper.vm.mimirOpen(path)
  await flushPromises()
  const view = surface.vm.getView()
  view.scrollDOM.scrollTop = 420
  if (background) await wrapper.vm.mimirOpen('/work/ordinary.md')
  const scrollToPos = vi.spyOn(surface.vm.$.exposed, 'scrollToPos')
  update(store.get(path).content + '\nAgent addition', path, true)
  await flushPromises()
  expect(surface.vm.getContent()).toBe(store.get(path).content)
  expect(scratchpad.dirty).toBe(false)
  expect(scrollToPos).not.toHaveBeenCalled()
  expect(view.scrollDOM.scrollTop).toBe(420)
})

it('keeps a refresh during project selection separate from the outgoing CodeMirror document', async () => {
  const { wrapper, scratchpad, other, surface, files } = await setup()
  const stop = watch(() => files.workspaceScope, () => { update('Latest scratchpad text') })
  try {
    await wrapper.setProps({ workspacePath: '/other' })
    expect(files.currentFile).toBe(other)
    expect(scratchpad).toMatchObject({ content: 'Latest scratchpad text', dirty: false })
    expect(surface.vm.getContent()).toBe('Other project text')
  } finally { stop() }
})

it('keeps Undo and Redo separate from ordinary files and other Scratchpads', async () => {
  const { wrapper, scratchpad, surface, files } = await setup()
  await wrapper.vm.mimirOpen(path)
  await wrapper.vm.mimirOpen('/work/ordinary.md')
  files.setActiveTab(files.openFiles.indexOf(scratchpad))
  update('Latest scratchpad text')
  await nextTick()
  const view = surface.vm.getView()
  view.dispatch({ changes: { from: 0, to: view.state.doc.length, insert: 'My new scratchpad text' }, userEvent: 'input.paste' })
  expect(undo(view)).toBe(true)
  expect(surface.vm.getContent()).toBe('Latest scratchpad text')
  expect(redo(view)).toBe(true)
  expect(surface.vm.getContent()).toBe('My new scratchpad text')
  await wrapper.setProps({ workspacePath: '/other' })
  expect(surface.vm.getContent()).toBe('Other project text')
  expect(undo(surface.vm.getView())).toBe(false)
})

it('offers the old instruction clause as a normal diff without changing custom text', async () => {
  const { wrapper, files } = await setup()
  const original = previousInstructions + '\nKeep my custom rule.\n'
  await files.openFile('/work/AGENTS.md', original)
  await flushPromises()
  const button = wrapper.findAll('button').find(button => button.text() === 'Review project Scratchpad update')
  expect(button).toBeTruthy()
  await button.trigger('click')
  await flushPromises()
  expect(files.currentFile.content).toBe(original)
  const diff = useDiffStore()
  expect(diff.active).toBe(true)
  expect(diff.modifiedContent).toContain('MIMIR_SCRATCHPAD_PATH')
  expect(diff.modifiedContent).toContain('Keep my custom rule.')
})

it('makes Restore one undoable edit in the owning document', async () => {
  const { wrapper, surface } = await setup()
  await wrapper.vm.mimirOpen(path)
  await flushPromises()
  wrapper.findComponent({ name: 'ScratchpadBar' }).vm.$emit('replace', 'Restored draft')
  await flushPromises()
  expect(surface.vm.getContent()).toBe('Restored draft')
  expect(undo(surface.vm.getView())).toBe(true)
  expect(surface.vm.getContent()).toBe('Scratchpad text')
})

it('retains unsaved typing and Undo while hidden during an external refresh', async () => {
  const { wrapper, scratchpad, other, surface, files } = await setup()
  await wrapper.vm.mimirOpen(path)
  const view = surface.vm.getView()
  view.dispatch({ changes: { from: 0, insert: 'My edit: ' }, userEvent: 'input.type' })
  expect(scratchpad.content).toBe('My edit: Scratchpad text')
  const switching = wrapper.setProps({ workspacePath: '/other' })
  update('External A text', path, true)
  await switching
  expect(files.currentFile).toBe(other)
  expect(scratchpad).toMatchObject({ content: 'My edit: Scratchpad text', dirty: true })
  await wrapper.setProps({ workspacePath: '/work' })
  await wrapper.vm.mimirOpen(path)
  expect(surface.vm.getContent()).toBe('My edit: Scratchpad text')
  expect(undo(surface.vm.getView())).toBe(true)
  expect(surface.vm.getContent()).toBe('Scratchpad text')
})
