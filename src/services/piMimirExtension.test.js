// @vitest-environment node
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import mimirTools from '../../bin/pi-mimir-extension.ts'

// Pi supplies these editor and schema modules when loading the extension.
vi.mock('@mariozechner/pi-coding-agent', () => ({ CustomEditor: class {} }))
vi.mock('@mariozechner/pi-tui', () => ({ Editor: class {}, SelectList: class {}, getKeybindings: vi.fn(), truncateToWidth: vi.fn() }))
vi.mock('@sinclair/typebox', () => ({ Type: { Unsafe: schema => schema } }))

describe('Pi /clear command', () => {
  let commands
  let pi

  beforeEach(() => {
    commands = new Map()
    pi = {
      on: vi.fn(),
      registerCommand: vi.fn((name, command) => commands.set(name, command)),
      registerTool: vi.fn(),
    }
    vi.stubGlobal('fetch', vi.fn(() => { throw new Error('Unexpected network request') }))
    mimirTools(pi)
  })

  afterEach(() => vi.unstubAllGlobals())

  it('registers clear without replacing new or removing tool discovery', () => {
    expect(commands.get('clear')).toMatchObject({
      description: expect.stringContaining('/new'),
      handler: expect.any(Function),
    })
    expect(commands.has('new')).toBe(false)
    expect(commands.has('mimir-refresh')).toBe(true)
    expect(pi.on).toHaveBeenCalledWith('session_start', expect.any(Function))
  })

  it.each([false, true])('delegates to the native session reset (cancelled: %s)', async cancelled => {
    const newSession = vi.fn().mockResolvedValue({ cancelled })
    await commands.get('clear').handler('', { newSession })

    expect(newSession.mock.calls).toEqual([[]])
    expect(fetch).not.toHaveBeenCalled()
    expect(pi.registerTool).not.toHaveBeenCalled()
  })

  it('awaits the reset without waiting for an active response or using the old context afterward', async () => {
    let finish
    let replaced = false
    const newSession = vi.fn(() => new Promise(resolve => {
      finish = () => {
        replaced = true
        resolve({ cancelled: false })
      }
    }))
    const ctx = new Proxy({ newSession }, {
      get(target, key) {
        if (replaced) throw new Error('Session context is stale')
        if (key !== 'newSession') throw new Error(`Unexpected context access: ${String(key)}`)
        return target[key]
      },
    })
    let completed = false
    const pending = commands.get('clear').handler('', ctx).then(() => { completed = true })
    await Promise.resolve()
    expect(completed).toBe(false)
    finish()
    await pending
    expect(completed).toBe(true)
    expect(newSession).toHaveBeenCalledTimes(1)
  })

  it('lets Pi report reset errors without retrying', async () => {
    const error = new Error('Could not create session')
    const newSession = vi.fn().mockRejectedValue(error)

    await expect(commands.get('clear').handler('', { newSession })).rejects.toBe(error)
    expect(newSession).toHaveBeenCalledTimes(1)
  })
})
