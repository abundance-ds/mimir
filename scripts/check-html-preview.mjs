#!/usr/bin/env node
import assert from 'node:assert/strict'
import { readFile } from 'node:fs/promises'
import { createRequire } from 'node:module'
const require = createRequire(import.meta.url)
const puppeteer = require(process.env.PUPPETEER_MODULE || 'puppeteer-core')
const base = process.argv[2] || 'http://127.0.0.1:1420'
const browser = await puppeteer.launch({
  executablePath: process.env.CHROME_PATH || '/Applications/Google Chrome.app/Contents/MacOS/Google Chrome', headless: true,
})
try {
  const page = await browser.newPage()
  await page.setViewport({ width: 1000, height: 700 })
  const errors = []
  page.on('pageerror', error => errors.push(error.message))
  // Match the native asset route's CORS headers for the opaque preview frame.
  await page.setRequestInterception(true)
  page.on('request', async request => {
    const name = new URL(request.url()).pathname.split('/').at(-1)
    const types = { 'page.css': 'text/css', 'page.js': 'text/javascript', 'page.json': 'application/json' }
    if (!request.url().includes('/harness/html-preview-assets/') || !types[name]) return request.continue()
    await request.respond({ status: 200, contentType: types[name], headers: { 'Access-Control-Allow-Origin': '*' },
      body: await readFile(new URL(`../harness/html-preview-assets/${name}`, import.meta.url)) })
  })
  await page.goto(`${base}/harness/html-preview.html`, { waitUntil: 'networkidle0' })
  const position = selector => page.$eval(selector, element => ({ x: element.getBoundingClientRect().x, y: element.getBoundingClientRect().y }))
  const before = await position('[data-editor-action="render-html"]')
  const external = await position('[data-editor-action="open-in-browser"]')
  assert.equal(external.y, before.y)
  assert.ok(external.x > before.x)
  await page.click('[data-editor-action="render-html"]')
  let frame = await page.waitForFrame(frame => frame.url().startsWith('blob:'))
  await frame.waitForFunction(() => document.querySelector('#data')?.textContent.includes('local data loaded'))
  assert.equal(await frame.$eval('body', element => element.dataset.isolated), 'true')
  assert.equal(await frame.$eval('body', element => getComputedStyle(element).color), 'rgb(32, 60, 70)')
  await frame.click('#counter')
  await frame.$eval('#note', element => { element.value = 'Retain this edit' })
  await page.click('button.file-tab')
  await page.evaluate(() => { window.htmlPreviewHarness.source.content = window.htmlPreviewHarness.source.content.replace('Project report', 'Updated report') })
  await (await page.$$('button.file-tab'))[1].click()
  assert.equal(await frame.$eval('h1', element => element.textContent), 'Project report')
  assert.equal(await frame.$eval('#counter', element => element.textContent), 'Count: 1')
  assert.equal(await frame.$eval('#note', element => element.value), 'Retain this edit')
  assert.deepEqual(await position('[data-editor-action="refresh-html"]'), before)
  assert.equal(await page.$('[data-editor-action="open-in-browser"]'), null)
  const oldUrl = frame.url()
  await page.click('[data-editor-action="refresh-html"]')
  frame = await page.waitForFrame(frame => frame.url().startsWith('blob:') && frame.url() !== oldUrl)
  await frame.waitForFunction(() => document.querySelector('h1')?.textContent === 'Updated report')
  assert.equal(await frame.$eval('#counter', element => element.textContent), 'Count: 0')
  assert.equal(await frame.$eval('#note', element => element.value), 'Keep this note')
  assert.deepEqual(errors, [])
  if (process.env.SCREENSHOT_PATH) await page.screenshot({ path: process.env.SCREENSHOT_PATH })
  console.log('HTML preview: assets, scripts, isolation, page state, refresh, and header position passed.')
} finally { await browser.close() }
