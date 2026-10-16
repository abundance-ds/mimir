#!/usr/bin/env node
// Real xterm mouse reporting and selection; DOM mocks cannot establish that a
// full-screen CLI receives a drag but never receives a Mimir-owned link click.
import assert from 'node:assert/strict'
import { createRequire } from 'node:module'
import { createServer } from 'vite'

const require = createRequire(import.meta.url)
const puppeteer = require(process.env.PUPPETEER_MODULE || 'puppeteer-core')
const server = await createServer({
  server: { host: '127.0.0.1', port: 5185, strictPort: false, hmr: false }, logLevel: 'error',
  plugins: [{
    name: 'terminal-links-fixture',
    configureServer(server) {
      server.middlewares.use('/__terminal_links', (_request, response) => {
        response.setHeader('Content-Type', 'text/html')
        response.end('<link rel="stylesheet" href="/node_modules/@xterm/xterm/css/xterm.css"><div id="terminal"></div>')
      })
    },
  }],
})
await server.listen()
let browser
try {
  browser = await puppeteer.launch({
    executablePath: process.env.CHROME_PATH || '/Applications/Google Chrome.app/Contents/MacOS/Google Chrome',
    headless: true,
  })
  const page = await browser.newPage()
  const errors = []
  page.on('pageerror', error => errors.push(error.message))
  await page.goto(`http://127.0.0.1:${server.httpServer.address().port}/__terminal_links`)
  await page.evaluate(async () => {
    const { Terminal } = await import('/node_modules/@xterm/xterm/lib/xterm.mjs')
    const { SerializeAddon } = await import('/node_modules/@xterm/addon-serialize/lib/addon-serialize.mjs')
    const { createTerminalLinkProvider, resolveTerminalLinkTarget } = await import('/src/mimir/activities/terminalLinks.js')
    const { createTerminalLinkInteraction } = await import('/src/mimir/activities/terminalLinkInteraction.js')
    const { createTerminalMouseState } = await import('/src/mimir/activities/terminalMouseState.js')
    const { terminalBinaryBytes } = await import('/src/mimir/activities/terminalActivity.js')
    const opened = [], input = []
    let terminal
    const open = uri => opened.push(resolveTerminalLinkTarget(uri, '/work'))
    const interaction = createTerminalLinkInteraction(() => terminal, open)
    terminal = new Terminal({ cols: 60, rows: 12, allowProposedApi: true, linkHandler: interaction.linkHandler })
    terminal.open(document.querySelector('#terminal'))
    const serializer = new SerializeAddon()
    terminal.loadAddon(serializer)
    const mouseState = createTerminalMouseState(terminal)
    interaction.attach()
    terminal.registerLinkProvider(createTerminalLinkProvider(terminal, {
      baseDirectory: '/work', decorateLink: interaction.decorateLink,
      hasFile: path => path === '/work/reports/quarterly-report.html',
      onOpenFile: file => opened.push(file), onOpenUrl: open,
    }))
    terminal.onData(data => input.push(data))
    const settle = async () => { for (let i = 0; i < 3; i++) await new Promise(requestAnimationFrame) }
    const write = data => new Promise(resolve => terminal.write(data, resolve))
    const reset = async (text, mouse = true) => {
      terminal.reset()
      mouseState.reset()
      await write((mouse ? '\x1b[?1049h\x1b[?1000h\x1b[?1006h' : '') + text)
      opened.length = input.length = 0
      await settle()
    }
    const point = (column, row) => {
      const rect = terminal.element.querySelector('.xterm-screen').getBoundingClientRect()
      return { x: rect.left + (column - 0.5) * rect.width / terminal.cols, y: rect.top + (row - 0.5) * rect.height / terminal.rows }
    }
    window.fixture = { terminal, serializer, mouseState, terminalBinaryBytes, interaction, opened, input, reset, write, point, settle }
  })
  const reset = async (text, mouse = true) => {
    // Move off the old link before resetting the entire terminal model.
    const point = await page.evaluate(() => fixture.point(fixture.terminal.cols, fixture.terminal.rows))
    await page.mouse.move(point.x, point.y)
    await page.evaluate((text, mouse) => fixture.reset(text, mouse), text, mouse)
  }
  const move = async (column, row) => {
    const point = await page.evaluate((column, row) => fixture.point(column, row), column, row)
    await page.mouse.move(point.x, point.y)
    await page.evaluate(() => fixture.settle())
    return point
  }
  const click = async (column, row) => {
    await move(column, row)
    await page.mouse.down()
    await page.mouse.up()
    await page.evaluate(() => fixture.settle())
  }
  const state = () => page.evaluate(() => ({ opened: fixture.opened, input: fixture.input, selection: fixture.terminal.getSelection() }))
  const osc = (target, label) => `\x1b]8;;${target}\x1b\\${label}\x1b]8;;\x1b\\`

  await reset(osc('file:///work/My%20Notes.md', 'My Notes'))
  await click(3, 1)
  assert.equal((await state()).opened[0].path, '/work/My Notes.md')
  assert.equal((await state()).opened.length, 1)
  assert.deepEqual((await state()).input, [])

  // No pointer movement after resize: xterm has cleared its link but can
  // still cache the same mouse cell. A press must resolve the current link.
  await page.evaluate(async () => {
    fixture.terminal.resize(50, 12)
    fixture.opened.length = 0
    await fixture.settle()
  })
  await page.mouse.down()
  await page.mouse.up()
  assert.equal((await state()).opened[0]?.path, '/work/My Notes.md')
  assert.equal((await state()).opened.length, 1)
  assert.deepEqual((await state()).input, [])

  const url = 'https://example.com/quarterly-report.html'
  await reset(`${osc(url, 'quarterly-')}\r\n  ${osc(url, 'report.html')}`)
  await click(4, 2)
  assert.deepEqual((await state()).opened, [{ kind: 'url', url }])
  assert.deepEqual((await state()).input, [])

  await reset('reports/quarterly-\r\n  report.html')
  await click(5, 1)
  await click(5, 2)
  assert.deepEqual((await state()).opened.map(file => file.path), Array(2).fill('/work/reports/quarterly-report.html'))
  assert.deepEqual((await state()).input, [])

  for (const mouse of [true, false]) {
    await reset(osc('file:///work/notes.md', 'select this file label'), mouse)
    await move(2, 1)
    await page.mouse.down()
    const end = await page.evaluate(() => fixture.point(10, 1))
    await page.mouse.move(end.x, end.y, { steps: 5 })
    await page.mouse.up()
    const result = await state()
    assert.deepEqual(result.opened, [])
    if (mouse) {
      assert.ok(result.input.some(data => /^\x1b\[<0;.*M$/.test(data)), JSON.stringify(result))
      assert.ok(result.input.some(data => /^\x1b\[<0;.*m$/.test(data)), JSON.stringify(result))
    } else assert.ok(result.selection.length > 0, JSON.stringify(result))
  }

  await reset(osc('file:///work/old.md', 'old link'))
  await move(2, 1)
  await page.mouse.down()
  await page.evaluate(() => fixture.write('\r\x1b[2Knew text'))
  await page.mouse.up()
  assert.deepEqual((await state()).opened, [])
  assert.deepEqual((await state()).input, [])

  for (const cols of [24, 16, 40, 80]) {
    await page.evaluate(cols => fixture.terminal.resize(cols, 12), cols)
    await reset('See reports/quarterly-report.html\r\nnext', false)
    await click(6, 1)
    assert.equal((await state()).opened[0]?.path, '/work/reports/quarterly-report.html')
  }

  // Optional installed Pi renderer smoke. Keep it outside production/test
  // dependencies; PI_TUI_MODULE is the absolute path to pi-tui/dist/index.js.
  if (process.env.PI_TUI_MODULE) {
    const { TuiAltScreen } = await import(process.env.PI_TUI_MODULE)
    const output = [], piOpened = []
    let onInput, onResize
    const transport = {
      columns: 60, rows: 12, kittyProtocolActive: false,
      start(input, resize) { onInput = input; onResize = resize }, stop() {},
      write(data) { output.push(data) }, hideCursor() {}, showCursor() {},
      moveBy() {}, clearLine() {}, clearFromCursor() {}, clearScreen() {},
      setTitle() {}, setProgress() {}, setProgramStatus() {},
    }
    const pi = new TuiAltScreen(transport, false, undefined, {
      openUrl: target => piOpened.push(target), copySelection: async () => true,
    })
    pi.addChild({
      render: () => [...Array.from({ length: 99 }, (_, index) => `Transcript line ${index}`), osc('file:///work/My%20Notes.md', 'My Notes')],
      invalidate() {},
    })
    const pump = async () => {
      await new Promise(resolve => setTimeout(resolve, 40))
      await page.evaluate(data => fixture.write(data), output.splice(0).join(''))
      await page.evaluate(() => fixture.settle())
    }
    await reset('', false)
    await page.evaluate(() => fixture.terminal.resize(60, 12))
    await page.exposeFunction('piInput', data => onInput(data))
    await page.evaluate(() => {
      fixture.piInput = fixture.terminal.onData(data => { void window.piInput(data) })
      fixture.piBinary = fixture.terminal.onBinary(data => {
        void window.piInput(String.fromCharCode(...fixture.terminalBinaryBytes(data)))
      })
    })
    try {
      pi.start()
      await pump()
      assert.ok(pi.viewportTop > 0)
      await page.evaluate(() => fixture.terminal.input('\x1b[1;5H', true))
      await pump()
      assert.equal(pi.viewportTop, 0)
      await page.evaluate(() => fixture.terminal.input('\x1b[1;5F', true))
      await pump()
      assert.ok(pi.viewportTop > 0)
      assert.equal(pi.isFollowingOutput, true)
      for (const restore of ['fresh', 'checkpoint', 'old checkpoint']) {
        if (restore !== 'fresh') {
          await page.evaluate(async restore => {
            const checkpoint = fixture.serializer.serialize() + (restore === 'checkpoint' ? fixture.mouseState.serialize() : '')
            fixture.terminal.reset()
            fixture.mouseState.reset()
            await fixture.write(checkpoint)
            await fixture.settle()
          }, restore)
        }
        const bottom = pi.viewportTop
        await move(20, 6)
        await page.mouse.wheel({ deltaY: -120 })
        await pump()
        assert.ok(pi.viewportTop < bottom, `Pi must scroll up (${restore})`)
        const scrolled = pi.viewportTop
        // Trackpads deliver many small pixel deltas instead of wheel notches.
        for (let i = 0; i < 30; i++) await page.mouse.wheel({ deltaY: -4 })
        await pump()
        assert.ok(pi.viewportTop < scrolled, `Pi must accept small trackpad deltas (${restore})`)
        const above = pi.viewportTop
        await page.mouse.wheel({ deltaY: 120 })
        await pump()
        assert.ok(pi.viewportTop > above, `Pi must scroll down (${restore})`)
        await page.evaluate(() => fixture.terminal.input('\x1b[1;5F', true))
        await pump()
      }
      // Pi enables SGR at startup. Restore it after the legacy-checkpoint case
      // to keep the following link/drag checks on Pi's usual mouse protocol.
      await page.evaluate(() => fixture.write('\x1b[?1006h'))
      for (const cols of [60, 32, 80]) {
        transport.columns = cols
        await page.evaluate(cols => fixture.terminal.resize(cols, 12), cols)
        onResize()
        await pump()
        await move(3, 12)
        await pump()
        await click(3, 12)
        await pump()
      }
      assert.deepEqual((await state()).opened.map(file => file.path), Array(3).fill('/work/My Notes.md'))
      assert.deepEqual(piOpened, [])
      await move(2, 12)
      await page.mouse.down()
      const end = await page.evaluate(() => fixture.point(7, 12))
      await page.mouse.move(end.x, end.y, { steps: 5 })
      await page.mouse.up()
      await pump()
      assert.deepEqual(piOpened, [])
      assert.equal((await state()).opened.length, 3)
      assert.equal(pi.hasActiveSelection(), true)
      console.log('Passed installed Pi full-screen renderer checks for navigation, trackpad scrolling before/after checkpoint restore, output following, local links after resize, and drag selection.')
    } finally {
      await page.evaluate(() => { fixture.piInput.dispose(); fixture.piBinary.dispose() })
      pi.stop()
    }
  }
  assert.deepEqual(errors, [])
  console.log('Passed real-browser checks for local and wrapped hyperlinks, recovered HTML paths, single opening, CLI mouse input, drag selection, redraw, and resize.')
} finally {
  await browser?.close()
  await server.close()
}
