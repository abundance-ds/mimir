import assert from 'node:assert/strict'
import { mkdtemp, mkdir, writeFile, rm, symlink } from 'node:fs/promises'
import { tmpdir } from 'node:os'
import path from 'node:path'
import test from 'node:test'
import {
  FILE_IMPORT_LIMITS, expandFileReferences, fileReferencePaths, formatFileReferences, registerFileReferences,
} from './pi-mimir-files.mjs'

async function fixture(t, entries = {}) {
  const root = await mkdtemp(path.join(tmpdir(), 'mimir-file-imports-'))
  t.after(() => rm(root, { recursive: true, force: true }))
  for (const [name, content] of Object.entries(entries)) {
    await mkdir(path.dirname(path.join(root, name)), { recursive: true })
    await writeFile(path.join(root, name), content)
  }
  return root
}
const source = (root, content, name = 'AGENTS.md') => ({ path: path.join(root, name), content })

function harness(cwd) {
  const handlers = new Map()
  const state = { reader: 'builtin:read' }
  registerFileReferences({
    on(name, handler) { handlers.set(name, handler) },
    getAllTools() { return [{ name: 'read', sourceInfo: { path: state.reader } }] },
  })
  const ctx = { cwd }
  handlers.get('session_start')({}, ctx)
  return {
    handlers, ctx, state,
    async run(sources, sections = {}) {
      await handlers.get('before_agent_start')({ systemPromptOptions: { cwd, contextFiles: sources, sections } }, ctx)
      return sections
    },
    async read(content, input = {}, extra = {}) {
      return handlers.get('tool_result')({
        toolName: 'read', input: { path: 'AGENTS.md', ...input },
        content: [{ type: 'text', text: content }], isError: false, ...extra,
      }, ctx)
    },
  }
}

test('accepts explicit inline/standalone paths, punctuation, escaped spaces, and deduplicates', () => {
  assert.deepEqual(fileReferencePaths([
    '@README.md', '- Consult @docs/_MAP.md before work.',
    'See (@docs/design.md), @docs/My\\ File.md and @README.md.',
    '@./LICENSE @/tmp/absolute.md @~/personal.md',
  ].join('\n')), ['README.md', 'docs/_MAP.md', 'docs/design.md', 'docs/My File.md', './LICENSE', '/tmp/absolute.md', '~/personal.md'])
})

test('ignores literal examples, comments, links, escaped mentions, email, Graph, and URLs', () => {
  assert.deepEqual(fileReferencePaths([
    '`@inline.md`', '`` @ticks.md ``', '```md', '@fenced.md', '```',
    '~~~', '@tilde-fence.md', '~~~', '    @indented.md', '\t@tabbed.md',
    '<!-- @comment.md -->', '<!--', '@multiline.md', '-->', '\\@escaped.md',
    'user@example.com', '"@quoted.md"', "'@single.md'", '[link](@linked.md)',
    '[@label.md](somewhere.md)', '<@angle.md>', '@g:project', '@https://example.com/doc',
    '@scope/package@version', '@glob/*.md', '@actual.md',
  ].join('\n')), ['actual.md'])
})

test('resolves imports relative to each source, including escaped spaces and nested references', async t => {
  const root = await fixture(t, {
    'README.md': '# Product', 'docs/_MAP.md': '@nested/details.md',
    'docs/nested/details.md': 'Nested details', 'docs/My File.md': 'Space in name',
  })
  const result = await expandFileReferences([source(root, '@README.md\n@docs/_MAP.md\n@docs/My\\ File.md')], { cwd: root })
  assert.deepEqual(result.files.map(file => path.relative(root, file.path)), ['README.md', 'docs/_MAP.md', 'docs/nested/details.md', 'docs/My File.md'])
  assert.equal(result.files[2].content, 'Nested details')
  assert.deepEqual(result.notices, [])
  assert.match(formatFileReferences(result), /Imported file/)
})

test('deduplicates across sources and symlinks, stops cycles without reloading source files', async t => {
  const root = await fixture(t, { 'AGENTS.md': '@a.md', 'a.md': '@b.md', 'b.md': '@a.md\n@AGENTS.md' })
  await symlink('a.md', path.join(root, 'alias.md'))
  const result = await expandFileReferences([
    source(root, '@a.md\n@alias.md\n@b.md'), source(root, '@a.md', 'CLAUDE.md'),
  ], { cwd: root })
  assert.deepEqual(result.files.map(file => path.basename(file.path)), ['a.md', 'b.md'])
  assert.deepEqual(result.notices, [])
})

