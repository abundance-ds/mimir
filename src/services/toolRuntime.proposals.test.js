import { computed, ref } from 'vue'
import { beforeEach, describe, expect, it, vi } from 'vitest'
import { invoke } from '@tauri-apps/api/core'
import { useFileStore } from '../stores/files.js'
import { useEditorCommandApi } from '../editor/composables/useEditorCommandApi.js'
import { createToolRuntime, executeToolRequest } from './toolRuntime.js'

let files, editor, activateDiff, disk, proposals
const path = '/X/.mimir/scratchpad.md'
const text = 'First draft.\r\nKeep this draft.\r\n'

vi.mock('./fileSystem.js', () => ({
  readFile: vi.fn(async path => disk.get(path)), saveFile: vi.fn(),
  openFileDialog: vi.fn(), saveFileDialog: vi.fn(),
}))

beforeEach(() => {
  files = useFileStore()
  activateDiff = vi.fn()
  disk = new Map([[path, text], ['/Y/note.md', text]])
  proposals = []
  invoke.mockReset().mockImplementation(async (command, args) => {
    if (command === 'read_text_file') return { content: disk.get(args.path) }
    if (command === 'document_file_read') {
      if (!disk.has(args.path)) throw new Error('File not found')
      return { path: args.path, content: disk.get(args.path), openPaths: [] }
    }
    if (command === 'proposal_create') proposals.push(args.proposal)
    return null
  })
  editor = useEditorCommandApi({
    fileManager: files, currentFile: computed(() => files.currentFile),
    openFiles: computed(() => files.openFiles), activeFileIndex: computed(() => files.activeFileIndex),
    editorTabs: computed(() => files.tabList), editorSurfaceRef: ref(null), editorShellRef: ref(null),
    flushEditorContent: vi.fn(), emitNavigate: vi.fn(), restoreEditorFocus: vi.fn(), activateDiff,
  })
})

const request = (input = {}, extra = {}) => ({ tool: 'editor.propose', input: { old_text: 'First draft.', new_text: 'Revised draft.', ...input }, ...extra })
const propose = input => executeToolRequest(request(input), { editor })

async function openPair() {
  await files.openFile(path, text, { workspacePath: '/X', meta: { scratchpad: true } })
  const x = files.currentFile
  await files.openFile('/Y/note.md', text, { workspacePath: '/Y' })
  const y = files.currentFile
  files.setWorkspaceScope('/Y', ['/X', '/Y'])
  return { x, y }
}

