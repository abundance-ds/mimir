#!/usr/bin/env node
import assert from 'node:assert/strict'
import { createRequire } from 'node:module'
import { createServer } from 'vite'

const require = createRequire(import.meta.url)
const puppeteer = require(process.env.PUPPETEER_MODULE || 'puppeteer-core')
const server = await createServer({
  server: { host: '127.0.0.1', port: 5195, strictPort: false, hmr: false }, logLevel: 'error',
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
  page.on('console', message => { if (message.type() === 'error') errors.push(message.text()) })
  await page.goto(`http://127.0.0.1:${server.httpServer.address().port}/harness/terminal-images.html${process.env.TERMINAL_IMAGE_PERFORMANCE ? '?performance' : ''}`)
  const result = await page.evaluate(() => window.terminalImageChecks)
  if (process.env.TERMINAL_IMAGE_SCREENSHOT) await page.evaluate(() => { window.keepTerminalImages = true })
  if (process.env.PI_TUI_MODULE) {
    const { TuiAltScreen, Image, Text, setCapabilities } = await import(process.env.PI_TUI_MODULE)
    setCapabilities({ images: 'kitty', trueColor: true, hyperlinks: true })
    const data = await page.evaluate(() => window.terminalImagePng)
    const output = []
    let resize
    const transport = {
      columns: 40, rows: 12, kittyProtocolActive: false,
      start(_input, onResize) { resize = onResize }, stop() {}, write(value) { output.push(value) },
      hideCursor() {}, showCursor() {}, moveBy() {}, clearLine() {}, clearFromCursor() {}, clearScreen() {},
      setTitle() {}, setProgress() {}, setProgramStatus() {},
    }
    const tui = new TuiAltScreen(transport, false)
    tui.addChild(new Text(Array.from({ length: 8 }, (_, i) => `line ${i}`).join('\n')))
    tui.addChild(new Image(data, 'image/png', { fallbackColor: text => text }, { maxWidthCells: 16 }))
    tui.addChild(new Text('after\nimage\nnext\nprompt'))
    const frames = []
    const capture = async () => {
      await new Promise(resolve => setTimeout(resolve, 70))
      frames.push({ cols: transport.columns, rows: transport.rows, output: output.splice(0).join('') })
    }
    try {
      tui.start()
      await capture()
      tui.requestRender(true)
      await capture()
      transport.rows = 6
      resize()
      await capture()
      transport.rows = 12
      resize()
      await capture()
      result.piFramePixels = await page.evaluate(frames => window.checkPiImageFrames(frames), frames)
    } finally { tui.stop() }
  }
  assert.deepEqual(errors, [])
  if (process.env.TERMINAL_IMAGE_SCREENSHOT) await page.screenshot({ path: process.env.TERMINAL_IMAGE_SCREENSHOT })
  console.log('Terminal image browser checks passed:', JSON.stringify(result, null, 2))
} finally {
  await browser?.close()
  await server.close()
}
