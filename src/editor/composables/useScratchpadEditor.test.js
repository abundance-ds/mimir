import { computed, nextTick } from 'vue'
import { flushPromises } from '@vue/test-utils'
import { describe, it, expect, vi } from 'vitest'
import { useFileStore } from '../../stores/files.js'
import { useScratchpadStore } from '../../stores/scratchpad.js'
import { useScratchpadEditor } from './useScratchpadEditor.js'

const path = '/project/.mimir/scratchpad.md'
const other = '/other/.mimir/scratchpad.md'
async function setup() {
  const store = useScratchpadStore()
  function update(content, target = path, external = false) {
    const history = [...(store.get(target).history || []), { time: store.get(target).history.length + 1, content }]
    store.apply({ path: target, content, history }, { external })
  }
  update('First')
  const fileManager = useFileStore()
  await fileManager.openFile(path, 'First', { meta: { scratchpad: true } })
  fileManager.setWorkspaceScope('/project', ['/project', '/other'])
  const currentFile = computed(() => fileManager.currentFile)
  const save = vi.fn(async ({ file }) => { await store.save(file.path, file.content, file.scratchpadBase); file.dirty = false; return true })
  store.refresh = vi.fn(async target => store.get(target))
  store.save = vi.fn(async (target, content, expected) => {
    if (expected !== store.get(target).content) throw Error('Conflict')
    update(content, target)
  })
  const options = { fileManager, currentFile, flush: vi.fn(), sync: vi.fn(),
    open: vi.fn(async target => fileManager.openFile(target, store.get(target).content, { meta: { scratchpad: true } })), save,
    ownsFocus: vi.fn(() => false), reviewing: vi.fn(() => false), reveal: vi.fn(), reportError: vi.fn() }
  const editor = useScratchpadEditor(options)
  return { store, fileManager, options, editor, update }
}

describe('project Scratchpad editor', () => {
  it('reveals a current-project external save without taking focus', async () => {
    const { fileManager, options, editor, update } = await setup()
    update('Agent text', path, true)
    await flushPromises()
    expect(fileManager.currentFile.content).toBe('Agent text')
    expect(options.open).toHaveBeenCalledWith(path, { focus: false, preservePosition: true })
    expect(options.reveal).toHaveBeenCalledWith({ focus: false })
    editor.dispose()
  })

  it('keeps both conflict texts when Use latest is chosen', async () => {
    const { fileManager, editor, store, update } = await setup()
    fileManager.updateContent('Human text')
    update('Agent text')
    await nextTick()
    expect(editor.conflict.value).toBe(true)
    await editor.replace('Agent text', { useLatest: true })
    expect(store.get(path).history.map(s => s.content)).toEqual(['First', 'Agent text', 'Human text', 'Agent text'])
    expect(fileManager.currentFile).toMatchObject({ content: 'Agent text', dirty: false })
    editor.dispose()
  })

  it('lets a recovered draft with an unknown baseline keep either version without losing text', async () => {
    const { fileManager, editor, store } = await setup()
    fileManager.updateContent('Recovered draft')
    fileManager.currentFile.scratchpadBase = null
    expect(editor.conflict.value).toBe(true)
    await editor.replace(store.get(path).content, { useLatest: true })
    expect(store.get(path).history.map(s => s.content)).toEqual(['First', 'Recovered draft', 'First'])
    expect(fileManager.currentFile).toMatchObject({ content: 'First', dirty: false, scratchpadBase: 'First' })
    expect(editor.conflict.value).toBe(false)
    editor.dispose()
  })

  it('retains history selection per project and never opens another project on an update', async () => {
    const { fileManager, editor, store, options, update } = await setup()
    await editor.browse(store.get(path).history[0])
    update('B', other)
    await fileManager.openFile(other, 'B', { meta: { scratchpad: true } })
    fileManager.setWorkspaceScope('/other', ['/project', '/other'])
    update('Later A', path, true)
    await flushPromises()
    expect(fileManager.currentFile.path).toBe(other)
    expect(editor.selected.value).toBeNull()
    expect(editor.pending.value).toBe(false)
    expect(options.open).not.toHaveBeenCalled()
    fileManager.setWorkspaceScope('/project', ['/project', '/other'])
    expect(editor.selected.value.content).toBe('First')
    expect(fileManager.currentFile.content).toBe('Later A')
    editor.dispose()
  })

  it('does not replace another focused document', async () => {
    const { fileManager, options, editor, update } = await setup()
    await fileManager.openFile('/project/email.md', 'Writing')
    options.ownsFocus.mockReturnValue(true)
    update('New draft', path, true)
    await flushPromises()
    expect(options.open).not.toHaveBeenCalled()
    expect(editor.pending.value).toBe(true)
    editor.dispose()
  })

  it('saves unfinished typing before Clear and hides the document on project switch', async () => {
    const { fileManager, editor, store } = await setup()
    fileManager.updateContent('Unfinished text')
    await editor.replace('')
    expect(store.get(path).history.map(s => s.content)).toEqual(['First', 'Unfinished text', ''])
    fileManager.setWorkspaceScope('/other', ['/project', '/other'])
    expect(fileManager.visibleOpenFiles.some(file => file.path === path)).toBe(false)
    editor.dispose()
  })

  it('drops a delayed reveal after a project switch', async () => {
    const { fileManager, editor, store, options } = await setup()
    let finish
    store.refresh.mockImplementationOnce(() => new Promise(resolve => { finish = resolve }))
    const opening = editor.show({ path })
    fileManager.setWorkspaceScope('/other', ['/project', '/other'])
    finish()
    await opening
    expect(options.open).not.toHaveBeenCalled()
    expect(options.reveal).not.toHaveBeenCalled()
    editor.dispose()
  })

  it('retains typing while Restore writes and keeps its target during a switch', async () => {
    const { fileManager, editor, store, update } = await setup()
    const original = fileManager.currentFile
    let finish
    store.save.mockImplementationOnce((target, content) => new Promise(resolve => { finish = () => { update(content, target); resolve() } }))
    const restoring = editor.replace('Restored text')
    fileManager.updateContent('Typing during restore')
    update('B', other)
    await fileManager.openFile(other, 'B', { meta: { scratchpad: true } })
    fileManager.setWorkspaceScope('/other', ['/project', '/other'])
    finish()
    await restoring
    expect(original).toMatchObject({ content: 'Typing during restore', dirty: true, scratchpadBase: 'Restored text', savedContent: 'Restored text' })
    expect(store.get(path).content).toBe('Restored text')
    expect(fileManager.currentFile.content).toBe('B')
    editor.dispose()
  })
})
