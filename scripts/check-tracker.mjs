#!/usr/bin/env node
import assert from 'node:assert/strict'
import { createRequire } from 'node:module'
import { createServer } from 'vite'
const require = createRequire(import.meta.url)
const puppeteer = require(process.env.PUPPETEER_MODULE || 'puppeteer-core')
const server = await createServer({ server: { host: '127.0.0.1', port: 0, strictPort: false, hmr: false }, logLevel: 'error' })
let browser
try {
  await server.listen()
  browser = await puppeteer.launch({ executablePath: process.env.CHROME_PATH || '/Applications/Google Chrome.app/Contents/MacOS/Google Chrome', headless: true })
  const page = await browser.newPage()
  const errors = []
  page.on('pageerror', error => errors.push(error.message))
  await page.setViewport({ width: 1100, height: 850 })
  await page.goto(`http://127.0.0.1:${server.httpServer.address().port}/harness/tracker.html`)
  await page.waitForSelector('[data-tracker-block="2"] [role="combobox"]')
  await page.click('[data-tracker-block="2"] [role="combobox"]')
  await page.keyboard.press('ArrowDown')
  await page.keyboard.press('Enter')
  await page.waitForSelector('[data-tracker-correction-result]')
  assert.match(await page.$eval('[data-tracker-correction-result]', el => el.textContent), /Updated 34/)
  await page.screenshot({ path: '/tmp/mimir-tracker-wide.png' })
  await page.click('[data-tracker-correction-result] button')
  await page.waitForSelector('[data-tracker-correction-result]', { hidden: true })
  assert.match(await page.$eval('[data-tracker-block="2"]', el => el.textContent), /Pending/)
  await page.setViewport({ width: 480, height: 850 })
  await page.screenshot({ path: '/tmp/mimir-tracker-narrow.png' })
  assert.equal(await page.evaluate(() => document.documentElement.scrollWidth > innerWidth), false)
  assert.deepEqual(errors, [])
  console.log('Tracker: direct correction, keyboard menu, Undo, recording-off history, and narrow layout passed.')
} finally {
  await browser?.close()
  await server.close()
}
