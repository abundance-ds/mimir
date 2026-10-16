import { afterEach, describe, expect, it } from 'vitest'
import { Terminal } from '@xterm/xterm'
import { SerializeAddon } from '@xterm/addon-serialize'
import { createTerminalMouseState } from './terminalMouseState.js'

const terminals = []
afterEach(() => {
  for (const { terminal, mouse } of terminals.splice(0)) {
    mouse.dispose()
    terminal.dispose()
  }
})

function setup() {
  const terminal = new Terminal({ allowProposedApi: true })
  const serializer = new SerializeAddon()
  terminal.loadAddon(serializer)
  const mouse = createTerminalMouseState(terminal)
  const fixture = { terminal, serializer, mouse }
  terminals.push(fixture)
  return fixture
}

const write = (terminal, data) => new Promise(resolve => terminal.write(data, resolve))

async function activeEncoding(terminal) {
  const replies = []
  const subscription = terminal.onData(data => replies.push(data))
  await write(terminal, '\x1b[?1006$p\x1b[?1016$p')
  subscription.dispose()
  return replies.includes('\x1b[?1006;1$y') ? 1006
    : replies.includes('\x1b[?1016;1$y') ? 1016 : 0
}

describe('terminal mouse encoding checkpoints (real xterm)', () => {
  it.each([1006, 1016])('retains mode %s over repeated checkpoint restores', async mode => {
    let current = setup()
    // Split output and combined DEC modes must pass through xterm's parser.
    await write(current.terminal, '\x1b[?1049;1003;10')
    await write(current.terminal, `${String(mode).slice(2)}htranscript`)
    for (let index = 0; index < 3; index++) {
      const checkpoint = current.serializer.serialize() + current.mouse.serialize()
      current = setup()
      await write(current.terminal, checkpoint)
      expect(current.terminal.buffer.active.type).toBe('alternate')
      expect(current.terminal.modes.mouseTrackingMode).toBe('any')
      expect(await activeEncoding(current.terminal)).toBe(mode)
    }
  })

  it('matches xterm when encoding modes change or reset', async () => {
    const { terminal, mouse } = setup()
    for (const [sequence, expected] of [
      ['\x1b[?1006h', 1006],
      ['\x1b[?1016h', 1016],
      ['\x1b[?1006l', 0],
      ['\x1b[?1006;1016h', 1016],
      ['\x1b[?1016;1006h', 1006],
      ['\x1b[?1016l', 0],
      ['\x1b[?1006h\x1bc', 0],
      ['\x1b[?1006h\x1b[!p', 1006], // Soft reset retains mouse encoding.
    ]) {
      await write(terminal, sequence)
      expect(await activeEncoding(terminal)).toBe(expected)
      expect(mouse.serialize()).toBe(expected ? `\x1b[?${expected}h` : '')
    }
    terminal.reset()
    mouse.reset()
    expect(await activeEncoding(terminal)).toBe(0)
    expect(mouse.serialize()).toBe('')
  })
})
