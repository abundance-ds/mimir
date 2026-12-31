import { flushPromises, mount } from '@vue/test-utils'
import { afterEach, beforeEach, expect, it, vi } from 'vitest'
import { invoke } from '@tauri-apps/api/core'
import { listen } from '@tauri-apps/api/event'
import { openExternalUrl } from '../../services/externalLinks.js'
import GithubSignInPrompt from './GithubSignInPrompt.vue'

vi.mock('../../services/externalLinks.js', () => ({ openExternalUrl: vi.fn() }))

let pending, changed, wrapper
const unsubscribe = vi.fn()

beforeEach(() => {
  window.__TAURI_INTERNALS__ = {}
  pending = null
  vi.mocked(listen).mockImplementation(async (_event, handler) => {
    changed = handler
    return unsubscribe
  })
  vi.mocked(invoke).mockImplementation(async name => name === 'github_sign_in_prompt' ? pending : undefined)
})
afterEach(() => {
  wrapper?.unmount()
  delete window.__TAURI_INTERNALS__
  vi.restoreAllMocks()
  vi.clearAllMocks()
})

function show() {
  wrapper = mount(GithubSignInPrompt, { attachTo: document.body })
  return flushPromises()
}

it('keeps the code selectable and the GitHub link usable when Copy fails', async () => {
  await show()
  expect(document.querySelector('#github-device-code')).toBeNull()
  pending = { id: 'first', code: 'TEST-CODE' }
  await changed()
  await flushPromises()
  const dialog = document.querySelector('dialog[open]')
  const field = dialog.querySelector('input')
  expect(field.readOnly).toBe(true)
  expect(field.value).toBe('TEST-CODE')
  const writeText = vi.spyOn(navigator, 'clipboard', 'get').mockReturnValue({
    writeText: vi.fn().mockRejectedValue(new Error('unavailable')),
  })
  dialog.querySelector('button').click()
  await flushPromises()
  expect(writeText).toHaveBeenCalled()
  expect(dialog.textContent).toContain('type it on GitHub')
  expect(field.value).toBe('TEST-CODE')
  vi.mocked(openExternalUrl).mockRejectedValueOnce(new Error('no default browser'))
  dialog.querySelector('a').click()
  await flushPromises()
  expect(openExternalUrl).toHaveBeenCalledWith('https://github.com/login/device')
  expect(dialog.textContent).toContain('Open github.com/login/device in your browser')
  pending = null
  await changed()
  await flushPromises()
  expect(document.querySelector('#github-device-code')).toBeNull()
})

it('restores a pending prompt on startup and cancels that specific login', async () => {
  pending = { id: 'restored', code: 'ABCD-EFGH' }
  await show()
  const dialog = document.querySelector('dialog[open]')
  const copy = vi.fn().mockResolvedValue(undefined)
  vi.spyOn(navigator, 'clipboard', 'get').mockReturnValue({ writeText: copy })
  dialog.querySelector('button').click()
  await flushPromises()
  expect(copy).toHaveBeenCalledWith('ABCD-EFGH')
  expect(dialog.textContent).toContain('Code copied.')
  dialog.querySelector('footer button').click()
  await flushPromises()
  expect(invoke).toHaveBeenCalledWith('github_cancel_sign_in', { id: 'restored' })
  wrapper.unmount()
  wrapper = null
  expect(unsubscribe).toHaveBeenCalled()
})
