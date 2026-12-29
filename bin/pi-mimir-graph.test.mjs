import assert from 'node:assert/strict'
import { test } from 'node:test'
import { readFile } from 'node:fs/promises'
import {
  createGraphAutocompleteProvider, graphMentionAt, graphMentions, graphReferenceIds, registerGraphReferences,
  alwaysOnGraphReferenceIds,
} from './pi-mimir-graph.mjs'
import { registerFileReferences } from './pi-mimir-files.mjs'

const link = (id, title = id) => `[${title}](mimir://graph/${id})`
const node = (id = 'pricing', overrides = {}) => ({
  id, title: 'Pricing policy', kind: 'decision', scopeId: 'team:main',
  sourcePath: `/team/graph/${id}.md`, sourceRevision: 'revision-2', redacted: false, ...overrides,
})
const context = (id, overrides = {}) => ({
  nodes: [node(id)], markdown: `# ${id}\n\nCurrent saved content.`,
  graphRevision: 12, truncatedBodies: 0, ...overrides,
})
const currentProvider = () => ({
  triggerCharacters: ['#'],
  getSuggestions: async () => ({ items: [{ value: '@README.md', label: 'README.md' }], prefix: '@' }),
  applyCompletion: () => ({ delegated: true }),
  shouldTriggerFileCompletion: () => false,
})
const options = () => ({ signal: new AbortController().signal })

function harness({ tool, entries = [], mode = 'tui' } = {}) {
  const handlers = new Map(), notices = [], restored = [], calls = [], states = []
  const state = { provider: null }
  const pi = {
    on(name, handler) { handlers.set(name, handler) },
    appendEntry(customType, data) { entries.push({ type: 'custom', customType, data }) },
  }
  const ctx = {
    mode, hasUI: true,
    sessionManager: { getBranch: () => entries },
    ui: {
      setEditorComponent() {},
      setStatus(_key, text) { states.push(text) },
      notify(text, level) { notices.push({ text, level }) },
      setEditorText(text) { restored.push(text) },
      getEditorText() { return '' },
    },
  }
  registerGraphReferences(pi, async (name, args, signal) => {
    calls.push({ name, args, signal })
    return tool ? tool(name, args, signal)
      : name === 'graph_find' ? { items: [node()] } : context(args.focusId)
  }, (_ctx, graph) => {
    state.provider = createGraphAutocompleteProvider(currentProvider(), graph.callTool, graph)
  })
  handlers.get('session_start')({}, ctx)
  return {
    state, ctx, calls, entries, notices, restored, handlers, states,
    input: (text, extra = {}) => handlers.get('input')({ source: 'interactive', text, ...extra }, ctx),
    async complete(text = '@g:pri') {
      const result = await state.provider.getSuggestions([text], 0, text.length, options())
      return state.provider.applyCompletion([text], 0, text.length, result.items[0], result.prefix)
    },
  }
}

function attachment(text) {
  return text.split('\n\n<mimir_graph_context>\n')[1].split('\n</mimir_graph_context>')[0]
}

test('recognizes Graph queries at the cursor without taking file or command completion', () => {
  assert.deepEqual(graphMentionAt(['@g:'], 0, 3), { prefix: '@g:', query: '' })
  assert.deepEqual(graphMentionAt(['Compare @g:prîcing'], 0, 18), { prefix: '@g:prîcing', query: 'prîcing' })
  assert.deepEqual(graphMentionAt(['intro', '(@g:plan'], 1, 8), { prefix: '@g:plan', query: 'plan' })
  assert.equal(graphMentionAt(['@README.md'], 0, 10), null)
  assert.equal(graphMentionAt(['/mimir-refresh'], 0, 14), null)
  assert.equal(graphMentionAt(['me@g:example'], 0, 12), null)
  assert.deepEqual(graphMentionAt(['before @g:query after'], 0, 21), { prefix: '@g:query after', query: 'query after' })
  assert.deepEqual(graphMentionAt(['@g: pricing policy'], 0, 18), { prefix: '@g: pricing policy', query: 'pricing policy' })
  assert.deepEqual(graphMentionAt(['@g: '], 0, 4), { prefix: '@g: ', query: '' })
})