test('allows internal absolute paths but rejects traversal and symlinks outside the working directory', async t => {
  const root = await fixture(t, { 'inside.md': 'Allowed' })
  const outside = await fixture(t, { 'secret.md': 'NOT AUTOMATIC CONTEXT' })
  await symlink(path.join(outside, 'secret.md'), path.join(root, 'escape.md'))
  const result = await expandFileReferences([source(root, [
    `@${path.join(root, 'inside.md')}`, `@${path.relative(root, path.join(outside, 'secret.md'))}`, '@escape.md',
  ].join('\n'))], { cwd: root })
  assert.deepEqual(result.files.map(file => file.content), ['Allowed'])
  assert.equal(result.notices.length, 2)
  assert.ok(result.notices.every(notice => notice.includes('outside the working directory')))
  assert.ok(!formatFileReferences(result).includes('NOT AUTOMATIC CONTEXT'))
})

test('missing files, directories, invalid UTF-8, and binary files do not prevent other imports', async t => {
  const root = await fixture(t, {
    'ok.md': 'Good', 'binary.bin': Buffer.from([0, 1, 2]), 'invalid.txt': Buffer.from([0xff, 0xfe]),
  })
  await mkdir(path.join(root, 'directory'))
  const result = await expandFileReferences([source(root, '@missing.md\n@directory\n@binary.bin\n@invalid.txt\n@ok.md')], { cwd: root })
  assert.deepEqual(result.files.map(file => file.content), ['Good'])
  assert.equal(result.notices.length, 4)
  assert.match(result.notices.join('\n'), /file not found/)
  assert.match(result.notices.join('\n'), /not a regular file/)
})

test('caps each file at 2000 lines, reports truncation, and does not expand omitted references', async t => {
  const root = await fixture(t, {
    'large.md': `${'line\n'.repeat(FILE_IMPORT_LIMITS.fileLines)}@omitted.md\n`,
    'omitted.md': 'Not included', 'exact.md': 'line\n'.repeat(FILE_IMPORT_LIMITS.fileLines),
  })
  const result = await expandFileReferences([source(root, '@large.md\n@exact.md')], { cwd: root })
  assert.equal(result.files.length, 2)
  assert.equal(result.files[0].lines, 2000)
  assert.equal(result.files[0].truncated, true)
  assert.equal(result.files[1].truncated, false)
  assert.match(formatFileReferences(result), /Import truncated.*Use read/)
})

test('caps total lines and unique import attempts', async t => {
  const entries = Object.fromEntries(Array.from({ length: 40 }, (_, i) => [`file-${i}.md`, 'line\n'.repeat(2000)]))
  const root = await fixture(t, entries)
  const result = await expandFileReferences([source(root, Object.keys(entries).map(name => `@${name}`).join('\n'))], { cwd: root })
  assert.equal(result.files.reduce((sum, file) => sum + file.lines, 0), 8000)
  assert.match(result.notices.join('\n'), /budget reached/)
  const missing = await expandFileReferences([source(root, Array.from({ length: 40 }, (_, i) => `@missing-${i}.md`).join('\n'))], { cwd: root })
  assert.equal(missing.notices.length, FILE_IMPORT_LIMITS.files + 1)
  assert.match(missing.notices.at(-1), /budget reached/)
})

test('caps bytes even for huge single lines and preserves complete UTF-8', async t => {
  const root = await fixture(t, {
    'wide.md': `first\n${'😀'.repeat(FILE_IMPORT_LIMITS.bytes)}\n@hidden.md`, 'hidden.md': 'No',
    'multibyte.md': `${'é'.repeat(FILE_IMPORT_LIMITS.bytes / 2 - 1)}x😀`,
  })
  const result = await expandFileReferences([source(root, '@wide.md\n@multibyte.md')], { cwd: root })
  assert.equal(result.files.length, 2)
  assert.ok(result.files.every(file => file.truncated))
  assert.equal(result.files[0].content, 'first')
  assert.equal(result.files[1].content, '')
  assert.ok(result.files.reduce((sum, file) => sum + Buffer.byteLength(file.content), 0) <= FILE_IMPORT_LIMITS.bytes)
  assert.deepEqual(result.notices, [])
})

