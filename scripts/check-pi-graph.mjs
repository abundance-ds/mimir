// Optional installed-Pi check. Uses a temporary profile and synthetic MCP data;
// it makes no model request and does not read user credentials or Graph records.
import assert from 'node:assert/strict'
import { spawnSync } from 'node:child_process'
import { createServer } from 'node:http'
import { mkdtemp, copyFile, writeFile, readFile, rm } from 'node:fs/promises'
import { tmpdir } from 'node:os'
import path from 'node:path'
import { setTimeout as delay } from 'node:timers/promises'
import { pathToFileURL } from 'node:url'

const piRoot = process.env.MIMIR_PI_PACKAGE_DIR
if (!piRoot) throw new Error('Set MIMIR_PI_PACKAGE_DIR to the installed Pi coding-agent package.')
const load = relative => import(pathToFileURL(path.join(piRoot, relative)).href)
const { loadExtensions } = await load('dist/core/extensions/loader.js')
const { ExtensionRunner } = await load('dist/core/extensions/runner.js')
const { buildSystemPrompt } = await load('dist/core/system-prompt.js')
const { createReadTool } = await load('dist/core/tools/read.js')
const { Editor, CombinedAutocompleteProvider, visibleWidth, setKeybindings } = await load('node_modules/@earendil-works/pi-tui/dist/index.js')
const { KeybindingsManager } = await load('dist/core/keybindings.js')
const keybindings = new KeybindingsManager()
setKeybindings(keybindings)
const directory = await mkdtemp(path.join(tmpdir(), 'mimir-pi-graph-'))
const previousEndpoint = process.env.MIMIR_MCP_URL
const entries = [], requests = [], notices = [], statuses = []
// Use the native serialized summary shape, not the full Graph context shape.
const summaries = JSON.parse(await readFile('src-tauri/tests/fixtures/ipc/graph_query.json', 'utf8')).items
const fixtures = [
  { ...summaries[0], id: 'pricing', title: 'Pricing policy', kind: 'decision' },
  { ...summaries[1], id: 'pricing-note', title: 'Pricing research', kind: 'note' },
]
let failContext = false, failDiscovery = false, failSearch = false, searchDelay = 0, contextRevision = 'saved-revision', editor, extension, ctx
let searchFixtures = fixtures
const graphGetSchema = { type: 'object', properties: { id: { type: 'string' } }, required: ['id'] }
const server = createServer(async (request, response) => {
  try {
    let body = ''
    for await (const chunk of request) body += chunk
    const rpc = JSON.parse(body)
    requests.push(rpc)
    let result
    if (rpc.method === 'initialize') result = { protocolVersion: '2025-11-25' }
    else if (rpc.method === 'notifications/initialized') {
      response.writeHead(202).end()
      return
    } else if (rpc.method === 'tools/list') {
      if (failDiscovery) throw new Error('Synthetic discovery failure.')
      result = { tools: [{
        name: 'mimir_state', description: 'Synthetic state.', inputSchema: { type: 'object', properties: {} },
      },
        { name: 'graph_get', description: 'Read a graph record by id.', inputSchema: graphGetSchema },
        { name: 'graph_find', description: 'Search Graph.', inputSchema: { type: 'object' } },
      ] }
    }
    else if (rpc.params.name === 'graph_find') {
      if (searchDelay) await delay(searchDelay)
      if (failSearch) throw new Error('Synthetic Graph search failure.')
      const terms = (rpc.params.arguments.query || '').toLowerCase().split(/\s+/).filter(Boolean)
      result = { structuredContent: { items: searchFixtures.filter(node => terms.every(term => node.title.toLowerCase().includes(term))) } }
    }
    else if (rpc.params.name === 'graph_get') result = {
      content: [{ type: 'text', text: '# Pricing policy\n\nFull record from an explicit direct read.' }],
      structuredContent: { id: rpc.params.arguments.id, body: 'Full record from an explicit direct read.' },
    }
    else if (rpc.params.name === 'graph_context') {
      const id = rpc.params.arguments.focusId
      result = failContext || id === 'unavailable'
        ? { isError: true, content: [{ type: 'text', text: 'Synthetic Graph failure.' }] }
        : { structuredContent: {
          nodes: [{ ...fixtures[0], id, sourceRevision: contextRevision,
            kind: id === 'private-record' ? 'record' : 'decision', redacted: id === 'sensitive',
            ...(id === 'sensitive-property' ? { properties: { sensitive: true } } : {}),
          }],
          graphRevision: 17, truncatedBodies: 0,
          markdown: id === 'pricing'
            ? `# Pricing policy\n\nOnly this selected record reaches the model.${contextRevision === 'new-revision' ? ' Updated body.' : ''}`
            : 'Sensitive fixture text must never reach the automatic context.',
        } }
    }
    else throw new Error(`Unexpected synthetic request: ${rpc.method}`)
    response.writeHead(200, { 'content-type': 'application/json' })
      .end(JSON.stringify({ jsonrpc: '2.0', id: rpc.id, result }))
  } catch (error) {
    response.writeHead(500).end(error.message)
  }
})

