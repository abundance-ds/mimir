#!/usr/bin/env node
// Real keyboard input: DOM mocks do not reproduce focus loss on a keyed move.
import assert from 'node:assert/strict'
import { createRequire } from 'node:module'
import { createServer } from 'vite'

const require = createRequire(import.meta.url)
const puppeteer = require(process.env.PUPPETEER_MODULE || 'puppeteer-core')
const server = await createServer({
  server: { host: '127.0.0.1', port: 0, strictPort: false, hmr: false },
  logLevel: 'error',
})
let browser
try {
  await server.listen()
  browser = await puppeteer.launch({
    executablePath: process.env.CHROME_PATH || '/Applications/Google Chrome.app/Contents/MacOS/Google Chrome',
    headless: true,
  })
  const page = await browser.newPage()
  await page.setViewport({ width: 1200, height: 800 })
  const errors = []
  page.on('pageerror', error => errors.push(error.message))
  await page.goto(`http://127.0.0.1:${server.httpServer.address().port}/harness/activity-focus.html`)
  await page.waitForFunction(() => window.fixture?.ready)
  const ids = await page.evaluate(() => fixture.ids)
  const state = () => page.evaluate(() => ({
    received: fixture.received,
    focusedId: document.activeElement?.closest('[data-activity-surface]')?.dataset.activitySurface,
    terminalFocused: document.activeElement?.classList.contains('xterm-helper-textarea'),
    stableSurfaces: [...document.querySelectorAll('[data-activity-surface]')]
      .every((element, index) => element === fixture.surfaces[index]),
  }))

  for (let index = 0; index < 12; index++) {
    const id = ids[index % ids.length]
    const backgroundId = ids[(index + 1) % ids.length]
    const point = await page.evaluate(async id => {
      await fixture.switchTo(id)
      fixture.received.length = 0
      const rect = fixture.terminals[id].element.querySelector('.xterm-screen').getBoundingClientRect()
      return { x: rect.x + 40, y: rect.y + 20 }
    }, id)
    await page.mouse.click(point.x, point.y)
    await page.keyboard.type('a')
    await page.evaluate(id => fixture.update(id, 'status'), id)
    await page.keyboard.type('b')
    const afterStatus = await state()
    assert.deepEqual(afterStatus.received, [{ id, value: 'a' }, { id, value: 'b' }], `Input after switch ${index + 1}`)
    assert.equal(afterStatus.focusedId, id)
    assert.equal(afterStatus.terminalFocused, true)
    assert.equal(afterStatus.stableSurfaces, true)

    await page.evaluate(id => fixture.update(id, 'record'), backgroundId)
    await page.keyboard.type('c')
    const afterBackground = await state()
    assert.deepEqual(afterBackground.received, ['a', 'b', 'c'].map(value => ({ id, value })))
    assert.equal(afterBackground.focusedId, id)
    assert.equal(afterBackground.terminalFocused, true)
    assert.equal(afterBackground.stableSurfaces, true)
  }
  assert.deepEqual(errors, [])
  console.log('Passed 12 Activity switches with keyboard focus retained through active status and background record updates.')
} finally {
  await browser?.close()
  await server.close()
}
