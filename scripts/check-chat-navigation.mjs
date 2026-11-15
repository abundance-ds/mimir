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
  const page = await browser.newPage(), errors = []
  page.on('pageerror', error => errors.push(error.message))
  const base = `http://127.0.0.1:${server.httpServer.address().port}/harness/chat-navigation.html`
  for (const width of [120, 280, 400]) {
    await page.setViewport({ width: 1280, height: 760 })
    await page.goto(`${base}?width=${width}`)
    await page.waitForSelector('[data-chat-room="#website"]')
    assert.equal(await page.$eval('[data-chat-unread]', element => element.textContent), '2 unread chats')
    assert(await page.$eval('[data-sidebar-navigation-scroll]', el => el.scrollWidth === el.clientWidth))
    await page.click('[data-chat-toggle]')
    assert.equal(await page.$eval('[data-chat-toggle]', el => el.getAttribute('aria-expanded')), 'false')
    assert.equal(await page.$('[data-chat-room]'), null)
    assert.equal(await page.$eval('[data-chat-unread]', el => el.getAttribute('aria-label')), '2 unread chats')
    assert(await page.$eval('[data-sidebar-navigation-scroll]', el => el.scrollWidth === el.clientWidth))
    await page.click('[data-chat-unread]')
    await page.waitForSelector('#chat-directory-search')
    await page.keyboard.press('Escape')
    assert(await page.$eval('[data-chat-unread]', el => el === document.activeElement))
    await page.click('[data-chat-toggle]')
    await page.click('[data-chat-unread]')
    await page.waitForFunction(() => document.querySelector('.room-preview')?.textContent.includes('Anna:'))
    assert.equal(await page.$$eval('[data-directory-room]', rows => rows.length), 2)
    assert.equal(await page.evaluate(() => chatFixture.calls.filter(call => call.command === 'chat_mark_read').length), 0)
    await page.keyboard.press('ArrowDown')
    assert.equal(await page.evaluate(() => document.activeElement.dataset.directoryRoom), '#website')
    await page.keyboard.press('ArrowDown')
    await page.keyboard.press('Enter')
    await page.waitForSelector('[data-chat-timeline]')
    await page.waitForFunction(() => chatFixture.chat.activeTarget === '#operations' && !chatFixture.chat.focusMessageId)
    assert.equal(await page.evaluate(() => chatFixture.graph.workspaceProjectId), 'website')
    assert.equal(await page.$eval('[data-editor-fixture]', element => element.textContent), 'Plan draft — unchanged')
    assert(await page.evaluate(() => chatFixture.calls.some(call => call.command === 'chat_messages_around' && call.args.messageId === 'operations-0')))
    assert.equal(await page.evaluate(() => chatFixture.calls.filter(call => call.command === 'chat_mark_read').length), 0)
    await page.click('[data-chat-unread]')
    await page.waitForSelector('#chat-directory-search')
    await page.keyboard.press('Escape')
    await page.waitForFunction(() => !document.querySelector('[role="dialog"]'))
    await page.click('[data-sidebar-collapse]')
    await page.click('[data-chat-rail] button')
    await page.waitForSelector('#chat-directory-search')
    await page.keyboard.press('Escape')
  }
  for (const theme of ['parchment', 'slate-contrast', 'light-contrast']) {
    await page.setViewport({ width: 1280, height: 760 })
    await page.goto(`${base}?theme=${theme}`)
    await page.waitForSelector('[data-chat-room="#website"]')
    if (process.env.CHAT_SCREENSHOT_DIR) await page.screenshot({ path: `${process.env.CHAT_SCREENSHOT_DIR}/sidebar-${theme}.png` })
    await page.click('[data-chat-toggle]')
    if (process.env.CHAT_SCREENSHOT_DIR) await page.screenshot({ path: `${process.env.CHAT_SCREENSHOT_DIR}/collapsed-${theme}.png` })
    await page.click('[data-chat-toggle]')
    await page.click('[data-chat-unread]')
    await page.waitForFunction(() => document.querySelector('.room-preview')?.textContent.includes('Anna:'))
    assert.equal(await page.$eval('html', el => el.dataset.theme), theme)
    if (process.env.CHAT_SCREENSHOT_DIR) await page.screenshot({ path: `${process.env.CHAT_SCREENSHOT_DIR}/chat-${theme}.png` })
    await page.setViewport({ width: 360, height: 560 })
    assert(await page.$eval('.chat-directory', el => {
      const box = el.getBoundingClientRect()
      return box.left >= 0 && box.right <= innerWidth && box.bottom <= innerHeight && el.scrollWidth === el.clientWidth
    }))
    if (process.env.CHAT_SCREENSHOT_DIR) await page.screenshot({ path: `${process.env.CHAT_SCREENSHOT_DIR}/narrow-${theme}.png` })
  }
  assert.deepEqual(errors, [])
  console.log('Chat navigation passed: section collapse, unread access while collapsed, keyboard selection and focus return, sidebar widths, unread previews, first unread anchor, unchanged workspace and Editor, rail, and narrow dialogs in three themes.')
} finally {
  await browser?.close()
  await server.close()
}
