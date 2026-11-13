#!/usr/bin/env node
import assert from 'node:assert/strict'
import { createRequire } from 'node:module'
const require = createRequire(import.meta.url)
const puppeteer = require(process.env.PUPPETEER_MODULE || 'puppeteer-core')
const browser = await puppeteer.launch({
  executablePath: process.env.CHROME_PATH || '/Applications/Google Chrome.app/Contents/MacOS/Google Chrome', headless: true,
})
try {
  const page = await browser.newPage()
  const errors = []
  page.on('pageerror', error => errors.push(error.message))
  await page.goto(`${process.argv[2] || 'http://127.0.0.1:1420'}/harness/review-performance.html?run`, { waitUntil: 'load' })
  await page.waitForFunction(() => window.reviewPerformance?.results || window.reviewPerformance?.error)
  const { results, error } = await page.evaluate(() => ({ results: window.reviewPerformance.results, error: window.reviewPerformance.error }))
  assert.equal(error, undefined)
  assert.deepEqual(errors, [])
  for (const result of results) {
    assert.equal(result.fullBuilds, result.fullCount ? result.count : 0)
    if (!result.fullCount) assert.ok(result.historyBytes < 2000, 'Typing history must contain edits, not full document snapshots.')
  }
  console.log(JSON.stringify(results, null, 2))
} finally { await browser.close() }