test('completion ignores code, comments, escapes, and existing links', () => {
  const examples = [
    '\\@g:query', '`@g:query', '``literal ` @g:query',
    '```text\n@g:query', '~~~\n@g:query', '    @g:query', '\t@g:query',
    '<!-- @g:query', '<!-- comment\n@g:query',
    '[label @g:query', '[label](https://example/@g:query',
    '[label @g:query](https://example.test)',
  ]
  for (const text of examples) {
    const lines = text.split('\n')
    assert.equal(graphMentionAt(lines, lines.length - 1, lines.at(-1).length), null, text)
  }
  const lines = ['```text', 'literal', '```', '@g:query']
  assert.equal(graphMentionAt(lines, 3, 8).query, 'query')
  assert.equal(graphMentionAt(['`literal` @g:query'], 0, 18).query, 'query')
})

test('finds only canonical inline Graph links in prose, in order, without duplicates', () => {
  const text = [
    link('pricing'), link('plan'), link('pricing', 'Again'),
    `\`${link('code')}\``, `!${link('image')}`, `\\${link('escaped')}`,
    `<!-- ${link('comment')} -->`, `    ${link('indent')}`,
    '```md', link('fenced'), '```',
    `[invalid](mimir://graph/Uppercase)`, `[invalid](mimir://graph/${'a'.repeat(121)})`,
    '[wrong](mimir://graph/a?query=1)', link('a'),
  ].join('\n')
  assert.deepEqual(graphReferenceIds(text), ['pricing', 'plan', 'a'])
  assert.deepEqual(graphReferenceIds(`${link('valid')}\\`), ['valid'])
})

test('quoted code cannot load Graph entries or start completion', async () => {
  const h = harness()
  const example = [
    '> ~~~md', `> ${link('quoted')}`, '> @g:example', '> ~~~',
    '  > > ```', `  > > ${link('nested')}`, '  > > ```',
  ].join('\n')
  assert.deepEqual(await h.input(example), { action: 'continue' })
  assert.equal(h.calls.length, 0)
  assert.equal(graphMentionAt(example.split('\n'), 2, 12), null)
  const text = `${example}\n> ${link('prose')}\n${link('outside')}`
  assert.deepEqual(graphReferenceIds(text), ['prose', 'outside'])
  assert.deepEqual(alwaysOnGraphReferenceIds([instructions('## Project context\n' + text)]), ['prose', 'outside'])
  // A quoted fence ends with its quote. Quoted delimiters inside plain code are literal.
  assert.deepEqual(graphReferenceIds(`> ~~~\n> ${link('literal')}\n${link('after')}`), ['after'])
  assert.deepEqual(graphReferenceIds(`~~~\n> ~~~\n${link('literal')}\n~~~`), [])
})

test('uses native Graph search with cancellation and title, kind, and scope suggestions', async () => {
  const h = harness({ tool: async () => ({ items: [
    node('pricing', { title: 'Price [A] & B\n\u001b[31m', kind: 'decision' }),
    node('private-note', { kind: 'note', scopeId: 'private:main' }),
    node('workspace-note', { scopeId: 'project:one', description: 'Local policy' }),
  ] }) })
  const result = await h.state.provider.getSuggestions(['Use @g:price'], 0, 12, options())
  assert.deepEqual(h.calls[0].args, { query: 'price', limit: 12 })
  assert.equal(h.calls[0].name, 'graph_find')
  assert.ok(h.calls[0].signal instanceof AbortSignal)
  assert.deepEqual(result.items.filter(item => item.mimirGraph).map(item => item.description), [
    'decision · Team', 'note · Private', 'decision · Workspace · Local policy',
  ])
  assert.equal(result.items[0].label.includes('\u001b'), false)
  assert.match(result.items[0].value, /Price \\\[A\\\] &amp; B/)
  assert.deepEqual(graphReferenceIds(result.items[0].value), ['pricing'])
  assert.equal(h.entries.length, 0, 'search alone must not persist a selection')
  assert.deepEqual(h.state.provider.triggerCharacters, ['#', '@', ':'])
  await h.state.provider.getSuggestions(['@g:'], 0, 3, options())
  assert.deepEqual(h.calls[1].args, { limit: 12 })
})