describe('Propose with the real document store', () => {
  it('opens Source on the first attempt and on retry with the same document ID', async () => {
    const first = await editor.mimirOpen(path, { source: true, entry: { openBehavior: 'text', scratchpad: true } })
    const id = files.currentFile.id
    expect(first).toMatchObject({ path, content: undefined })
    const second = await editor.mimirOpen(path, { source: true, entry: { openBehavior: 'text', scratchpad: true } })
    expect(second.path).toBe(path)
    expect(files.currentFile.id).toBe(id)
    expect(files.openFiles).toHaveLength(1)
    await expect(propose({ path })).resolves.toMatchObject({ status: 'pending_review' })
    expect(files.currentFile.content).toBe(text)
    expect(activateDiff).toHaveBeenCalledWith(text, 'Revised draft.\r\nKeep this draft.\r\n', expect.anything())
  })

  it('proposes a closed Scratchpad on the first call without opening it or changing projects', async () => {
    await files.openFile('/Y/note.md', text, { workspacePath: '/Y' })
    files.setWorkspaceScope('/Y', ['/X', '/Y'])
    const visible = files.currentFile
    await expect(propose({ path })).resolves.toMatchObject({ status: 'pending_review' })
    expect(proposals).toHaveLength(1)
    expect(proposals[0]).toMatchObject({ path, original: text, modified: 'Revised draft.\r\nKeep this draft.\r\n' })
    expect(files.currentFile).toBe(visible)
    expect(files.workspaceScope).toBe('/Y')
    expect(files.openFiles).toHaveLength(1)
    expect(disk.get(path)).toBe(text)
    expect(activateDiff).not.toHaveBeenCalled()
  })

  it('uses a hidden dirty buffer and leaves both documents unchanged until review', async () => {
    const { x, y } = await openPair()
    files.updateContent('Unsaved.\r\n' + text, x)
    await propose({ path })
    expect(proposals[0]).toMatchObject({ path, original: x.content, modified: 'Unsaved.\r\nRevised draft.\r\nKeep this draft.\r\n' })
    expect(x.content).toBe('Unsaved.\r\n' + text)
    expect(x.reviews).toHaveLength(1)
    expect(y.reviews).toBeFalsy()
    expect(files.currentFile).toBe(y)
    expect(activateDiff).not.toHaveBeenCalled()
    expect(disk.get(path)).toBe(text)
  })

  it('binds the implicit document before a project switch', async () => {
    const { x, y } = await openPair()
    files.setWorkspaceScope('/X', ['/X', '/Y'])
    const pending = executeToolRequest(request({}, { context: { activityId: 'agent-X' } }), {
      editor, getActivity: () => ({ workspacePath: '/X' }),
    })
    files.setWorkspaceScope('/Y', ['/X', '/Y'])
    await pending
    expect(proposals[0].path).toBe(path)
    expect(x.reviews).toHaveLength(1)
    expect(files.currentFile).toBe(y)
    expect(activateDiff).not.toHaveBeenCalled()
  })

  it('resolves relative paths against the caller project', async () => {
    const { y } = await openPair()
    await executeToolRequest(request({ path: '.mimir/scratchpad.md' }, { context: { activityId: 'agent-X' } }), {
      editor, getActivity: () => ({ workspacePath: '/X' }), getWorkspacePath: () => '/Y',
    })
    expect(proposals[0].path).toBe(path)
    expect(files.currentFile).toBe(y)
  })

  it.each(['edit', 'rename', 'close'])('fails if the captured buffer changes before registration: %s', async change => {
    const { x, y } = await openPair()
    const pending = propose({ path })
    if (change === 'edit') files.updateContent('Changed by the user.', x)
    else if (change === 'rename') x.path = '/X/renamed.md'
    else files.closeFile(files.openFiles.indexOf(x))
    await expect(pending).rejects.toThrow('conflict')
    expect(proposals).toEqual([])
    expect(files.currentFile).toBe(y)
    expect(y.reviews).toBeFalsy()
  })

  it('fails if a closed file changes while its proposal is prepared', async () => {
    let reads = 0
    invoke.mockImplementation(async (command, args) => {
      if (command === 'document_file_read') return { path: args.path, content: ++reads === 1 ? text : 'Changed on disk.', openPaths: [] }
      if (command === 'proposal_create') proposals.push(args.proposal)
    })
    await expect(propose({ path })).rejects.toThrow('conflict')
    expect(proposals).toEqual([])
  })

  it('does not move an implicit proposal to a new tab during registration', async () => {
    await files.openFile('/X/a.md', text)
    const x = files.currentFile
    invoke.mockImplementation(async (command, args) => {
      if (command === 'proposal_create') {
        proposals.push(args.proposal)
        await files.openFile('/Y/note.md', text)
      }
    })
    await propose()
    expect(x.reviews).toHaveLength(1)
    expect(files.currentFile.path).toBe('/Y/note.md')
    expect(files.currentFile.reviews).toBeFalsy()
    expect(activateDiff).not.toHaveBeenCalled()
  })

  it.each([
    [{ path, old_text: 'Missing passage' }, 'Text not found'],
    [{ path, old_text: 'draft.' }, '2 locations'],
    [{ path: '/missing.md' }, 'File not found'],
    [{}, 'no longer open'],
  ])('returns failures through the tool error channel', async (input, message) => {
    const runtime = createToolRuntime({ editor })
    await runtime.handle({ id: 'call-1', ...request(input) })
    expect(invoke).toHaveBeenCalledWith('tool_relay_response', {
      response: expect.objectContaining({ id: 'call-1', result: null,
        error: expect.objectContaining({ code: 'handler', message: expect.stringContaining(message) }),
      }),
    })
    expect(proposals).toEqual([])
  })

  it('does not register a cancelled proposal', async () => {
    const { y } = await openPair()
    const controller = new AbortController()
    const pending = executeToolRequest(request({ path }), { editor, signal: controller.signal })
    controller.abort()
    await expect(pending).rejects.toMatchObject({ code: 'cancelled' })
    expect(proposals).toEqual([])
    expect(files.currentFile).toBe(y)
  })

  it.each([false, true])('settles the captured Graph draft before proposing (save fails: %s)', async fail => {
    const graphPath = '/X/graph/note.md'
    const document = (body, sourceRevision) => ({ content: `---\nkind: note\ntitle: Note\n---\n${body}`, sourceRevision, bodyFrom: 32,
      node: { id: 'note', kind: 'note', title: 'Note', summary: '', body, tags: [], relations: [], properties: {},
        provenance: { sourcePath: graphPath, sourceRevision, scopeId: 'project:X' } },
    })
    let saved = document('Saved body', 'r0')
    const native = invoke.getMockImplementation()
    invoke.mockImplementation(async (command, args) => {
      if (command === 'graph_source') return structuredClone(saved)
      if (command === 'graph_update') {
        if (fail) throw new Error('Graph source changed')
        saved = document(args.patch.body, 'r1')
        return structuredClone(saved.node)
      }
      return native(command, args)
    })
    await files.openFile(graphPath, saved.content, { kind: 'graph', graphDocument: saved, workspacePath: '/X' })
    const graph = files.currentFile
    graph.graph.draft.body = 'Current draft'
    graph.dirty = true
    graph.graph.version++
    await files.openFile('/Y/note.md', text, { workspacePath: '/Y' })
    files.setWorkspaceScope('/Y', ['/X', '/Y'])
    const visible = files.currentFile
    const pending = propose({ path: graphPath, old_text: 'Current draft', new_text: 'Reviewed body' })
    if (fail) {
      await expect(pending).rejects.toThrow('Graph source changed')
      expect(proposals).toEqual([])
      expect(graph.kind).toBe('graph')
      expect(graph.graph.draft.body).toBe('Current draft')
    } else {
      await expect(pending).resolves.toMatchObject({ status: 'pending_review' })
      expect(proposals[0]).toMatchObject({ path: graphPath, original: saved.content })
      expect(proposals[0].modified).toContain('Reviewed body')
      expect(graph.kind).toBe('text')
    }
    expect(files.currentFile).toBe(visible)
    expect(activateDiff).not.toHaveBeenCalled()
  })
})
