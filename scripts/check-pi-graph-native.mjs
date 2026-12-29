// Called by the Rust test server. No synthetic Graph responses and no model calls.
import assert from 'node:assert/strict'
import { execFileSync, spawn } from 'node:child_process'
import { fileURLToPath } from 'node:url'
import { mkdtemp, readFile, rm, writeFile } from 'node:fs/promises'
import { tmpdir } from 'node:os'
import path from 'node:path'
import { setTimeout as delay } from 'node:timers/promises'
import { createGraphAutocompleteProvider, registerGraphReferences } from '../bin/pi-mimir-graph.mjs'

const endpoint = process.env.MIMIR_MCP_URL
assert.ok(endpoint, 'Run through cargo test pi_graph_completion_uses_native_mcp_data.')
let sequence = 0
async function rpc(method, params, signal, notification = false) {
  const response = await fetch(endpoint, {
    method: 'POST', headers: { 'content-type': 'application/json', accept: 'application/json', 'mcp-protocol-version': '2025-11-25' },
    body: JSON.stringify({ jsonrpc: '2.0', ...(notification ? {} : { id: ++sequence }), method, params }),
    signal: signal ? AbortSignal.any([signal, AbortSignal.timeout(5000)]) : AbortSignal.timeout(5000),
  })
  assert.equal(response.ok, true)
  if (notification) return
  const payload = await response.json()
  assert.equal(payload.error, undefined)
  return payload.result
}
await rpc('initialize', { protocolVersion: '2025-11-25', capabilities: {}, clientInfo: { name: 'pi-graph-contract', version: '1' } })
await rpc('notifications/initialized', {}, undefined, true)
for (const [name, args, expected] of [
  ['graph_find', { query: 'Project Alpha' }, /\[Project Alpha\]\(mimir:\/\/graph\/project-alpha\)/],
  ['graph_get', { id: 'project-alpha' }, /# Project Alpha/],
  ['graph_context', { focusId: 'project-alpha' }, /## Related/],
]) {
  const result = await rpc('tools/call', { name, arguments: args })
  assert.match(result.content[0].text, expected)
  assert.doesNotMatch(result.content[0].text, /sourceRevision|sourcePath|graphRevision/)
  assert.ok(result.structuredContent)
}
const cliGet = (...flags) => execFileSync(process.execPath, [
  fileURLToPath(new URL('../bin/mimir.mjs', import.meta.url)), 'call', 'graph_get', '{"id":"project-alpha"}', ...flags,
], { encoding: 'utf8' })
assert.match(cliGet(), /^# Project Alpha/)
assert.ok(JSON.parse(cliGet('--json')).provenance.sourceRevision)
const calls = []
async function callTool(name, args, signal) {
  calls.push({ name, args })
  const result = await rpc('tools/call', { name, arguments: args }, signal)
  if (result.isError) throw new Error(result.content[0].text)
  return result.structuredContent
}
const handlers = new Map(), entries = [], states = []
let provider
registerGraphReferences({
  on(name, callback) { handlers.set(name, callback) },
  appendEntry(customType, data) { entries.push({ type: 'custom', customType, data }) },
}, callTool, (_ctx, graph) => {
  provider = createGraphAutocompleteProvider({ getSuggestions: async () => null }, callTool, graph)
})
const ctx = {
  mode: 'tui', hasUI: true, sessionManager: { getBranch: () => entries },
  ui: { setEditorComponent() {}, setStatus(_key, text) { states.push(text) }, notify() {}, getEditorText: () => '', setEditorText() {} },
}
handlers.get('session_start')({}, ctx)
for (const text of ['@g:', '@g:Project', '@g: Project Al']) {
  const result = await provider.getSuggestions([text], 0, text.length, { signal: new AbortController().signal })
  const item = result.items.find(item => item.mimirGraph?.id === 'project-alpha')
  assert.ok(item, `Real native result must be selectable for ${text}; state=${states.at(-1)}`)
  assert.equal(item.mimirGraph.scopeId, 'project:test')
  assert.ok(item.mimirGraph.sourcePath.endsWith('/graph/project-alpha.md'))
  const completed = provider.applyCompletion([text], 0, text.length, item, result.prefix)
  const injected = await handlers.get('input')({ source: 'interactive', text: completed.lines[0] }, ctx)
  assert.equal(injected.action, 'transform')
  assert.match(injected.text, /# Project Alpha · project · Workspace/)
  assert.match(injected.text, /Project Alpha/)
  assert.doesNotMatch(injected.text, /sourceRevision|sourcePath|graphRevision/)
  assert.equal(injected.text.includes('## person'), false, 'do not attach neighbors')
}
for (const text of ['@g:woeifn', '@g: weoifn']) {
  const empty = await provider.getSuggestions([text], 0, text.length, { signal: new AbortController().signal })
  assert.equal(empty.items.some(item => item.mimirGraph), false)
  assert.match(empty.items[0].label, /No matching Graph records/)
  const literal = empty.items.find(item => item.mimirGraphAction === 'literal')
  const completed = provider.applyCompletion([text], 0, text.length, literal, empty.prefix)
  assert.equal((await handlers.get('input')({ source: 'interactive', text: completed.lines[0] }, ctx)).action, 'continue')
}
handlers.get('session_shutdown')({}, ctx)
console.log('Passed native Graph → MCP → completion → scoped context injection, with matching, spaced, and empty queries.')

// The optional installed-Pi check starts the real CLI through a native PTY. The
// observer captures transformed prompts and handles them before model execution.
if (process.env.MIMIR_PI_PACKAGE_DIR) for (const mode of ['regular', 'fullscreen']) {
  const directory = await mkdtemp(path.join(tmpdir(), 'mimir-pi-cli-'))
  const capture = path.join(directory, 'prompts.jsonl')
  await writeFile(capture, '')
  const cli = path.join(process.env.MIMIR_PI_PACKAGE_DIR, 'dist/bundle/cli.js')
  let output = '', child
  const env = Object.fromEntries(Object.entries(process.env).filter(([key]) => !/(?:KEY|TOKEN|SECRET|PASSWORD|^PI_|^MIMIR_)/i.test(key)))
  async function waitFor(predicate, name, timeout = 15000) {
    const deadline = Date.now() + timeout
    while (!(await predicate())) {
      if (Date.now() >= deadline || child.exitCode !== null) throw new Error(`${name}\n${output.slice(-5000)}`)
      await delay(25)
    }
  }
  async function captured() {
    return (await readFile(capture, 'utf8')).trim().split('\n').filter(Boolean).map(line => JSON.parse(line))
  }
  const cleanOutput = () => output.replace(/\x1b\[[0-?]*[ -/]*[@-~]/g, '')
  async function type(text, pace = 0) {
    for (const char of text) {
      child.stdin.write(char)
      if (pace) await delay(pace)
    }
  }
  try {
    child = spawn(process.env.MIMIR_PI_PTY_DRIVER, [
      'business_graph::tools::tests::pi_graph_cli_pty_bridge', '--exact', '--ignored', '--nocapture',
    ], { cwd: directory, env: { ...env,
      TERM: 'xterm-256color', PI_CODING_AGENT_DIR: directory, PI_TELEMETRY: '0', PI_SKIP_VERSION_CHECK: '1',
      MIMIR_MCP_URL: endpoint, MIMIR_PI_GRAPH_PROMPT_FILE: capture,
      MIMIR_PI_NODE: process.execPath, MIMIR_PI_TEST_CLI: cli, MIMIR_PI_TEST_TUI_MODE: mode,
    } })
    child.stdout.setEncoding('utf8')
    child.stderr.setEncoding('utf8')
    child.stdout.on('data', chunk => { output += chunk })
    child.stderr.on('data', chunk => { output += chunk })
    await waitFor(() => cleanOutput().includes('GRAPH_TEST_READY'), 'CLI startup')
    for (const [index, text] of ['@g:Project', '@g: Project Al'].entries()) {
      output = ''
      await type(text, index ? 45 : 0)
      await waitFor(() => cleanOutput().includes('Project Alpha') && cleanOutput().includes('project · Workspace'), 'CLI Graph suggestions')
      child.stdin.write('\t')
      await delay(250)
      child.stdin.write('\r')
      await waitFor(async () => (await captured()).length === index + 1, 'CLI prompt injection')
      const prompt = (await captured()).at(-1).text
      assert.match(prompt, /\[Project Alpha\]\(mimir:\/\/graph\/project-alpha\)/)
      assert.match(prompt, /<mimir_graph_context>/)
      assert.match(prompt, /# Project Alpha · project · Workspace/)
      assert.doesNotMatch(prompt, /sourceRevision|sourcePath/)
      assert.equal(output.includes('Prompt not sent'), false)
      if (!index) {
        output = ''
        await type('/reload\r')
        await waitFor(() => cleanOutput().includes('GRAPH_TEST_READY'), 'CLI reload')
      }
    }
    output = ''
    await type('@g: weoifn')
    await waitFor(() => cleanOutput().includes('No matching Graph records'), 'CLI empty-result state')
    child.stdin.write('\r')
    await delay(250)
    assert.equal((await captured()).length, 2, 'Enter must not submit an unresolved query')
    assert.equal(output.includes('Prompt not sent'), false)
    child.stdin.write('\x1b[B\t')
    await delay(250)
    child.stdin.write('\r')
    await waitFor(async () => (await captured()).length === 3, 'CLI literal recovery')
    assert.equal((await captured()).at(-1).text.trim(), '`@g: weoifn`')
    await type('/quit\r')
    await waitFor(() => child.exitCode !== null, 'CLI shutdown')
    console.log(`Passed real Pi CLI (${mode}) startup, PTY typing, native Graph selection/injection, reload, empty results, and literal recovery; no model requests.`)
  } finally {
    if (child && child.exitCode === null) {
      child.kill('SIGTERM')
      child.stdin.destroy()
    }
    await rm(directory, { recursive: true, force: true })
  }
}