test('accepts the actual native summary fixture and reports older incompatible data', async () => {
  const fixture = JSON.parse(await readFile(new URL('../src-tauri/tests/fixtures/ipc/graph_query.json', import.meta.url), 'utf8'))
  const h = harness({ tool: async () => fixture })
  const result = await h.state.provider.getSuggestions(['@g:'], 0, 3, options())
  assert.equal(result.items.filter(item => item.mimirGraph).length, fixture.items.length)
  for (const item of result.items.filter(item => item.mimirGraph)) assert.ok(item.mimirGraph.sourcePath)
  for (const invalid of [null, node('Invalid-ID'), { ...node(), sourcePath: undefined }]) {
    const broken = harness({ tool: async () => ({ items: [invalid] }) })
    const response = await broken.state.provider.getSuggestions(['@g:'], 0, 3, options())
    assert.match(response.items[0].label, /incompatible.*restart Mimir/)
    assert.equal(response.items.some(item => item.mimirGraph), false)
  }
})

test('uses the same spaced-query grammar for completion and unresolved input', async () => {
  const h = harness({ tool: async () => ({ items: [] }) })
  for (const text of ['@g:woeifn', '@g: weoifn', 'Use @g: Project Alpha']) {
    const mention = graphMentionAt([text], 0, text.length)
    assert.ok(mention)
    assert.equal(graphMentions(text).at(-1).query, mention.query)
    const results = await h.state.provider.getSuggestions([text], 0, text.length, options())
    const literal = results.items.find(item => item.mimirGraphAction === 'literal')
    const completed = h.state.provider.applyCompletion([text], 0, text.length, literal, results.prefix)
    assert.deepEqual(await h.input(completed.lines[0]), { action: 'continue' })
    assert.equal(h.entries.length, 0)
  }
  await h.input('@g:pending')
  const count = h.notices.length
  await h.input('@g:pending')
  assert.equal(h.notices.length, count, 'do not repeat an unchanged unresolved-query warning')
})

test('delegates unrelated completion and handles Tab for a Graph query', async () => {
  const h = harness()
  assert.equal((await h.state.provider.getSuggestions(['@file'], 0, 5, options())).items[0].label, 'README.md')
  assert.equal(h.calls.length, 0)
  assert.deepEqual(h.state.provider.applyCompletion(['@file'], 0, 5, { value: '@file' }, '@'), { delegated: true })
  assert.equal(h.state.provider.shouldTriggerFileCompletion(['@g:'], 0, 3), true)
  assert.equal(h.state.provider.shouldTriggerFileCompletion(['@file'], 0, 5), false)
})

test('completion replaces the query, keeps surrounding text, and records source identity', async () => {
  const h = harness()
  const text = 'Before @g:pricing, after'
  const result = await h.state.provider.getSuggestions([text], 0, 13, options())
  const completed = h.state.provider.applyCompletion([text], 0, 13, result.items[0], result.prefix)
  assert.equal(completed.lines[0], `Before ${link('pricing', 'Pricing policy')}, after`)
  assert.equal(completed.cursorCol, `Before ${link('pricing', 'Pricing policy')}`.length)
  assert.deepEqual(h.entries[0].data, {
    id: 'pricing', scopeId: 'team:main', sourcePath: '/team/graph/pricing.md',
  })
  assert.equal(h.entries[0].customType, 'mimir-graph-selection')
  assert.equal((await h.complete()).lines[0], `${link('pricing', 'Pricing policy')} `)
})