test('caps recursion at four hops with a notice', async t => {
  const root = await fixture(t, Object.fromEntries(Array.from({ length: 6 }, (_, i) => [`level-${i}.md`, `@level-${i + 1}.md`])))
  const result = await expandFileReferences([source(root, '@level-0.md')], { cwd: root })
  assert.equal(result.files.length, 4)
  assert.match(result.notices.join('\n'), /four-level limit/)
})

test('startup refreshes file contents without changing original context files or other sections', async t => {
  const root = await fixture(t, { 'README.md': 'Version one' })
  const h = harness(root)
  const sources = [source(root, '@README.md')], saved = structuredClone(sources)
  const sections = { unrelated: 'Keep', mimir_instruction_graph_context: 'Graph' }
  await h.run(sources, sections)
  assert.match(sections.mimir_file_context, /Version one/)
  await writeFile(path.join(root, 'README.md'), 'Version two')
  await h.run(sources, sections)
  assert.match(sections.mimir_file_context, /Version two/)
  assert.ok(!sections.mimir_file_context.includes('Version one'))
  assert.deepEqual(sources, saved)
  await h.run([], sections)
  assert.deepEqual(sections, { unrelated: 'Keep', mimir_instruction_graph_context: 'Graph' })
  await h.handlers.get('before_agent_start')({ systemPrompt: 'Older Pi' }, h.ctx)
})

test('successful first-page read appends imports without changing original text, including nested codemode reads', async t => {
  const root = await fixture(t, { 'docs/guide.md': '@details.md', 'docs/details.md': 'Imported text' })
  const h = harness(root)
  const text = '# Guide\n@details.md'
  const result = await h.read(text, { path: '@docs/guide.md' }, { parentToolCallId: 'codemode-1' })
  assert.deepEqual(result.content[0], { type: 'text', text })
  assert.match(result.content[1].text, /Imported text/)
  assert.equal(Object.keys(result).join(','), 'content')
  assert.equal(await h.read('', {}, { content: result.content }), undefined)
})

test('leaves error, image, non-read, literal, and later-page results unchanged', async t => {
  const root = await fixture(t, { 'README.md': 'Private fixture' })
  const h = harness(root)
  assert.equal(await h.read('@README.md', {}, { isError: true }), undefined)
  assert.equal(await h.read('@README.md', {}, { toolName: 'bash' }), undefined)
  assert.equal(await h.read('@README.md', { offset: 2 }), undefined)
  assert.equal(await h.read('@README.md', {}, { content: [{ type: 'image', data: 'bytes' }] }), undefined)
  assert.equal(await h.read('```md\n@README.md\n```'), undefined)
  assert.equal(await h.read('No references'), undefined)
})

test('does not use local disk behind a replaced read tool or add context after cancellation', async t => {
  const root = await fixture(t, { 'README.md': 'Local host text' })
  const h = harness(root)
  h.state.reader = '/extensions/ssh.ts'
  assert.deepEqual(await h.run([source(root, '@README.md')]), {})
  assert.equal(await h.read('@README.md'), undefined)
  h.state.reader = 'builtin:read'
  const sections = {}
  const pending = h.run([source(root, '@README.md')], sections)
  h.handlers.get('session_shutdown')({}, h.ctx)
  h.handlers.get('session_start')({}, h.ctx)
  await pending
  assert.deepEqual(sections, {})
  h.ctx.signal = AbortSignal.abort()
  assert.equal(await h.read('@README.md'), undefined)
  assert.deepEqual(await h.run([source(root, '@README.md')]), {})
})

test('repository instruction imports select the README and codebase map', async () => {
  const { readFile } = await import('node:fs/promises')
  const cwd = process.cwd()
  const content = await readFile('AGENTS.md', 'utf8')
  const result = await expandFileReferences([source(cwd, content)], { cwd })
  assert.deepEqual(result.files.map(file => path.relative(cwd, file.path)), ['README.md', 'docs/_MAP.md'])
  assert.ok(result.files.every(file => !file.truncated))
  assert.deepEqual(result.notices, [])
})
