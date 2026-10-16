import { afterEach, describe, expect, it, vi } from 'vitest'
import { createTerminalLinkInteraction } from './terminalLinkInteraction.js'

const disposals = []
afterEach(() => disposals.splice(0).forEach(dispose => dispose()))

function setup() {
  const element = document.createElement('div')
  const screen = document.createElement('div')
  screen.className = 'xterm-screen'
  element.append(screen)
  document.body.append(element)
  screen.getBoundingClientRect = () => ({ left: 0, top: 0, right: 800, bottom: 240, width: 800, height: 240 })
  const callbacks = {}
  const subscribe = name => callback => { callbacks[name] = callback; return { dispose: vi.fn() } }
  const terminal = {
    element, cols: 80, rows: 24, focus: vi.fn(),
    buffer: { active: { viewportY: 0 }, onBufferChange: subscribe('buffer') },
    onWriteParsed: subscribe('write'), onResize: subscribe('resize'),
  }
  const open = vi.fn()
  const interaction = createTerminalLinkInteraction(() => terminal, open)
  interaction.attach()
  const forwarded = []
  for (const name of ['mousedown', 'mousemove', 'mouseup']) {
    element.addEventListener(name, event => forwarded.push({ type: event.type, x: event.clientX }))
  }
  const range = { start: { x: 1, y: 1 }, end: { x: 30, y: 1 } }
  const send = (type, extra = {}) => screen.dispatchEvent(new MouseEvent(type, {
    clientX: 15, clientY: 5, bubbles: true, cancelable: true,
    buttons: type === 'mouseup' ? 0 : 1, ...extra,
  }))
  interaction.linkHandler.hover(null, 'file:///work/notes.md', range)
  disposals.push(() => { interaction.dispose(); element.remove() })
  return { interaction, screen, open, forwarded, send, callbacks, range }
}

describe('terminal link interaction', () => {
  it('opens a link once without sending its mouse gesture to the CLI', () => {
    const { send, open, forwarded } = setup()
    send('mousedown')
    send('mouseup')
    expect(open).toHaveBeenCalledExactlyOnceWith('file:///work/notes.md')
    expect(forwarded).toEqual([])
  })

  it('passes a drag to normal selection and suppresses xterm link activation', async () => {
    const { send, open, forwarded, interaction, screen } = setup()
    screen.addEventListener('mouseup', event => interaction.linkHandler.activate(event, 'file:///work/notes.md'))
    send('mousedown')
    send('mousemove', { clientX: 95 })
    send('mouseup', { clientX: 95 })
    expect(forwarded.map(event => event.type)).toEqual(['mousedown', 'mousemove', 'mouseup'])
    expect(forwarded[0].x).toBe(15)
    expect(open).not.toHaveBeenCalled()
    await Promise.resolve()
    send('mousedown')
    send('mouseup')
    expect(open).toHaveBeenCalledOnce()
  })

  it.each([{ shiftKey: true }, { altKey: true }, { ctrlKey: true }, { button: 2 }])('passes selection/context gestures through: %j', modifiers => {
    const { send, open, forwarded, interaction, screen } = setup()
    screen.addEventListener('mouseup', event => interaction.linkHandler.activate(event, 'file:///work/notes.md'))
    send('mousedown', modifiers)
    send('mouseup', modifiers)
    expect(forwarded.map(event => event.type)).toEqual(['mousedown', 'mouseup'])
    expect(open).not.toHaveBeenCalled()
  })

  it.each(['write', 'resize', 'buffer'])('cancels a stale click after %s', change => {
    const { send, open, forwarded, callbacks } = setup()
    send('mousedown')
    callbacks[change]()
    send('mouseup')
    expect(open).not.toHaveBeenCalled()
    expect(forwarded).toEqual([])
  })

  it('checks the link range on both press and release', () => {
    const { send, open, forwarded } = setup()
    send('mousedown', { clientY: 25 })
    send('mouseup', { clientY: 25 })
    expect(forwarded).toHaveLength(2)
    send('mousedown')
    send('mouseup', { clientY: 25 })
    expect(open).not.toHaveBeenCalled()
    expect(forwarded).toHaveLength(2)
  })

  it('uses the custom file provider activation for recovered paths', () => {
    const { interaction, range, send, open } = setup()
    const activate = vi.fn()
    const link = interaction.decorateLink({ range, text: 'reports/full-name.html', activate })
    link.hover(null, link.text)
    send('mousedown')
    send('mouseup')
    expect(activate).toHaveBeenCalledExactlyOnceWith(expect.any(MouseEvent), link.text)
    expect(open).not.toHaveBeenCalled()
  })
})