test('ignores aborted and late search responses, without restoring file suggestions', async () => {
  const pending = []
  const h = harness({ tool: () => new Promise(resolve => pending.push(resolve)) })
  const abort = new AbortController()
  const first = h.state.provider.getSuggestions(['@g:old'], 0, 6, { signal: abort.signal })
  abort.abort()
  pending[0]({ items: [node('old')] })
  assert.equal(await first, null)
  const older = h.state.provider.getSuggestions(['@g:old'], 0, 6, options())
  const newer = h.state.provider.getSuggestions(['@g:new'], 0, 6, options())
  pending[2]({ items: [node('new')] })
  assert.equal((await newer).items[0].mimirGraph.id, 'new')
  pending[1]({ items: [node('old')] })
  assert.equal(await older, null)
  assert.equal(h.notices.length, 0)
})

test('shows failures and empty results with recovery actions, without using file completion', async () => {
  let fail = true
  const h = harness({ tool: async () => {
    if (fail) throw new Error('offline')
    return { items: [] }
  } })
  for (let i = 0; i < 2; i++) {
    const result = await h.state.provider.getSuggestions(['@g:query'], 0, 8, options())
    assert.match(result.items[0].label, /unavailable/)
    assert.equal(result.items[1].mimirGraphAction, 'literal')
  }
  assert.equal(h.notices.length, 0)
  fail = false
  const empty = await h.state.provider.getSuggestions(['@g:query'], 0, 8, options())
  assert.match(empty.items[0].label, /No matching Graph records/)
  assert.equal(empty.items[0].mimirGraphAction, 'retry')
  assert.equal(h.states.at(-1), empty.items[0].label)
})

