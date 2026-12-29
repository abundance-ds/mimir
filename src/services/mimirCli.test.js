import { afterEach, describe, expect, it, vi } from 'vitest'
import { execFile } from 'node:child_process'
import { mkdtemp, readFile, rm, stat, symlink } from 'node:fs/promises'
import { tmpdir } from 'node:os'
import { join, resolve } from 'node:path'
import { Readable, Writable } from 'node:stream'
import { promisify } from 'node:util'

const execFileAsync = promisify(execFile)

import {
  callTool,
  discoverTool,
  formatDoctor,
  formatToolCatalog,
  formatToolGroup,
  formatPublicTools,
  formatToolHelp,
  findTools,
  handleAntigravityStatusLine,
  helpText,
  inspectExternalSetup,
  mcpEndpoint,
  request,
  recordCodexSessionBinding,
  runMcpProxy,
  skillsCommand,
} from '../../bin/mimir.mjs'

describe('mimir MCP client', () => {
  afterEach(() => {
    vi.unstubAllGlobals()
    vi.unstubAllEnvs()
  })

  it('prefers structuredContent over display text', async () => {
    const fetch = vi.fn()
      .mockResolvedValueOnce({
        ok: true,
        json: async () => ({
          jsonrpc: '2.0',
          id: 1,
          result: { protocolVersion: '2025-11-25' },
        }),
      })
      .mockResolvedValueOnce({ ok: true })
      .mockResolvedValueOnce({
        ok: true,
        json: async () => ({
          jsonrpc: '2.0',
          id: 2,
          result: {
            content: [{ type: 'text', text: 'Human-readable summary' }],
            structuredContent: { value: 42 },
          },
        }),
      })
    vi.stubGlobal('fetch', fetch)

    await expect(callTool('example', { enabled: true }))
      .resolves.toEqual({ value: 42 })
    expect(fetch).toHaveBeenCalledTimes(3)
    const [, request] = fetch.mock.calls[2]
    expect(JSON.parse(request.body)).toMatchObject({
      method: 'tools/call',
      params: { name: 'example', arguments: { enabled: true } },
    })
    expect(request.headers).toMatchObject({
      'mcp-protocol-version': '2025-11-25',
    })
  })

  it('allows enough time for paper retrieval without extending other requests', async () => {
    const timeout = vi.spyOn(AbortSignal, 'timeout')
    try {
      vi.stubGlobal('fetch', vi.fn(async () => ({
        ok: true,
        json: async () => ({ jsonrpc: '2.0', id: 1, result: { structuredContent: { status: 'available' } } }),
      })))
      const options = { protocolVersion: '2025-11-25' }
      await callTool('paper_fetch', { identifier: '10.1234/traffic' }, options)
      expect(timeout).toHaveBeenLastCalledWith(110_000)
      await callTool('graph_status', {}, options)
      expect(timeout).toHaveBeenLastCalledWith(10_000)
    } finally {
      timeout.mockRestore()
    }
  })

  it('preserves structured tool error details', async () => {
    vi.stubGlobal('fetch', vi.fn(async () => ({
      ok: true,
      json: async () => ({
        jsonrpc: '2.0',
        id: 1,
        result: {
          content: [{ type: 'text', text: 'Fallback error' }],
          structuredContent: {
            error: 'invalid_input',
            message: 'path is required',
            data: { path: '$.path' },
          },
          isError: true,
        },
      }),
    })))

    await expect(callTool('example', {})).rejects.toMatchObject({
      message: 'path is required',
      code: 'invalid_input',
      data: { path: '$.path' },
    })
  })

  it('falls back to legacy text results', async () => {
    vi.stubGlobal('fetch', vi.fn(async () => ({
      ok: true,
      json: async () => ({
        jsonrpc: '2.0',
        id: 1,
        result: {
          content: [{ type: 'text', text: '{"legacy":true}' }],
        },
      }),
    })))

    await expect(callTool('legacy', {})).resolves.toEqual({ legacy: true })
  })

  it('returns an explicit null when structuredContent is null', async () => {
    vi.stubGlobal('fetch', vi.fn(async () => ({
      ok: true,
      json: async () => ({
        jsonrpc: '2.0',
        id: 1,
        result: {
          content: [{ type: 'text', text: '' }],
          structuredContent: null,
        },
      }),
    })))

    await expect(callTool('example', {})).resolves.toBeNull()
  })

  it('rejects a response without a result instead of returning silence', async () => {
    vi.stubGlobal('fetch', vi.fn(async () => ({
      ok: true,
      json: async () => ({ jsonrpc: '2.0', id: 1 }),
    })))

    await expect(callTool('example', {})).rejects.toThrow(
      "mimir server returned no result for 'example'",
    )
  })

  it('rejects an empty result instead of returning silence', async () => {
    vi.stubGlobal('fetch', vi.fn(async () => ({
      ok: true,
      json: async () => ({
        jsonrpc: '2.0',
        id: 1,
        result: { content: [{ type: 'text', text: '' }] },
      }),
    })))

    await expect(callTool('example', {})).rejects.toThrow(
      "mimir server returned an empty result for 'example'",
    )
  })

  it('keeps default help short and progressively discloses focused topics', () => {
    expect(helpText()).toContain('mimir tools            list all available capabilities')
    expect(helpText()).toContain('mimir tools <group>    list one focused drawer')
    expect(helpText()).toContain('mimir tool <name>')
    expect(helpText()).toContain('mimir skill <query>')
    expect(helpText()).toContain('mimir doctor')
    expect(helpText()).not.toContain('replace-selection')
    expect(helpText('review')).toContain('mimir_propose')
    expect(helpText('docs')).toContain('docs/_MAP.md')
  })

  it('atomically records Codex thread identity for the exact Mimir run', async () => {
    const directory = await mkdtemp(join(tmpdir(), 'mimir-session-binding-'))
    const runId = '11111111-1111-4111-8111-111111111111'
    const cliSessionId = '22222222-2222-4222-8222-222222222222'
    try {
      await recordCodexSessionBinding([
        JSON.stringify({ type: 'agent-turn-complete', 'thread-id': cliSessionId }),
      ], {
        MIMIR_ACTIVITY_ID: 'agent:one',
        MIMIR_ACTIVITY_RUN_ID: runId,
        MIMIR_SESSION_BINDINGS_DIR: directory,
      })
      await recordCodexSessionBinding([
        JSON.stringify({ type: 'agent-turn-complete', 'thread-id': cliSessionId }),
      ], {
        MIMIR_ACTIVITY_ID: 'agent:one',
        MIMIR_ACTIVITY_RUN_ID: runId,
        MIMIR_SESSION_BINDINGS_DIR: directory,
      })

      await expect(readFile(join(directory, `${runId}.json`), 'utf8'))
        .resolves.toBe(`${JSON.stringify({
          activityId: 'agent:one',
          runId,
          cliSessionId,
        })}\n`)
    } finally {
      await rm(directory, { recursive: true, force: true })
    }
  })

  it('captures and updates Antigravity conversation identity from statusLine payloads', async () => {
    const directory = await mkdtemp(join(tmpdir(), 'mimir-agy-binding-'))
    const runId = '11111111-1111-4111-8111-111111111111'
    const firstId = '22222222-2222-4222-8222-222222222222'
    const secondId = '33333333-3333-4333-8333-333333333333'
    const env = {
      MIMIR_ACTIVITY_ID: 'agent:agy',
      MIMIR_ACTIVITY_RUN_ID: runId,
      MIMIR_SESSION_BINDINGS_DIR: directory,
    }
    const bindingPath = join(directory, `${runId}.json`)
    try {
      await expect(handleAntigravityStatusLine(
        JSON.stringify({ conversation_id: '', session_id: '' }),
        env,
      )).resolves.toEqual({ stdout: '', stderr: '', status: 0 })
      await expect(readFile(bindingPath, 'utf8')).rejects.toMatchObject({ code: 'ENOENT' })

      await expect(handleAntigravityStatusLine(
        JSON.stringify({ conversation_id: firstId, session_id: firstId }),
        env,
      )).resolves.toEqual({ stdout: '', stderr: '', status: 0 })
      await expect(readFile(bindingPath, 'utf8'))
        .resolves.toBe(`${JSON.stringify({ activityId: 'agent:agy', runId, cliSessionId: firstId })}\n`)
      const firstInode = (await stat(bindingPath)).ino

      // Repeated ticks for the same conversation skip disk rewrites.
      await handleAntigravityStatusLine(
        JSON.stringify({ conversation_id: firstId, session_id: firstId }),
        env,
      )
      expect((await stat(bindingPath)).ino).toBe(firstInode)

      // Switching conversations inside agy (/new, /resume, /fork) updates the binding.
      await handleAntigravityStatusLine(
        JSON.stringify({ conversation_id: secondId, session_id: secondId }),
        env,
      )
      await expect(readFile(bindingPath, 'utf8'))
        .resolves.toBe(`${JSON.stringify({ activityId: 'agent:agy', runId, cliSessionId: secondId })}\n`)

      // Returning to empty conversation_id or malformed JSON preserves the last valid binding.
      await expect(handleAntigravityStatusLine('{not-json', env))
        .resolves.toEqual({ stdout: '', stderr: '', status: 0 })
      await expect(handleAntigravityStatusLine(
        JSON.stringify({ conversation_id: '' }),
        env,
      )).resolves.toEqual({ stdout: '', stderr: '', status: 0 })
      await expect(readFile(bindingPath, 'utf8'))
        .resolves.toBe(`${JSON.stringify({ activityId: 'agent:agy', runId, cliSessionId: secondId })}\n`)
    } finally {
      await rm(directory, { recursive: true, force: true })
    }
  })

  it('forwards statusLine input to a user command without recursing', async () => {
    const directory = await mkdtemp(join(tmpdir(), 'mimir-agy-forward-'))
    const runId = '11111111-1111-4111-8111-111111111111'
    const conversationId = '44444444-4444-4444-8444-444444444444'
    const payload = JSON.stringify({ conversation_id: conversationId, model: { id: 'pro' } })
    try {
      const forwarded = await handleAntigravityStatusLine(payload, {
        ...process.env,
        MIMIR_ACTIVITY_ID: 'agent:agy',
        MIMIR_ACTIVITY_RUN_ID: runId,
        MIMIR_SESSION_BINDINGS_DIR: directory,
        MIMIR_AGY_STATUS_LINE: 'node -e "const d = JSON.parse(require(\'fs\').readFileSync(0,\'utf8\')); process.stdout.write(d.model.id + \':\' + (process.env.MIMIR_AGY_STATUS_LINE || \'cleared\'))"',
      })
      expect(forwarded).toEqual({ stdout: 'pro:cleared', stderr: '', status: 0 })
      await expect(readFile(join(directory, `${runId}.json`), 'utf8'))
        .resolves.toBe(`${JSON.stringify({ activityId: 'agent:agy', runId, cliSessionId: conversationId })}\n`)

      const selfGuarded = await handleAntigravityStatusLine(payload, {
        MIMIR_ACTIVITY_ID: 'agent:agy',
        MIMIR_ACTIVITY_RUN_ID: runId,
        MIMIR_SESSION_BINDINGS_DIR: directory,
        MIMIR_AGY_STATUS_LINE: 'mimir internal agy-statusline',
      })
      expect(selfGuarded).toEqual({ stdout: '', stderr: '', status: 0 })
    } finally {
      await rm(directory, { recursive: true, force: true })
    }
  })

  it('executes main when invoked through a symlinked entry path', async () => {
    const directory = await mkdtemp(join(tmpdir(), 'mimir-cli-symlink-'))
    const linkPath = join(directory, 'mimir-link.mjs')
    try {
      await symlink(resolve(process.cwd(), 'bin/mimir.mjs'), linkPath)
      const { stdout } = await execFileAsync(process.execPath, [linkPath, '--help'])
      expect(stdout).toContain('mimir tools')
    } finally {
      await rm(directory, { recursive: true, force: true })
    }
  })

  it('rejects unknown skills subcommands instead of silently listing', async () => {
    await expect(skillsCommand(['nonsense']))
      .rejects.toThrow('Usage: mimir skills [list] [--json]')
  })

  it('renders one concise grouped public catalog without schemas', () => {
    const tools = [
      {
        name: 'mimir_state',
        description: 'Read workbench state.',
        inputSchema: { type: 'object' },
        _meta: { 'mimir/group': 'workbench', 'mimir/effect': 'read' },
      },
      {
        name: 'graph_find',
        description: 'Find graph nodes.',
        inputSchema: { type: 'object' },
        _meta: { 'mimir/group': 'graph', 'mimir/effect': 'read' },
      },
    ]

    const output = formatPublicTools(tools)
    expect(output).toContain('WORKBENCH  (mimir tools workbench)\n\nmimir_state')
    expect(output).toContain('[read]  Read workbench state.')
    expect(output).toContain('GRAPH  (mimir tools graph)\n\ngraph_find')
    expect(output).not.toContain('inputSchema')
  })

  it('renders one drawer as compact callable signatures with shared rules once', () => {
    const output = formatToolGroup([
      {
        name: 'graph_find',
        description: 'Find graph nodes.',
        inputSchema: {
          type: 'object',
          properties: {
            query: { type: 'string' },
            kinds: { type: 'array' },
            limit: { type: 'integer' },
          },
          required: [],
        },
        _meta: { 'mimir/group': 'graph', 'mimir/effect': 'read' },
      },
      {
        name: 'graph_get',
        description: 'Read one complete graph node.',
        inputSchema: {
          type: 'object',
          properties: {
            id: { type: 'string' },
          },
          required: ['id'],
        },
        _meta: { 'mimir/group': 'graph', 'mimir/effect': 'read' },
      },
    ], 'graph')

    expect(output).toContain('GRAPH\n\ngraph_find [query, kinds, limit]  [read] Find graph nodes.')
    expect(output).toContain('graph_get id  [read] Read one complete graph node.')
    expect(output).toContain('graph_get --json (provenance.sourceRevision)')
    expect(output.match(/expectedRevision/g)).toHaveLength(1)
    expect(output).not.toContain('inputSchema')
  })

  it('points an empty Connections drawer to the Settings journey', () => {
    expect(formatToolGroup([], 'connections')).toBe(
      'CONNECTIONS\n\nNo connections tools are currently available. Open Mimir Settings → Connections to connect Google, Slack, or Granola.',
    )
  })

  it('finds the one public name and renders focused tool input', async () => {
    const tools = [{
      name: 'graph_create',
      description: 'Create a graph node.',
      inputSchema: {
        type: 'object',
        required: ['title'],
        properties: {
          title: { type: 'string' },
          scopeId: {
            type: 'string',
            description: 'Destination graph scope.',
          },
          redactFromContext: {
            type: 'boolean',
            default: false,
            description: 'Excluded from automatic context; direct reads still return it.',
          },
          source: {
            type: 'object',
            required: ['url'],
            properties: {
              url: { type: 'string', minLength: 1 },
              labels: {
                type: 'array',
                minItems: 1,
                items: { type: 'string' },
              },
            },
          },
        },
      },
      annotations: { readOnlyHint: false, destructiveHint: false },
    }]

    await expect(discoverTool('graph_create', tools)).resolves.toBe(tools[0])
    await expect(discoverTool('create', tools)).resolves.toBe(tools[0])
    const output = formatToolHelp(tools[0])
    expect(output).toContain('Required:\n  title: string')
    expect(output).toContain('redactFromContext: boolean (default false)')
    expect(output).toContain('url: string (required; min 1 chars)')
    expect(output).toContain('labels: array<string> (min 1 items)')
    expect(output).toContain('Behavior: mutating')
    expect(output).toContain('mimir call graph_create \'{"title":"..."}\'')
  })

  it('returns a short ranked list when discovery is ambiguous', async () => {
    const tools = [
      { name: 'gmail_read', description: 'Read Gmail.' },
      { name: 'drive_read', description: 'Read Drive.' },
      { name: 'slack_read', description: 'Read Slack.' },
      { name: 'graph_get', description: 'Read a graph node.' },
      { name: 'comments_list', description: 'Read comments.' },
      { name: 'mimir_state', description: 'Read workbench state.' },
    ]

    const result = await findTools('read', tools)
    expect(result.matches).toHaveLength(5)
    expect(result.matches.map(tool => tool.name)).toContain('gmail_read')
  })

  it('preserves connection causes without exposing endpoint query metadata', async () => {
    vi.stubEnv(
      'MIMIR_MCP_URL',
      'http://127.0.0.1:65534/mcp?activityId=secret&agentId=also-secret',
    )
    const cause = Object.assign(new Error('fetch failed'), {
      cause: { code: 'ECONNREFUSED' },
    })
    vi.stubGlobal('fetch', vi.fn().mockRejectedValue(cause))

    await expect(request('ping', {})).rejects.toThrow(
      'mimir could not reach http://127.0.0.1:65534/mcp: connection refused',
    )
    await expect(request('ping', {})).rejects.not.toThrow('secret')
  })

  it('labels connection registrations honestly and surfaces local credential errors', () => {
    const output = formatDoctor({
      ok: false,
      verbose: false,
      endpoint: 'http://127.0.0.1:17532/mcp',
      context: 'attached',
      scopes: ['private'],
      tools: 5,
      connections: { gmail: true, slack: false },
      connectionDiagnostics: {
        remoteChecked: false,
        google: { status: 'configured' },
        slack: { status: 'error', detail: 'keychain unavailable' },
      },
    })

    expect(output).toContain('Mimir degraded')
    expect(output).toContain('Connection tools gmail')
    expect(output).toContain('Connection errors slack: keychain unavailable')
    expect(output).not.toContain('connected')
  })

  it('bridges stdio MCP messages to the activity-scoped HTTP endpoint', async () => {
    const messages = [
      {
        jsonrpc: '2.0',
        id: 1,
        method: 'initialize',
        params: { protocolVersion: '2025-11-25', capabilities: {} },
      },
      { jsonrpc: '2.0', id: 2, method: 'ping', params: {} },
    ]
    const input = Readable.from(messages.map(message => `${JSON.stringify(message)}\n`))
    let stdout = ''
    const output = new Writable({
      write(chunk, _encoding, done) {
        stdout += chunk.toString()
        done()
      },
    })
    const fetchImpl = vi.fn()
      .mockResolvedValueOnce({
        ok: true,
        headers: { get: () => 'application/json' },
        json: async () => ({
          jsonrpc: '2.0',
          id: 1,
          result: { protocolVersion: '2025-11-25' },
        }),
      })
      .mockResolvedValueOnce({
        ok: true,
        headers: { get: () => 'application/json' },
        json: async () => ({ jsonrpc: '2.0', id: 2, result: {} }),
      })

    await runMcpProxy({
      input,
      output,
      endpoint: 'http://127.0.0.1:17532/mcp?activityId=agent%3A1',
      fetchImpl,
    })

    expect(fetchImpl).toHaveBeenCalledTimes(2)
    expect(fetchImpl.mock.calls[1][1].headers).toMatchObject({
      'mcp-protocol-version': '2025-11-25',
    })
    expect(stdout.trim().split('\n').map(JSON.parse)).toEqual([
      {
        jsonrpc: '2.0',
        id: 1,
        result: { protocolVersion: '2025-11-25' },
      },
      { jsonrpc: '2.0', id: 2, result: {} },
    ])
  })

  it('falls back to loopback MCP with cwd when MIMIR_MCP_URL is unset or unexpanded', () => {
    expect(mcpEndpoint({}, '/tmp/project')).toBe(
      'http://127.0.0.1:17532/mcp?cwd=%2Ftmp%2Fproject',
    )
    expect(mcpEndpoint({ MIMIR_MCP_URL: '$MIMIR_MCP_URL' }, '/tmp/project')).toBe(
      'http://127.0.0.1:17532/mcp?cwd=%2Ftmp%2Fproject',
    )
    expect(mcpEndpoint({ MIMIR_MCP_URL: '${MIMIR_MCP_URL}' }, '/tmp/project')).toBe(
      'http://127.0.0.1:17532/mcp?cwd=%2Ftmp%2Fproject',
    )
    expect(
      mcpEndpoint(
        { MIMIR_MCP_URL: 'http://127.0.0.1:17532/mcp?activityId=agent%3A1&cwd=%2Fw' },
        '/tmp/project',
      ),
    ).toBe('http://127.0.0.1:17532/mcp?activityId=agent%3A1&cwd=%2Fw')
  })

  it('refuses MCP calls and proxy forwarding when MIMIR_MCP_DISABLED is set', async () => {
    const fetchImpl = vi.fn()
    vi.stubGlobal('fetch', fetchImpl)
    vi.stubEnv('MIMIR_MCP_DISABLED', '1')

    await expect(request('ping', {})).rejects.toThrow('Mimir MCP is disabled for this session.')
    expect(fetchImpl).not.toHaveBeenCalled()

    const input = Readable.from([
      `${JSON.stringify({ jsonrpc: '2.0', id: 1, method: 'ping', params: {} })}\n`,
    ])
    let stdout = ''
    const output = new Writable({
      write(chunk, _encoding, done) {
        stdout += chunk.toString()
        done()
      },
    })
    await runMcpProxy({
      input,
      output,
      endpoint: 'http://127.0.0.1:17532/mcp',
      fetchImpl,
      env: { MIMIR_MCP_DISABLED: '1' },
    })
    expect(fetchImpl).not.toHaveBeenCalled()
    expect(JSON.parse(stdout.trim())).toMatchObject({
      jsonrpc: '2.0',
      id: 1,
      error: { code: -32000, message: expect.stringContaining('Mimir MCP is disabled') },
    })
  })

  it('reports CLI PATH and external client setup in verbose doctor output', async () => {
    const directory = await mkdtemp(join(tmpdir(), 'mimir-doctor-external-'))
    const home = join(directory, 'home')
    const binDir = join(home, '.mimir', 'bin')
    const linkDir = join(directory, 'path-bin')
    const codexDir = join(home, '.codex')
    const geminiConfig = join(home, '.gemini', 'config')
    try {
      const { mkdir, writeFile, chmod } = await import('node:fs/promises')
      await mkdir(binDir, { recursive: true })
      await mkdir(linkDir, { recursive: true })
      await mkdir(codexDir, { recursive: true })
      await mkdir(geminiConfig, { recursive: true })
      const mimirBin = join(binDir, 'mimir')
      await writeFile(mimirBin, '#!/bin/sh\n', 'utf8')
      await chmod(mimirBin, 0o755)
      await symlink(mimirBin, join(linkDir, 'mimir'))
      await writeFile(
        join(codexDir, 'config.toml'),
        `[mcp_servers.mimir_workbench]\ncommand = ${JSON.stringify(mimirBin)}\nargs = ["mcp-proxy"]\n`,
        'utf8',
      )
      await writeFile(
        join(geminiConfig, 'mcp_config.json'),
        JSON.stringify({ mcpServers: { mimir_workbench: { command: '/other/bin', args: ['mcp-proxy'] } } }),
        'utf8',
      )

      const external = inspectExternalSetup({ PATH: linkDir }, home)
      expect(external.cli.status).toBe('installed_symlink')
      expect(external.clients).toEqual({
        codex: 'ready',
        claude: 'not_configured',
        gemini: 'not_configured',
        antigravity: 'conflict',
      })

      const verbose = formatDoctor({
        ok: true,
        verbose: true,
        endpoint: 'http://127.0.0.1:17532/mcp',
        context: 'not attached',
        scopes: ['private'],
        tools: 38,
        connections: {},
        connectionDiagnostics: {},
        external,
      })
      expect(verbose).toContain('CLI PATH   installed_symlink')
      expect(verbose).toContain('External   codex=ready, claude=not_configured, gemini=not_configured, antigravity=conflict')
    } finally {
      await rm(directory, { recursive: true, force: true })
    }
  })

})