async function waitFor(predicate, description) {
  const deadline = Date.now() + 5000
  while (!predicate()) {
    if (Date.now() > deadline) throw new Error(`Timed out: ${description}; editor=${JSON.stringify(editor?.getText())}; view=${JSON.stringify(editor?.render(100))}`)
    await delay(10)
  }
}
function graphMenuShows(text) {
  return editor.graphResultsAreCurrent() && editor.render(100).join('\n').includes(text)
}
async function emit(name, event) {
  let result
  for (const handler of extension.handlers.get(name) || []) result = await handler(event, ctx) ?? result
  return result
}

try {
  await new Promise(resolve => server.listen(0, '127.0.0.1', resolve))
  process.env.MIMIR_MCP_URL = `http://127.0.0.1:${server.address().port}/mcp`
  const entry = path.join(directory, 'mimir-tools.ts')
  await copyFile('bin/pi-mimir-extension.ts', entry)
  await copyFile('bin/pi-mimir-includes.mjs', path.join(directory, 'pi-mimir-includes.mjs'))
  await copyFile('bin/pi-mimir-graph.mjs', path.join(directory, 'pi-mimir-graph.mjs'))
  await copyFile('bin/pi-mimir-graph-editor.mjs', path.join(directory, 'pi-mimir-graph-editor.mjs'))
  await copyFile('bin/pi-mimir-files.mjs', path.join(directory, 'pi-mimir-files.mjs'))
  await writeFile(path.join(directory, 'README.md'), '# Synthetic project\n')
  const loaded = await loadExtensions([entry], directory)
  assert.deepEqual(loaded.errors, [])
  assert.equal(loaded.extensions.length, 1)
  extension = loaded.extensions[0]
  loaded.runtime.appendEntry = (customType, data) => entries.push({ type: 'custom', customType, data })
  loaded.runtime.getAllTools = () => [{ name: 'read', sourceInfo: { path: 'builtin:read' } }]
  const plain = text => text
  const tui = { requestRender() {}, terminal: { columns: 100, rows: 24 } }
  const theme = {
    borderColor: plain,
    selectList: { selectedPrefix: plain, selectedText: plain, description: plain, scrollInfo: plain, noMatch: plain },
  }
  editor = new Editor(tui, theme)
  const fd = process.env.FD_PATH || spawnSync('which', ['fd'], { encoding: 'utf8' }).stdout?.trim()
  assert.ok(fd, 'Set FD_PATH or put Pi’s fd binary on PATH for the file-completion check.')
  let provider = new CombinedAutocompleteProvider([
    { name: 'help', description: 'Help command.' },
    { name: 'skill:writing', description: 'Write an email or post.' },
  ], directory, fd)
  editor.setAutocompleteProvider(provider)
  ctx = {
    mode: 'tui', hasUI: true, cwd: directory,
    sessionManager: { getBranch: () => entries },
    ui: {
      setEditorComponent(factory) {
        const text = editor.getText()
        editor = factory(tui, theme, keybindings)
        editor.setText(text)
        editor.setAutocompleteProvider(provider)
      },
      setStatus(_key, text) { statuses.push(text) },
      notify(text, level) { notices.push({ text, level }) },
      setEditorText(text) { editor.setText(text) },
      getEditorText() { return editor.getText() },
    },
  }
  await emit('session_start', { type: 'session_start' })
  assert.ok(extension.tools.has('mimir_state'))
  assert.ok(extension.tools.has('mimir_graph_get'))
  assert.equal(extension.tools.has('mimir_graph_find'), false, 'only graph_get joins the default tools')
  const graphGet = extension.tools.get('mimir_graph_get').definition
  assert.deepEqual(graphGet.parameters, graphGetSchema)
  const beforeGet = requests.length
  const direct = await graphGet.execute('direct-call', { id: 'conditional' })
  assert.equal(direct.details.id, 'conditional')
  assert.match(direct.content[0].text, /^# Pricing policy/)
  assert.deepEqual(requests.slice(beforeGet).map(rpc => ({ method: rpc.method, params: rpc.params })), [{
    method: 'tools/call', params: { name: 'graph_get', arguments: { id: 'conditional' } },
  }])
  editor.render(100)
  for (const char of 'Compare @g:pri') editor.handleInput(char)
  await waitFor(() => graphMenuShows('Pricing policy'), 'automatic Graph suggestions')
  assert.ok(requests.some(rpc => rpc.params?.name === 'graph_find' && rpc.params.arguments.query === 'pri'))
  assert.match(editor.render(100).join('\n'), /decision · Workspace/)
  assert.equal(entries.length, 0)
  for (const width of [28, 60, 100]) {
    assert.ok(editor.render(width).every(line => visibleWidth(line) <= width), `completion width ${width}`)
  }
  editor.handleInput('\x1b')
  assert.equal(editor.getText(), 'Compare @g:pri')
  assert.equal(entries.length, 0, 'Escape must not select a record')
  editor.handleInput('\t')
  await waitFor(() => graphMenuShows('Pricing policy'), 'Tab reopens Graph suggestions')
  editor.handleInput('\x1b[B')
  editor.handleInput('\x1b[A')
  editor.handleInput('\r')
  await waitFor(() => editor.getText().includes('mimir://graph/pricing'), 'native Graph insertion')
  assert.equal(editor.getText(), 'Compare [Pricing policy](mimir://graph/pricing) ')
  assert.equal(entries[0].data.scopeId, fixtures[0].scopeId)
  const prompt = editor.getText()
  const injected = await emit('input', { type: 'input', source: 'interactive', text: prompt })
  assert.equal(injected.action, 'transform')
  assert.match(injected.text, /Only this selected record reaches the model/)
  assert.doesNotMatch(injected.text, /saved-revision|sourceRevision/)
  assert.equal(entries.at(-1).data[0].sourceRevision, 'saved-revision')
  assert.equal(injected.text.includes('pricing-note'), false)
  assert.deepEqual(requests.find(rpc => rpc.params?.name === 'graph_context').params.arguments, {
    focusId: 'pricing', maxNodes: 1, scopeIds: [fixtures[0].scopeId],
  })
  failContext = true
  assert.equal((await emit('input', { type: 'input', source: 'interactive', text: prompt })).action, 'handled')
  assert.equal(editor.getText(), prompt)
  assert.match(notices.at(-1).text, /Prompt not sent.*Synthetic Graph failure/)
  failContext = false

  // Check the reported failure cases with the real editor, including whitespace
  // during an outstanding search, no matches, paste, and rebound completion keys.
  const submittedGraph = []
  editor.onSubmit = text => submittedGraph.push(text)
  for (const text of ['@g:', '@g: ', '@g:pricing', '@g: pricing policy', '@g:woeifn', '@g: weoifn']) {
    editor.setText('')
    for (const char of text) { editor.handleInput(char); await delay(35) }
    const empty = text.includes('woeifn') || text.includes('weoifn')
    await waitFor(() => graphMenuShows(empty ? 'No matching Graph' : 'Pricing policy'), text)
    assert.equal(editor.getText(), text, 'typing must never auto-select a sole result')
    editor.handleInput('\r')
    await delay(150)
    assert.equal(submittedGraph.length, 0, 'Enter selects or retries; it does not submit')
    if (empty) assert.equal(editor.getText(), text)
    else assert.match(editor.getText(), /mimir:\/\/graph\/pricing/)
  }
  editor.setText('')
  editor.handleInput('\x1b[200~@g: pricing policy\x1b[201~')
  await waitFor(() => graphMenuShows('Pricing policy'), 'pasted Graph query')
  editor.handleInput('\t')
  await waitFor(() => editor.getText().includes('mimir://graph/pricing'), 'Graph selection')
  assert.match(editor.getText(), /mimir:\/\/graph\/pricing/)

  searchDelay = 250
  editor.setText('@g:pricing')
  await waitFor(() => statuses.at(-1) === 'Searching Graph…', 'pending search status')
  await delay(100)
  editor.setText('A newer plain draft')
  await delay(400)
  assert.equal(editor.getText(), 'A newer plain draft')
  assert.equal(editor.render(100).join('\n').includes('Pricing policy'), false)
  assert.equal(statuses.at(-1), undefined)
  searchDelay = 0
  failSearch = true
  editor.setText('@g:pricing')
  await waitFor(() => graphMenuShows('Graph search is unavailable'), 'search failure state')
  failSearch = false
  editor.handleInput('\t')
  await waitFor(() => graphMenuShows('Pricing policy'), 'search retry')
  let interrupts = 0
  editor.onEscape = () => { interrupts++ }
  editor.handleInput('\x1b')
  await delay(100)
  assert.equal(editor.isShowingAutocomplete(), false)
  assert.equal(interrupts, 0, 'first Escape only closes Graph completion')
  editor.handleInput('\x1b')
  assert.equal(interrupts, 1, 'second Escape keeps Pi’s normal interrupt action')
  editor.onEscape = undefined
  editor.setText('')

  setKeybindings(new KeybindingsManager({ 'tui.input.tab': 'ctrl+space' }))
  editor.setText('@g: pricing policy')
  await waitFor(() => graphMenuShows('Pricing policy'), 'rebound completion trigger')
  editor.handleInput('\x1b[32;5u')
  await waitFor(() => editor.getText().includes('mimir://graph/pricing'), 'rebound Graph selection')
  assert.match(editor.getText(), /mimir:\/\/graph\/pricing/)
  setKeybindings(keybindings)
  editor.setText('@g: pricing policy')
  await waitFor(() => graphMenuShows('Pricing policy'), 'undo fixture lookup')
  editor.handleInput('\t')
  await waitFor(() => editor.getText().includes('mimir://graph/pricing'), 'selection before undo')
  editor.handleInput('\x1b[45;5u')
  assert.equal(editor.getText(), '@g: pricing policy', 'native undo restores the query in one step')
  assert.equal(editor.embedWorkingStatus, true, 'keep Pi’s embedded working indicator')
  editor.setText('')

  // Keep the composer anchored through debounce, slow I/O, changed result
  // counts, empty results, and errors. These are real Pi render arrays.
  const many = Array.from({ length: 8 }, (_, i) => ({ ...fixtures[0],
    id: `pricing-${i}`, title: `Pricing ${i}`, sourcePath: `/fixture/pricing-${i}.md`,
  }))
  searchFixtures = many
  editor.setText('@g:pr')
  await waitFor(() => graphMenuShows('Pricing 0'), 'stable-menu fixture')
  editor.handleInput('\x1b[B')
  editor.handleInput('\x1b[B')
  assert.match(editor.render(100).join('\n'), /→ Pricing 2/)
  const geometry = width => {
    const lines = editor.render(width)
    assert.ok(lines.every(line => visibleWidth(line) <= width))
    return { height: lines.length, inputRow: lines.findIndex(line => line.includes('@g:')) }
  }
  const widths = [28, 60, 100]
  const beforeGeometry = widths.map(geometry)
  const assertAnchored = () => assert.deepEqual(widths.map(geometry), beforeGeometry)
  const entriesBeforeUpdate = entries.length
  searchDelay = 250
  searchFixtures = [many[5], many[2]]
  editor.handleInput('i')
  assertAnchored()
  assert.match(editor.render(100).join('\n'), /Pricing 0/, 'old rows remain visible during debounce')
  editor.handleInput('\t')
  assert.equal(editor.getText(), '@g:pri', 'Tab must not accept stale results')
  const menuStart = editor.render(100).findIndex(line => line.includes('Pricing 0'))
  editor.handleMouse({ type: 'click', button: 'left', x: 4, y: menuStart, width: 100, height: 20 })
  assert.equal(entries.length, entriesBeforeUpdate, 'mouse must not accept stale results')
  await delay(130)
  assertAnchored()
  assert.match(editor.render(100).join('\n'), /Pricing 0/, 'old rows remain visible during I/O')
  await waitFor(() => editor.graphResultsAreCurrent(), 'replacement results')
  assertAnchored()
  assert.match(editor.render(100).join('\n'), /→ Pricing 2/, 'keep selection by identity after reordering')
  assert.equal(editor.render(100).join('\n').includes('Pricing 0'), false)
  // A ready mouse click selects the displayed record through the native editor.
  const selectedRow = editor.render(100).findIndex(line => line.includes('→ Pricing 2'))
  editor.handleMouse({ type: 'press', button: 'left', x: 4, y: selectedRow, width: 100, height: 20 })
  editor.handleMouse({ type: 'click', button: 'left', x: 4, y: selectedRow, width: 100, height: 20 })
  await waitFor(() => editor.getText().includes('mimir://graph/pricing-2'), 'ready mouse selection')
  assert.equal(entries.at(-1).data.id, 'pricing-2')
  editor.setText('@g:pri')
  await waitFor(() => editor.graphResultsAreCurrent(), 'empty-state starting query')
  editor.handleInput('zzz')
  assertAnchored()
  await waitFor(() => graphMenuShows('No matching Graph'), 'stable empty state')
  assertAnchored()
  failSearch = true
  editor.handleInput('\t')
  assertAnchored()
  await waitFor(() => graphMenuShows('Graph search is unavailable'), 'stable error state')
  assertAnchored()
  editor.handleInput('\x1b')
  assert.ok(editor.render(100).length < beforeGeometry[2].height, 'Escape releases the reserved rows')
  failSearch = false
  searchDelay = 0
  searchFixtures = fixtures
  editor.setText('@g: pricing policy')
  await waitFor(() => graphMenuShows('Pricing policy'), 'coalesced input fixture')
  editor.handleInput('\t')
  editor.handleInput('then continue')
  await waitFor(() => editor.getText().includes('mimir://graph/pricing'), 'coalesced selection')
  assert.equal(editor.getText(), '[Pricing policy](mimir://graph/pricing) then continue')
  editor.setText('@g: pricing policy')
  await waitFor(() => graphMenuShows('Pricing policy'), 'replacement draft fixture')
  const entriesBeforeReplacement = entries.length
  editor.handleInput('\t')
  editor.setText('Replacement draft')
  await delay(50)
  assert.equal(editor.getText(), 'Replacement draft')
  assert.equal(entries.length, entriesBeforeReplacement, 'cancel a commit if another action replaces the draft')
  editor.setText('')

  // Use Pi's real event runner and prompt builder so section changes are checked
  // after every before_agent_start handler, including the discovery guideline.
  const runner = new ExtensionRunner(loaded.extensions, loaded.runtime, directory, ctx.sessionManager, {})
  runner.setUIContext(ctx.ui, 'tui')
  const errors = []
  runner.onError(error => errors.push(error))
  const contextFiles = [{ path: path.join(directory, 'AGENTS.md'), content: [
    '# Project', '@README.md', '```md', '@not-an-import.md', '```',
    '## Project context', '[Pricing](mimir://graph/pricing)',
    '## Organisational context', '[Private](mimir://graph/private-record)',
    '[Sensitive](mimir://graph/sensitive)', '[Sensitive property](mimir://graph/sensitive-property)',
    '[Unavailable](mimir://graph/unavailable)',
    '## Conditional', 'For writing, read [Voice](mimir://graph/conditional).',
  ].join('\n') }]
  const startupRequests = requests.length
  const prepared = await runner.emitBeforeAgentStart({ messageType: 'user', prompt: 'Draft an email.' }, {
    cwd: directory, contextFiles,
  })
  const effectivePrompt = buildSystemPrompt(prepared.systemPromptOptions)
  assert.equal(prepared.systemPromptOptions.forceSystemPrompt, undefined)
  assert.match(effectivePrompt, /Only this selected record reaches the model/)
  assert.match(effectivePrompt, /# Synthetic project/)
  assert.equal(effectivePrompt.split('# Synthetic project').length, 2)
  assert.ok(!prepared.systemPromptOptions.sections.mimir_file_context.includes('not-an-import.md'))

  await writeFile(contextFiles[0].path, contextFiles[0].content)
  const readArgs = { path: 'AGENTS.md' }
  const readResult = await createReadTool(directory).execute('read-imports', readArgs)
  const patchedRead = await runner.emitToolResult({
    type: 'tool_result', toolName: 'read', toolCallId: 'read-imports', input: readArgs,
    ...readResult, isError: false,
  })
  assert.deepEqual(patchedRead.content[0], readResult.content[0])
  assert.match(patchedRead.content[1].text, /# Synthetic project/)
  assert.match(effectivePrompt, /Read mimir:\/\/graph\/<id> links directly with mimir_graph_get/)
  assert.equal(effectivePrompt.includes('Sensitive fixture text'), false)
  const automatic = prepared.systemPromptOptions.sections.mimir_instruction_graph_context
  assert.match(automatic, /# Pricing policy/)
  assert.doesNotMatch(automatic, /sourceRevision|saved-revision/)
  assert.ok(requests.slice(startupRequests).every(rpc => rpc.params.name === 'graph_context'))
  assert.equal(requests.slice(startupRequests).some(rpc => rpc.params.arguments.focusId === 'conditional'), false)
  assert.ok(notices.some(notice => /unavailable.*session can continue/.test(notice.text)))
  contextRevision = 'new-revision'
  await writeFile(path.join(directory, 'README.md'), '# Updated synthetic project\n')
  const refreshed = await runner.emitBeforeAgentStart({ messageType: 'user', prompt: 'Try again.' }, {
    cwd: directory, contextFiles,
  })
  assert.match(buildSystemPrompt(refreshed.systemPromptOptions), /Updated body/)
  assert.doesNotMatch(buildSystemPrompt(refreshed.systemPromptOptions), /new-revision/)
  assert.match(buildSystemPrompt(refreshed.systemPromptOptions), /# Updated synthetic project/)
  assert.ok(!buildSystemPrompt(refreshed.systemPromptOptions).includes('# Synthetic project'))
  assert.deepEqual(errors, [])

  failDiscovery = true
  await emit('session_start', { type: 'session_start' })
  assert.match(notices.at(-1).text, /session can continue.*mimir-refresh/)
  failDiscovery = false

  editor.setText('@READ')
  editor.handleInput('\t')
  await waitFor(() => editor.getText().includes('@README.md'), 'normal file completion')
  let submitted
  editor.onSubmit = text => { submitted = text }
  editor.setText('/he')
  editor.handleInput('\t')
  await waitFor(() => editor.render(100).join('\n').includes('Help command.'), 'normal slash completion')
  editor.handleInput('\r')
  assert.equal((submitted || editor.getText()).trim(), '/help')
  submitted = undefined
  editor.setText('/skill')
  editor.handleInput('\t')
  await waitFor(() => editor.render(100).join('\n').includes('Write an email or post.'), 'native skill completion')
  editor.handleInput('\t')
  assert.equal(editor.getText(), '/skill:writing ')
  assert.equal(submitted, undefined, 'Tab selects a skill without submission')
  editor.handleInput('Draft a reply to Anna.')
  assert.equal(editor.getText(), '/skill:writing Draft a reply to Anna.')
  assert.equal(submitted, undefined)
  console.log('Passed installed Pi completion with stable loading/empty/error geometry, preserved selection, stale keyboard/mouse rejection, coalesced input, direct graph_get, instruction context, local-file imports at startup and in read results, and native file/skill completion.')
} finally {
  if (extension && ctx) await emit('session_shutdown', { type: 'session_shutdown' })
  editor?.setText('')
  server.closeAllConnections()
  await new Promise(resolve => server.close(resolve))
  if (previousEndpoint === undefined) delete process.env.MIMIR_MCP_URL
  else process.env.MIMIR_MCP_URL = previousEndpoint
  await rm(directory, { recursive: true, force: true })
}
