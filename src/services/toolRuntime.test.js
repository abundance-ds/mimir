import { beforeEach, describe, expect, it, vi } from 'vitest'

const { invoke, listeners, createMimirTools } = vi.hoisted(() => ({
  invoke: vi.fn(),
  listeners: new Map(),
  createMimirTools: vi.fn(),
}))

vi.mock('@tauri-apps/api/core', () => ({ invoke }))
vi.mock('@tauri-apps/api/event', () => ({
  listen: vi.fn(async (event, callback) => {
    listeners.set(event, callback)
    return () => listeners.delete(event)
  }),
}))
vi.mock('./ai/tools/index.js', () => ({
  createMimirTools,
}))

import {
  createToolRuntime,
  executeToolRequest,
  normalizeToolError,
} from './toolRuntime.js'

describe('canonical renderer tool runtime', () => {
  beforeEach(() => {
    invoke.mockReset()
    listeners.clear()
    createMimirTools.mockReset()
    createMimirTools.mockImplementation(() => ({
      read: { execute: vi.fn(async input => ({ read: input.target })) },
    }))
  })

  it('installs request and cancellation listeners before starting MCP', async () => {
    invoke.mockImplementation(async command => {
      if (command === 'tool_server_start') {
        expect(listeners.has('mimir://tool-relay-request')).toBe(true)
        expect(listeners.has('mimir://tool-relay-cancel')).toBe(true)
      }
    })
    const runtime = createToolRuntime()
    await runtime.start()
    expect(runtime.started).toBe(true)
  })

  it('keeps relay listeners installed until the native MCP server stops', async () => {
    let startedClientId
    invoke.mockImplementation(async command => {
      if (command === 'tool_server_start') {
        startedClientId = invoke.mock.calls.at(-1)[1].clientId
      }
      if (command === 'tool_server_stop') {
        expect(listeners.has('mimir://tool-relay-request')).toBe(true)
        expect(listeners.has('mimir://tool-relay-cancel')).toBe(true)
        expect(invoke.mock.calls.at(-1)[1].clientId).toBe(startedClientId)
      }
    })
    const runtime = createToolRuntime()
    await runtime.start()
    await runtime.stop()

    expect(runtime.started).toBe(false)
    expect(listeners.has('mimir://tool-relay-request')).toBe(false)
    expect(listeners.has('mimir://tool-relay-cancel')).toBe(false)
  })

  it('routes editor calls without replacing or hiding dirty editor state', async () => {
    const editor = {
      mimirActive: vi.fn(() => ({ path: '/work/a.md', dirty: true, content: 'draft' })),
    }
    const result = await executeToolRequest({
      tool: 'editor.content',
      input: {},
    }, { editor })
    expect(result).toEqual({ path: '/work/a.md', dirty: true, content: 'draft' })
    expect(editor.mimirActive).toHaveBeenCalledWith({ includeContent: true })
  })

  it('returns the composed lean editor state in one call', async () => {
    const state = {
      active: { path: '/work/a.md', dirty: true },
      tabs: [{ path: '/work/a.md', active: true }],
      selection: { from: 2, to: 7, text: 'draft' },
      visibleRange: { fromLine: 1, toLine: 20 },
      comments: { total: 2, unresolved: 1, resolved: 1 },
    }
    const editor = {
      mimirState: vi.fn(() => state),
    }
    const getToday = vi.fn(async () => ({
      artifactType: 'today',
      date: '2026-07-25',
      mediaType: 'text/markdown',
      content: 'Ship the focused review flow',
      updatedAt: '2026-07-25T10:00:00.000Z',
      live: true,
    }))

    await expect(executeToolRequest({
      tool: 'editor.state',
      input: { include_content: true },
    }, { editor, getToday })).resolves.toEqual({
      ...state,
      scratchpad: null,
      today: {
        artifactType: 'today',
        date: '2026-07-25',
        mediaType: 'text/markdown',
        content: 'Ship the focused review flow',
        updatedAt: '2026-07-25T10:00:00.000Z',
        live: true,
      },
    })
    expect(editor.mimirState).toHaveBeenCalledWith({ includeContent: true })
    expect(getToday).toHaveBeenCalledTimes(1)
  })

  it('uses the caller Activity workspace for relative document targets while another workspace is visible', async () => {
    const editor = {
      mimirDocumentState: vi.fn(async target => ({ path: target, revision: 'r1' })),
      mimirDocumentComments: vi.fn(async target => ({ path: target, comments: [] })),
      mimirDocumentComment: vi.fn(async (_action, input) => ({ path: input.target, saved: false })),
    }
    const options = { editor, getWorkspacePath: () => '/Y', getActivity: id => id === 'agent-X' ? { workspacePath: '/X' } : null }
    const context = { cwd: '/custom-cwd', metadata: { activityId: 'agent-X' } }
    await expect(executeToolRequest({ tool: 'editor.state', input: { target: 'note.md', include_content: true }, context }, options))
      .resolves.toEqual({ document: { path: '/X/note.md', revision: 'r1' } })
    await executeToolRequest({ tool: 'comments.add', input: { target: '/X/note.md', anchor_text: 'Text', text: 'Comment', expected_revision: 'r1' }, context }, options)
    expect(editor.mimirDocumentComment).toHaveBeenCalledWith('add', expect.objectContaining({ target: '/X/note.md', expected_revision: 'r1' }), undefined)
    await executeToolRequest({ tool: 'editor.comments', input: { target: 'note.md' }, context }, options)
    expect(editor.mimirDocumentComments).toHaveBeenCalledWith('/X/note.md', undefined)
    await executeToolRequest({ tool: 'comments.resolve', input: { target: 'note.md', comment_id: 'c1' }, context }, options)
    expect(editor.mimirDocumentComment).toHaveBeenLastCalledWith('resolve', { target: '/X/note.md', comment_id: 'c1' }, undefined)
  })

  it('binds Scratchpad state to the caller and rejects implicit cross-project reads and writes', async () => {
    const context = { metadata: { activityId: 'agent-A' }, cwd: '/other-cwd' }
    const active = { path: '/B/.mimir/scratchpad.md', scratchpad: true }
    const editor = { mimirActive: vi.fn(() => active), mimirState: vi.fn(() => ({ active })),
      mimirDocumentState: vi.fn(async target => ({ path: target, content: 'Requested text' })), mimirDocumentComment: vi.fn() }
    const options = { editor, getWorkspacePath: () => '/B', getActivity: () => ({ workspacePath: '/A', launch: { env: { MIMIR_SCRATCHPAD_PATH: '/A/.mimir/scratchpad.md' } } }) }
    for (const tool of ['editor.state', 'editor.propose', 'comments.resolve']) {
      await expect(executeToolRequest({ tool, input: { target: '@editor' }, context }, options)).rejects.toThrow('another project')
    }
    const masked = await executeToolRequest({ tool: 'editor.state', input: { include_content: true }, context }, {
      ...options, getToday: async () => ({ content: 'Daily plan' }),
    })
    expect(masked).toMatchObject({ active: null, view: null, selection: null, today: { content: 'Daily plan' }, scratchpad: { path: '/A/.mimir/scratchpad.md' } })
    expect(editor.mimirState).not.toHaveBeenCalled()
    expect(editor.mimirDocumentComment).not.toHaveBeenCalled()
    await expect(executeToolRequest({ tool: 'editor.state', input: { target: active.path, include_content: true }, context }, options))
      .resolves.toEqual({ document: { path: active.path, content: 'Requested text' } })
    active.path = '/A/.mimir/scratchpad.md'
    const result = await executeToolRequest({ tool: 'editor.state', context }, options)
    expect(result.scratchpad).toEqual({ path: active.path, workspace: '/A' })
  })

  it('does not give a global Activity the visible project Scratchpad', async () => {
    const editor = { mimirState: vi.fn(() => ({ active: null })) }
    const result = await executeToolRequest({ tool: 'editor.state', context: { activityId: 'global', cwd: '/A' } }, {
      editor, getWorkspacePath: () => '/A', getActivity: () => ({ workspacePath: '/A', source: { workspaceScope: 'global' } }),
    })
    expect(result.scratchpad).toBeNull()
  })

  it('uses an external caller directory and refuses relative traversal', async () => {
    const editor = { mimirDocumentState: vi.fn(async path => ({ path })) }
    const options = { editor, getWorkspacePath: () => '/Y' }
    await expect(executeToolRequest({ tool: 'editor.state', input: { target: 'note.md' }, context: { cwd: '/X' } }, options))
      .resolves.toEqual({ document: { path: '/X/note.md' } })
    await expect(executeToolRequest({ tool: 'editor.state', input: { target: '../Y/note.md' }, context: { cwd: '/X' } }, options))
      .rejects.toThrow('caller workspace')
  })

  it('retains state inspection for non-text previews', async () => {
    const state = { active: { path: '/work/report.pdf', kind: 'pdf' }, tabs: [] }
    const editor = { mimirState: vi.fn(() => state), mimirDocumentState: vi.fn() }
    expect(await executeToolRequest({ tool: 'editor.state' }, { editor })).toEqual({ ...state, today: null, scratchpad: null })
    expect(editor.mimirDocumentState).not.toHaveBeenCalled()
  })

  it('routes Today append without an Editor or an app launch', async () => {
    const receipt = { date: '2026-09-06', updatedAt: '2026-09-06T10:00:00Z', contextBefore: 'Draft', appended: '\n\n- [ ] test' }
    const appendToday = vi.fn().mockResolvedValue(receipt)
    const signal = new AbortController().signal
    await expect(executeToolRequest({ tool: 'today.append', input: { text: '- [ ] test' } }, {
      appendToday, signal,
    })).resolves.toEqual(receipt)
    expect(appendToday).toHaveBeenCalledWith('- [ ] test', { signal })
    expect(invoke).not.toHaveBeenCalled()
  })

  it('routes resolve, reopen, and delete through the active editor comment model', async () => {
    const editor = {
      mimirDocumentComment: vi.fn(async (action, input) => ({ comment_id: input.comment_id, status: action === 'resolve' ? 'resolved' : action === 'delete' ? 'deleted' : 'active' })),
    }

    await expect(executeToolRequest({
      tool: 'comments.resolve',
      input: { comment_id: 'c1' },
    }, { editor })).resolves.toEqual({ comment_id: 'c1', status: 'resolved' })
    await expect(executeToolRequest({
      tool: 'comments.reopen',
      input: { comment_id: 'c1' },
    }, { editor })).resolves.toEqual({ comment_id: 'c1', status: 'active' })
    await expect(executeToolRequest({
      tool: 'comments.delete',
      input: { comment_id: 'c1' },
    }, { editor })).resolves.toEqual({ comment_id: 'c1', status: 'deleted' })

    expect(editor.mimirDocumentComment.mock.calls).toEqual([
      ['resolve', { comment_id: 'c1', target: '@editor' }, undefined],
      ['reopen', { comment_id: 'c1', target: '@editor' }, undefined],
      ['delete', { comment_id: 'c1', target: '@editor' }, undefined],
    ])
  })

  it('routes native activity, app, and routine domains through one request shape', async () => {
    const listActivities = vi.fn(async () => ['activity'])
    const listApps = vi.fn(async () => ['app'])
    const runRoutine = vi.fn(async id => ({ id }))
    expect(await executeToolRequest({ tool: 'activities.list' }, { listActivities }))
      .toEqual(['activity'])
    expect(await executeToolRequest({ tool: 'apps.list' }, { listApps }))
      .toEqual(['app'])
    expect(await executeToolRequest(
      { tool: 'routines.run', input: { routine_id: 'review' } },
      { runRoutine },
    )).toEqual({ id: 'review' })
  })

  it('passes agent follow intent to native validation before launch', async () => {
    invoke.mockResolvedValue({ activity: { id: 'agent:review:1' } })

    await executeToolRequest({
      tool: 'agents.run',
      input: {
        name: 'review',
        workspace: '/work',
        args: ['--exact value'],
        preset: 'codex',
        interactive: false,
        follow: true,
      },
    })

    expect(invoke).toHaveBeenCalledWith('agent_run', {
      request: {
        name: 'review',
        workspace: '/work',
        args: ['--exact value'],
        preset: 'codex',
        interactive: false,
        follow: true,
      },
    })
  })

  it('exposes local app definition operations through the canonical MCP runtime', async () => {
    const reloadApps = vi.fn(async () => ({ apps: ['notes'] }))
    const createApp = vi.fn(async input => ({ created: input.id }))
    const duplicateApp = vi.fn(async (id, input) => ({ from: id, to: input.id }))
    const updateApp = vi.fn(async (id, title) => ({ id, title }))
    const trashApp = vi.fn(async id => ({ trashed: id }))
    const options = { reloadApps, createApp, duplicateApp, updateApp, trashApp }

    await expect(executeToolRequest({ tool: 'apps.reload', input: {} }, options))
      .resolves.toEqual({ apps: ['notes'] })
    await expect(executeToolRequest({
      tool: 'apps.create',
      input: { id: 'notes', title: 'Notes', description: 'A note.' },
    }, options)).resolves.toEqual({ created: 'notes' })
    await expect(executeToolRequest({
      tool: 'apps.duplicate',
      input: { app_id: 'notes', new_id: 'notes-copy', title: 'Notes Copy' },
    }, options)).resolves.toEqual({ from: 'notes', to: 'notes-copy' })
    await expect(executeToolRequest({
      tool: 'apps.update',
      input: { app_id: 'notes', title: 'Field Notes' },
    }, options)).resolves.toEqual({ id: 'notes', title: 'Field Notes' })
    await expect(executeToolRequest({
      tool: 'apps.trash',
      input: { app_id: 'notes-copy' },
    }, options)).resolves.toEqual({ trashed: 'notes-copy' })
  })

  it('routes source-aware routine definition mutations through the native runtime', async () => {
    invoke.mockResolvedValue({ revision: 9, routines: [] })
    const definition = {
      id: 'review',
      title: 'Review',
      schedule: '0 9 * * 1-5',
      timezone: 'Europe/Berlin',
      preset: 'codex',
      prompt: 'Review the tree.',
    }

    await executeToolRequest({ tool: 'routines.create', input: { definition } })
    await executeToolRequest({
      tool: 'routines.update',
      input: {
        routine_id: 'review',
        expected_revision: 'sha-1',
        definition: { ...definition, title: 'Sharper review' },
      },
    })
    await executeToolRequest({
      tool: 'routines.duplicate',
      input: {
        routine_id: 'review',
        expected_revision: 'sha-2',
        new_id: 'review-copy',
      },
    })
    await executeToolRequest({
      tool: 'routines.trash',
      input: { routine_id: 'review-copy', expected_revision: 'sha-3' },
    })

    expect(invoke).toHaveBeenNthCalledWith(1, 'routine_create', {
      definition: {
        ...definition,
        enabled: true,
        overlap: 'skip',
        missed: 'run-once',
        workspace: null,
        interactive: false,
      },
    })
    expect(invoke).toHaveBeenNthCalledWith(2, 'routine_update', {
      routineId: 'review',
      expectedRevision: 'sha-1',
      definition: expect.objectContaining({ id: 'review', title: 'Sharper review' }),
    })
    expect(invoke).toHaveBeenNthCalledWith(3, 'routine_duplicate', {
      routineId: 'review',
      expectedRevision: 'sha-2',
      newId: 'review-copy',
      title: null,
    })
    expect(invoke).toHaveBeenNthCalledWith(4, 'routine_trash', {
      routineId: 'review-copy',
      expectedRevision: 'sha-3',
    })

    await expect(executeToolRequest({
      tool: 'routines.update',
      input: {
        routine_id: 'review',
        expected_revision: 'sha-4',
        definition: { ...definition, id: 'different-id' },
      },
    })).rejects.toMatchObject({
      code: 'invalid_input',
      message: expect.stringContaining('must match'),
    })
    expect(invoke).toHaveBeenCalledTimes(4)
  })

  it('routes workspace-safe Files manager operations and preserves structured path errors', async () => {
    invoke
      .mockResolvedValueOnce([{ relativePath: 'docs', isDirectory: true }])
      .mockResolvedValueOnce({ relativePath: 'notes', isDirectory: true })
      .mockResolvedValueOnce({ relativePath: 'renamed.md' })
      .mockResolvedValueOnce({ relativePath: 'renamed copy.md' })
      .mockResolvedValueOnce(['renamed copy.md'])

    await expect(executeToolRequest({
      tool: 'files.browse',
      input: { directory: 'docs' },
    })).resolves.toEqual({
      directory: 'docs',
      entries: [{ relativePath: 'docs', isDirectory: true }],
    })
    await expect(executeToolRequest({
      tool: 'files.create_folder',
      input: { path: 'notes' },
    })).resolves.toEqual({ entry: { relativePath: 'notes', isDirectory: true } })
    await executeToolRequest({
      tool: 'files.rename',
      input: { path: 'draft.md', new_name: 'renamed.md' },
    })
    await executeToolRequest({
      tool: 'files.duplicate',
      input: { path: 'renamed.md' },
    })
    await expect(executeToolRequest({
      tool: 'files.trash',
      input: { paths: ['renamed copy.md'] },
    })).resolves.toEqual({ trashedPaths: ['renamed copy.md'] })

    expect(invoke.mock.calls).toEqual([
      ['workspace_file_list_directory', { directory: 'docs' }],
      ['workspace_file_create', { relativePath: 'notes', directory: true }],
      ['workspace_file_rename', { path: 'draft.md', newName: 'renamed.md' }],
      ['workspace_file_duplicate', { path: 'renamed.md' }],
      ['workspace_file_trash', { paths: ['renamed copy.md'] }],
    ])

    invoke.mockRejectedValueOnce('The path must stay inside the open workspace.')
    await expect(executeToolRequest({
      tool: 'files.rename',
      input: { path: '../escape.md', new_name: 'oops.md' },
    })).rejects.toMatchObject({
      code: 'invalid_input',
      message: expect.stringContaining('inside the open workspace'),
    })
  })

  it('reconciles open editor state around agent renames and trashes', async () => {
    invoke
      .mockResolvedValueOnce({ path: '/w/docs/renamed.md', relativePath: 'docs/renamed.md' })
      .mockResolvedValueOnce(['docs/renamed.md'])
    const calls = []
    const options = {
      getWorkspacePath: () => '/w',
      awaitWorkspaceWrites: async paths => calls.push(['await', paths]),
      moveWorkspacePath: (from, to) => calls.push(['move', from, to]),
      reconcileWorkspaceTrash: paths => calls.push(['trash', paths]),
    }

    await executeToolRequest({
      tool: 'files.rename',
      input: { path: 'docs/draft.md', new_name: 'renamed.md' },
    }, options)
    await executeToolRequest({
      tool: 'files.trash',
      input: { paths: ['docs/renamed.md'] },
    }, options)

    // Pending writes settle before each mutation; tabs repoint or release
    // after, using absolute paths even though the agent named relative ones.
    expect(calls).toEqual([
      ['await', ['/w/docs/draft.md']],
      ['move', '/w/docs/draft.md', '/w/docs/renamed.md'],
      ['await', ['/w/docs/renamed.md']],
      ['trash', ['/w/docs/renamed.md']],
    ])
  })

  it('exposes the complete durable Activity lifecycle', async () => {
    const stopActivity = vi.fn(async id => ({ id, status: 'stopping' }))
    const renameActivity = vi.fn(async (id, title) => ({ id, title }))
    const archiveActivity = vi.fn(async (id, archived) => ({ id, archived }))
    const clearActivity = vi.fn(async id => ({ id, status: 'cleared' }))
    const options = {
      stopActivity,
      renameActivity,
      archiveActivity,
      clearActivity,
    }

    await expect(executeToolRequest({
      tool: 'activities.stop',
      input: { activity_id: 'agent:one' },
    }, options)).resolves.toEqual({ id: 'agent:one', status: 'stopping' })
    await expect(executeToolRequest({
      tool: 'activities.rename',
      input: { activity_id: 'agent:one', title: 'Review' },
    }, options)).resolves.toEqual({ id: 'agent:one', title: 'Review' })
    await expect(executeToolRequest({
      tool: 'activities.archive',
      input: { activity_id: 'agent:one', archived: true },
    }, options)).resolves.toEqual({ id: 'agent:one', archived: true })
    await expect(executeToolRequest({
      tool: 'activities.clear',
      input: { activity_id: 'agent:one' },
    }, options)).resolves.toEqual({ id: 'agent:one', status: 'cleared' })
  })

  it('executes catalogued workspace tools under their canonical names', async () => {
    const result = await executeToolRequest({
      tool: 'files.read',
      input: { target: 'README.md' },
      context: { cwd: '/work' },
    })
    expect(result).toEqual({ read: 'README.md' })
  })

  it.each(['editor.propose', 'files.edit'])('routes %s through the document owner and registers before showing review', async tool => {
    const editor = {
      mimirActive: vi.fn(() => ({ path: '/visible/other.md' })),
      mimirOpen: vi.fn(),
      mimirDocumentPropose: vi.fn(async (input, publish) => {
        expect(input).toMatchObject({ target: tool === 'editor.propose' ? '/caller/note.md' : '@editor', old_text: 'old', new_text: 'new' })
        await publish({ id: 'proposal-1', path: '/caller/note.md', status: 'pending' })
        return { proposalId: 'proposal-1', status: 'pending_review' }
      }),
      mimirReviewProposal: vi.fn(async () => {
        expect(invoke).toHaveBeenCalledWith('proposal_create', { proposal: expect.objectContaining({ path: '/caller/note.md', sessionId: 'agent-1' }) })
      }),
    }
    const result = await executeToolRequest({ tool,
      input: { ...(tool === 'editor.propose' ? { path: 'note.md' } : { target: '@editor' }), old_text: 'old', new_text: 'new' },
      context: { activityId: 'agent-1' },
    }, { editor, getActivity: () => ({ workspacePath: '/caller' }), getWorkspacePath: () => '/visible' })
    expect(result).toEqual({ proposalId: 'proposal-1', status: 'pending_review' })
    expect(editor.mimirReviewProposal).toHaveBeenCalledWith(expect.objectContaining({ absolutePath: '/caller/note.md', threadId: 'agent-1' }))
    expect(editor.mimirOpen).not.toHaveBeenCalled()
    expect(createMimirTools).not.toHaveBeenCalled()
  })

  it('does not show a review if native registration fails', async () => {
    const editor = { mimirDocumentPropose: (_input, publish) => publish({ id: 'p1', status: 'pending', path: '/a.md' }), mimirReviewProposal: vi.fn() }
    invoke.mockRejectedValueOnce(new Error('Registration failed'))
    await expect(executeToolRequest({ tool: 'editor.propose', input: { path: '/a.md' } }, { editor })).rejects.toThrow('Registration failed')
    expect(editor.mimirReviewProposal).not.toHaveBeenCalled()
  })

  it('keeps a registered proposal successful if its UI cannot open yet', async () => {
    const warn = vi.spyOn(console, 'warn').mockImplementation(() => {})
    try {
      const editor = { mimirDocumentPropose: (_input, publish) => publish({ id: 'p1', status: 'pending', path: '/a.md' }),
        mimirReviewProposal: vi.fn(async () => { throw new Error('Surface not ready') }) }
      await expect(executeToolRequest({ tool: 'editor.propose', input: { path: '/a.md' } }, { editor })).resolves.toMatchObject({ id: 'p1' })
      expect(warn).toHaveBeenCalled()
    } finally { warn.mockRestore() }
  })

  it('returns structured errors and cancels pending calls without replying late', async () => {
    expect(normalizeToolError(Object.assign(new Error('missing'), { code: 'not_found' })))
      .toEqual({ code: 'not_found', message: 'missing', data: undefined })

    let resolve
    const runtime = createToolRuntime({
      listActivities: () => new Promise(done => { resolve = done }),
    })
    await runtime.start()
    invoke.mockClear()
    const pending = runtime.handle({ id: 'call-1', tool: 'activities.list' })
    await Promise.resolve()
    listeners.get('mimir://tool-relay-cancel')?.({ payload: { id: 'call-1' } })
    resolve(['late'])
    await pending
    expect(invoke).not.toHaveBeenCalledWith('tool_relay_response', expect.anything())
  })

  it('rejects setting values that would corrupt the live editor configuration', async () => {
    const settings = {
      editorFontSize: 16,
      editorWordWrap: true,
      set: vi.fn(),
      save: vi.fn(),
    }

    await expect(executeToolRequest({
      tool: 'settings.update',
      input: { values: { editorFontSize: 'huge' } },
    }, { settings })).rejects.toMatchObject({
      code: 'invalid_input',
      message: expect.stringContaining('incompatible value type'),
    })
    expect(settings.set).not.toHaveBeenCalled()
  })
})