test('injects fresh, deduplicated, bounded native context and preserves images', async () => {
  const h = harness()
  const completed = await h.complete()
  const images = [{ type: 'image', data: 'fixture', mimeType: 'image/png' }]
  const prompt = `Compare ${completed.lines[0]} with ${link('other')}; ${link('pricing')} again.`
  const result = await h.input(prompt, { images, streamingBehavior: 'steer' })
  assert.equal(result.action, 'transform')
  assert.equal(result.images, images)
  assert.ok(result.text.startsWith(prompt))
  assert.match(attachment(result.text), /# pricing\n\nCurrent saved content\.\n\n# other/)
  assert.doesNotMatch(result.text, /sourceRevision|graphRevision|\/team\/graph|revision-2/)
  const records = h.entries.at(-1).data
  assert.deepEqual(records.map(record => record.id), ['pricing', 'other'])
  assert.equal(records[0].sourceRevision, 'revision-2')
  assert.equal(records[0].graphRevision, 12)
  const requests = h.calls.filter(call => call.name === 'graph_context')
  assert.deepEqual(requests.map(call => call.args), [
    { focusId: 'pricing', maxNodes: 1, scopeIds: ['team:main'] },
    { focusId: 'other', maxNodes: 1 },
  ])
})

test('does not expand links inside attached record contents or unselected search results', async () => {
  const h = harness({ tool: async (name, args) => name === 'graph_find'
    ? { items: [node('pricing'), node('unselected')] }
    : context(args.focusId, { markdown: `Selected content mentions ${link('neighbor')}.` }) })
  const completed = await h.complete()
  const result = await h.input(completed.lines[0])
  assert.match(attachment(result.text), /Selected content mentions/)
  assert.deepEqual(h.entries.at(-1).data.map(record => record.id), ['pricing'])
  assert.deepEqual(h.calls.map(call => call.name), ['graph_find', 'graph_context'])
})

test('uses active-branch selection provenance after resume', async () => {
  const h = harness({ entries: [{
    type: 'custom', customType: 'mimir-graph-selection', data: {
      id: 'pricing', scopeId: 'team:main', sourcePath: '/team/graph/pricing.md',
    },
  }] })
  assert.equal((await h.input(link('pricing'))).action, 'transform')
  assert.deepEqual(h.calls[0].args.scopeIds, ['team:main'])
})

test('blocks changed source identity instead of substituting a same-id record', async () => {
  for (const changed of [{ scopeId: 'project:other' }, { sourcePath: '/other/pricing.md' }]) {
    const h = harness({ tool: async (name, args) => name === 'graph_find'
      ? { items: [node()] } : context(args.focusId, { nodes: [node('pricing', changed)] }) })
    const completed = await h.complete()
    assert.equal((await h.input(completed.lines[0])).action, 'handled')
    assert.deepEqual(h.restored, [completed.lines[0]])
    assert.match(h.notices.at(-1).text, /moved or its scope changed/)
  }
})

test('retains native sensitive-record redaction and reports shortened excerpts', async () => {
  const h = harness({ tool: async () => context('pricing', {
    nodes: [node('pricing', { redacted: true })],
    markdown: 'Sensitive record metadata and contents were redacted.',
  }) })
  const redacted = attachment((await h.input(link('pricing'))).text)
  assert.equal(h.entries.at(-1).data[0].redacted, true)
  assert.match(redacted, /redacted/)
  assert.match(h.notices[0].text, /redacted/)
  const long = harness({ tool: async () => context('pricing', { markdown: '😀'.repeat(50_000) }) })
  const full = attachment((await long.input(link('pricing'))).text)
  assert.ok(full.includes('😀'.repeat(50_000)))
  assert.doesNotMatch(full, /Truncated/)
  const nativeTruncated = harness({ tool: async () => context('pricing', { truncatedBodies: 1 }) })
  assert.match(attachment((await nativeTruncated.input(link('pricing'))).text), /Truncated/)
})

test('short entries survive and longer entries share the remaining characters in proportion', async () => {
  const bodies = { a: '😀'.repeat(5000), b: 'B'.repeat(35_000), c: 'C'.repeat(70_000) }
  const h = harness({ tool: async (_, { focusId }) => context(focusId, { markdown: bodies[focusId] }) })
  const prompt = ['c', 'b', 'a', 'c'].map(id => link(id)).join(' ')
  const result = await h.input(prompt)
  const text = attachment(result.text)
  assert.ok(Array.from(result.text.slice(prompt.length)).length <= 72_000)
  assert.ok(text.includes(bodies.a))
  assert.equal(text.match(/Truncated/g).length, 2)
  assert.ok(text.match(/B+/g).some(match => match.length > 22_000))
  assert.ok(text.match(/C+/g).some(match => match.length > 44_000))
  assert.equal(h.calls.length, 3)
})

test('stops incomplete queries and too many references without budgeting hidden paths', async () => {
  const h = harness()
  assert.equal((await h.input('Use @g:pricing')).action, 'handled')
  assert.match(h.notices.at(-1).text, /Choose a Graph result/)
  assert.equal(h.calls.length, 0)
  const many = Array.from({ length: 9 }, (_, i) => link(`entry-${i}`)).join(' ')
  assert.equal((await h.input(many)).action, 'handled')
  assert.equal(h.calls.length, 0)
  const huge = harness({ tool: async () => context('pricing', {
    nodes: [node('pricing', { sourcePath: 'x'.repeat(40_000) })],
  }) })
  assert.equal((await huge.input(link('pricing'))).action, 'transform')
})

test('does not send partial context on missing records, invalid responses, or network errors', async () => {
  const responses = [
    null, { nodes: [] }, context('wrong'), context('pricing', { nodes: [node(), node('neighbor')] }),
    context('pricing', { nodes: [{ id: 'pricing' }] }), context('pricing', { graphRevision: undefined }),
  ]
  for (const response of responses) {
    const h = harness({ tool: async () => response })
    const prompt = `Use ${link('pricing')}`
    assert.equal((await h.input(prompt)).action, 'handled')
    assert.deepEqual(h.restored, [prompt])
    assert.equal(h.calls[0].signal.aborted, true)
  }
  const h = harness({ tool: async () => { throw new Error('Mimir is offline.') } })
  assert.equal((await h.input(link('pricing'))).action, 'handled')
  assert.match(h.notices[0].text, /Prompt not sent.*offline/)
})

test('a failed request does not replace a newer draft', async () => {
  let reject
  const h = harness({ tool: () => new Promise((_resolve, fail) => { reject = fail }) })
  const pending = h.input(link('pricing'))
  h.ctx.ui.getEditorText = () => 'A newer draft'
  reject(new Error('offline'))
  assert.equal((await pending).action, 'handled')
  assert.deepEqual(h.restored, [])
  assert.match(h.notices.at(-1).text, /current draft was kept.*history/)
})

test('headless failures use stderr and never reserve stdout for diagnostics', async t => {
  const errors = []
  t.mock.method(console, 'error', text => errors.push(text))
  const h = harness({ mode: 'print', tool: async () => { throw new Error('offline') } })
  h.ctx.hasUI = false
  assert.equal((await h.input(link('pricing'))).action, 'handled')
  assert.match(errors[0], /Prompt not sent.*offline/)
  assert.deepEqual(h.restored, [])
})

test('resubmission replaces generated context with a fresh snapshot', async () => {
  let revision = 0
  const h = harness({ tool: async () => context('pricing', {
    nodes: [node('pricing', { sourceRevision: `revision-${++revision}` })],
  }) })
  const first = await h.input(`Use ${link('pricing')}`)
  const second = await h.input(first.text)
  assert.equal(second.text.split('<mimir_graph_context>').length, 2)
  assert.equal(h.entries.at(-1).data[0].sourceRevision, 'revision-2')
  assert.equal(h.calls.length, 2)
})

test('removing all references also removes their previous generated attachment', async () => {
  const h = harness()
  const first = await h.input(`Use ${link('pricing')}`)
  const edited = first.text.replace(link('pricing'), 'this proposal')
  const result = await h.input(edited)
  assert.deepEqual(result, { action: 'transform', text: 'Use this proposal', images: undefined })
  assert.equal(h.calls.length, 1)
})

test('leaves ordinary prompts, literal examples, images, and extension messages unchanged', async () => {
  const h = harness()
  for (const text of ['ordinary prompt', '`@g:example`', `\`${link('example')}\``, `!${link('image')}`]) {
    assert.deepEqual(await h.input(text), { action: 'continue' })
  }
  assert.deepEqual(await h.input(link('pricing'), { source: 'extension' }), { action: 'continue' })
  assert.equal(h.calls.length, 0)
})

test('RPC prompts get snapshots without installing terminal completion', async () => {
  const h = harness({ mode: 'rpc' })
  assert.equal(h.state.provider, null)
  assert.equal((await h.input(link('pricing'), { source: 'rpc', streamingBehavior: 'followUp' })).action, 'transform')
})

test('session replacement cancels pending input without changing the new editor', async () => {
  let finish
  const h = harness({ tool: () => new Promise(resolve => { finish = resolve }) })
  const pending = h.input(link('pricing'))
  h.handlers.get('session_shutdown')({}, h.ctx)
  h.handlers.get('session_start')({}, h.ctx)
  finish(context('pricing'))
  assert.equal((await pending).action, 'handled')
  assert.deepEqual(h.restored, [])
  assert.deepEqual(h.notices, [])
})

test('old Pi versions keep working and report the missing completion API', () => {
  const h = harness({ mode: 'rpc' })
  h.ctx.mode = 'tui'
  delete h.ctx.ui.setEditorComponent
  h.handlers.get('session_start')({}, h.ctx)
  assert.match(h.notices.at(-1).text, /Update Pi/)
})

const instructions = (content, path = '/project/AGENTS.md') => ({ path, content })
const alwaysOn = (...ids) => `## Always-on Graph context\n${ids.map(id => link(id)).join('\n')}`

function instructionHarness(tool = async (_name, args) => context(args.focusId, {
  nodes: [node(args.focusId, { redacted: false })],
})) {
  const handlers = new Map(), calls = [], notices = []
  const ctx = { hasUI: true, ui: { notify(text) { notices.push(text) } } }
  registerFileReferences({ getAllTools: () => [], on(name, handler) { handlers.set(name, handler) } }, async (name, args, signal) => {
    calls.push({ name, args, signal })
    return tool(name, args, signal)
  })
  handlers.get('session_start')({}, ctx)
  return {
    handlers, ctx, calls, notices,
    async run(contextFiles, sections = {}) {
      const event = { systemPromptOptions: { contextFiles, sections } }
      await handlers.get('before_agent_start')(event, ctx)
      return sections.mimir_instruction_graph_context || null
    },
  }
}

test('always-on references require an explicit section in Pi-loaded AGENTS.md files', () => {
  assert.deepEqual(alwaysOnGraphReferenceIds([
    instructions(link('conditional')),
    instructions(alwaysOn('skill'), '/project/skills/email/SKILL.md'),
    instructions(alwaysOn('agent'), '/project/agents/email/AGENT.md'),
    instructions(alwaysOn('claude'), '/project/CLAUDE.md'),
    instructions(alwaysOn('nested'), '/project/AGENTS.md/example.md'),
    instructions(alwaysOn('global', 'shared'), '/home/.pi/agent/AGENTS.md'),
    instructions(alwaysOn('project', 'shared')),
  ]), ['global', 'shared', 'project'])
})

test('always-on section includes nested subsections and ends at same or higher headings', () => {
  const file = instructions([
    link('before'), '## Always-on Graph context', link('first'),
    '### Nested', link('nested'), '## Writing', link('conditional'),
    '### Always-on Graph context', link('second'),
    '# Other', link('outside'), '## ALWAYS-ON GRAPH CONTEXT ##', link('last'),
  ].join('\n'))
  assert.deepEqual(alwaysOnGraphReferenceIds([file]), ['first', 'nested', 'second', 'last'])
})

test('project and organisation context load directly without an extra wrapper heading', async () => {
  const h = instructionHarness()
  const result = await h.run([instructions([
    '# Example', '## Project context', link('project'),
    '## Organisational context', link('company'),
    '## Mimir', link('on-demand'),
    '## Custom instructions', link('conditional'),
  ].join('\n'))])
  assert.match(result, /# project[\s\S]*# company/)
  assert.deepEqual(alwaysOnGraphReferenceIds([instructions([
    '## PROJECT CONTEXT ##', link('project'),
    '## Organizational context', link('company'),
    '## Other context', link('other'),
  ].join('\n'))]), ['project', 'company'])
})

test('always-on parsing ignores literal links and headings in code and comments', () => {
  assert.deepEqual(alwaysOnGraphReferenceIds([instructions([
    '```md', alwaysOn('fenced-section'), '```',
    '<!--', alwaysOn('comment-section'), '-->',
    '    ## Always-on Graph context', link('outside'),
    '## Always-on Graph context',
    `\`${link('inline')}\``, `\\${link('escaped')}`, `!${link('image')}`,
    '```md', '## Other', link('fenced-link'), '```',
    '<!-- ## Other -->', link('valid'),
  ].join('\n'))]), ['valid'])
})

test('automatic instruction context reads each id directly with safe native context and no neighbors', async () => {
  const h = instructionHarness()
  const result = await h.run([instructions(`${alwaysOn('one', 'two', 'one')}\n## Conditional\n${link('later')}`)])
  assert.deepEqual(h.calls.map(({ name, args }) => ({ name, args })), [
    { name: 'graph_context', args: { focusId: 'one', maxNodes: 1 } },
    { name: 'graph_context', args: { focusId: 'two', maxNodes: 1 } },
  ])
  assert.match(result, /# one[\s\S]*# two/)
  assert.doesNotMatch(result, /revision-2|sourcePath|graphRevision|later/)
})

test('automatic instruction context drops sensitive entries entirely, even with unsafe fixture content', async () => {
  for (const protection of [
    { redacted: true }, { kind: 'record' }, { properties: { sensitive: true } }, { redacted: undefined },
  ]) {
    const h = instructionHarness(async (_name, args) => context(args.focusId, {
      nodes: [node(args.focusId, { redacted: false, ...protection })],
      markdown: 'Sensitive content must never enter the prompt.',
    }))
    assert.equal(await h.run([instructions(alwaysOn('private'))]), null)
    assert.equal(h.calls.length, 1)
    assert.equal(h.calls[0].name, 'graph_context')
  }
})

test('unavailable, malformed, deleted, and unmounted references do not block other startup context', async () => {
  const h = instructionHarness(async (_name, args) => {
    if (args.focusId === 'missing') return { nodes: [] }
    if (args.focusId === 'malformed') return context('different')
    if (args.focusId === 'deleted' || args.focusId === 'unmounted') throw new Error('Unavailable')
    return context(args.focusId, { nodes: [node(args.focusId, { redacted: false })] })
  })
  const result = await h.run([instructions(alwaysOn('missing', 'malformed', 'deleted', 'unmounted', 'valid'))])
  assert.match(result, /# valid/)
  assert.equal(h.notices.length, 4)
  assert.ok(h.notices.every(text => text.includes('session can continue')))
})

test('automatic instruction context refreshes each run and clears removed references', async () => {
  let revision = 0
  const h = instructionHarness(async (_name, args) => context(args.focusId, {
    markdown: `Updated content ${++revision}`,
  }))
  const sections = {}
  const files = [instructions(alwaysOn('one'))]
  assert.match(await h.run(files, sections), /Updated content 1/)
  assert.match(await h.run(files, sections), /Updated content 2/)
  h.handlers.get('session_shutdown')({}, h.ctx)
  h.handlers.get('session_start')({}, h.ctx)
  assert.match(await h.run(files, sections), /Updated content 3/)
  assert.equal(await h.run([instructions(link('conditional'))], sections), null)
  assert.deepEqual(sections, {})
})

test('automatic instruction context bounds references, excerpts, and total size without stopping a run', async () => {
  const h = instructionHarness(async (_name, args) => context(args.focusId, {
    nodes: [node(args.focusId, { redacted: false })], markdown: '😀'.repeat(4000),
  }))
  const result = await h.run([instructions(alwaysOn(...Array.from({ length: 10 }, (_, i) => `entry-${i}`)))])
  assert.equal(h.calls.length, 8)
  assert.equal(Array.from(result).filter(c => c === '😀').length, 32_000)
  assert.ok(h.notices.some(text => text.includes('first eight')))
  const huge = instructionHarness(async (_name, args) => context(args.focusId, {
    markdown: 'α'.repeat(95_000),
  }))
  const large = await huge.run([instructions(alwaysOn('huge'))])
  assert.ok(Array.from(large).length <= 72_000)
  assert.match(large, /Truncated/)
})

test('a prompt snapshot replaces the same always-on entry without expanding its links', async () => {
  const h = instructionHarness()
  const event = {
    prompt: (await harness().input(link('one'))).text,
    systemPromptOptions: { contextFiles: [instructions(alwaysOn('one', 'two'))], sections: {} },
  }
  await h.handlers.get('before_agent_start')(event, h.ctx)
  assert.deepEqual(h.calls.map(call => call.args.focusId), ['two'])
})

test('session replacement cancels automatic context and cannot change the new session', async () => {
  let resolve
  const h = instructionHarness(() => new Promise(done => { resolve = done }))
  const sections = {}
  const pending = h.run([instructions(alwaysOn('old'))], sections)
  h.handlers.get('session_shutdown')({}, h.ctx)
  h.handlers.get('session_start')({}, h.ctx)
  resolve(context('old', { nodes: [node('old', { redacted: false })] }))
  assert.equal(await pending, null)
  assert.deepEqual(sections, {})
  assert.deepEqual(h.notices, [])
})

test('older Pi context APIs degrade without a startup failure', async () => {
  const h = instructionHarness()
  await h.handlers.get('before_agent_start')({ systemPrompt: 'Old Pi' }, h.ctx)
  assert.equal(h.calls.length, 0)
})
