import { enableAutoUnmount, flushPromises, mount } from '@vue/test-utils'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { nextTick } from 'vue'

const xterm = vi.hoisted(() => ({
  terminals: [],
  fits: [],
  serializers: [],
  linkProviders: [],
  webLinkAddons: [],
  webglAddons: [],
  failWebgl: false,
  deferWrites: false,
  pendingWriteCallbacks: [],
  proposedSize: null,
  bufferText: 'visible screen',
}))
const api = vi.hoisted(() => ({
  callback: null,
  unlisten: vi.fn(),
  attach: vi.fn(),
  checkpoint: vi.fn(),
  release: vi.fn(),
  listen: vi.fn(),
  proposeTitle: vi.fn(),
  resize: vi.fn(),
  stop: vi.fn(),
  write: vi.fn(),
}))

vi.mock('../../stores/businessGraph.js', () => ({
  useBusinessGraphStore: () => ({ loadedNodeIds: new Set() }),
}))

vi.mock('@xterm/xterm', () => ({
  Terminal: class MockTerminal {
    constructor(options) {
      this.options = { ...options }
      this.cols = 100
      this.rows = 30
      this.loadAddon = vi.fn()
      this.open = vi.fn()
      this.write = vi.fn((_value, callback) => {
        if (!callback) return
        if (xterm.deferWrites) xterm.pendingWriteCallbacks.push(callback)
        else callback()
      })
      this.resize = vi.fn((cols, rows) => {
        this.cols = cols
        this.rows = rows
      })
      this.focus = vi.fn()
      this.refresh = vi.fn()
      this.scrollToTop = vi.fn()
      this.scrollToBottom = vi.fn()
      this.scrollToLine = vi.fn()
      this.registerMarker = vi.fn(() => ({ line: 40, isDisposed: false, dispose: vi.fn() }))
      this.reset = vi.fn()
      this.dispose = vi.fn()
      this.dataDisposable = { dispose: vi.fn() }
      this.onData = vi.fn((callback) => {
        this.dataCallback = callback
        return this.dataDisposable
      })
      this.binaryDisposable = { dispose: vi.fn() }
      this.onBinary = vi.fn(callback => {
        this.binaryCallback = callback
        return this.binaryDisposable
      })
      this.parser = {
        registerCsiHandler: vi.fn(() => ({ dispose: vi.fn() })),
        registerEscHandler: vi.fn(() => ({ dispose: vi.fn() })),
      }
      this.unicode = { activeVersion: '6' }
      this.buffer = {
        onBufferChange: vi.fn(() => ({ dispose: vi.fn() })),
        active: {
          type: 'normal',
          viewportY: 0,
          baseY: 0,
          cursorY: 0,
          length: 1,
          getLine: index => (
            index === 0 ? terminalBufferLine(xterm.bufferText, this.cols) : undefined
          ),
          getNullCell: () => terminalBufferCell(),
        },
      }
      this.attachCustomKeyEventHandler = vi.fn((handler) => {
        this.customKeyHandler = handler
      })
      this.registerLinkProvider = vi.fn((provider) => {
        const disposable = { dispose: vi.fn() }
        xterm.linkProviders.push({ provider, disposable })
        return disposable
      })
      xterm.terminals.push(this)
    }
  },
}))

vi.mock('@xterm/addon-fit', () => ({
  FitAddon: class MockFitAddon {
    constructor() {
      this.fit = vi.fn()
      this.proposeDimensions = vi.fn(() => {
        const terminal = xterm.terminals.at(-1)
        return xterm.proposedSize || { cols: terminal.cols, rows: terminal.rows }
      })
      xterm.fits.push(this)
    }
  },
}))

vi.mock('@xterm/addon-serialize', () => ({
  SerializeAddon: class MockSerializeAddon {
    constructor() {
      this.serialize = vi.fn(() => 'serialized terminal')
      xterm.serializers.push(this)
    }
  },
}))

vi.mock('@xterm/addon-web-links', () => ({
  WebLinksAddon: class MockWebLinksAddon {
    constructor(handler) {
      this.handler = handler
      xterm.webLinkAddons.push(this)
    }
  },
}))

vi.mock('@xterm/addon-webgl', () => ({
  WebglAddon: class MockWebglAddon {
    constructor() {
      if (xterm.failWebgl) throw new Error('WebGL2 unavailable')
      this.dispose = vi.fn()
      this.contextLossDisposable = { dispose: vi.fn() }
      this.onContextLoss = vi.fn((callback) => {
        this.contextLossCallback = callback
        return this.contextLossDisposable
      })
      xterm.webglAddons.push(this)
    }
  },
}))

vi.mock('@xterm/addon-unicode11', () => ({
  Unicode11Addon: class MockUnicode11Addon {},
}))

vi.mock('../../services/activities.js', () => ({
  attachTerminalActivity: api.attach,
  checkpointTerminalActivity: api.checkpoint,
  listenToActivityEvents: api.listen,
  proposeActivityTitle: api.proposeTitle,
  releaseTerminalActivity: api.release,
  resizeActivity: api.resize,
  stopActivity: api.stop,
  writeActivity: api.write,
}))

const dataDir = vi.hoisted(() => ({ get: vi.fn() }))
const images = vi.hoisted(() => ({
  snapshot: vi.fn(), restore: vi.fn(), canCheckpoint: vi.fn(), dispose: vi.fn(),
}))
vi.mock('./terminalImages.js', () => ({
  XTERM_VERSION: '6.1.0-beta.337',
  createTerminalImages: () => images,
}))
vi.mock('../../services/dataDir.js', () => ({
  getDataDir: dataDir.get,
}))

const externalLinks = vi.hoisted(() => ({ open: vi.fn() }))
vi.mock('../../services/externalLinks.js', () => ({
  openExternalUrl: externalLinks.open,
}))

import TerminalActivity from './TerminalActivity.vue'

const agent = {
  id: 'agent:one',
  kind: 'agent',
  title: 'Codex',
  titleSource: 'launcher',
  workspacePath: '/workspace',
  status: 'working',
  host: { type: 'pty', resumeStrategy: 'codex' },
  launch: { cwd: '/workspace' },
  session: { cliSessionId: '11111111-1111-4111-8111-111111111111' },
}

let resizeObservers
let rafCallbacks
let nextRafId

// Unmount starts a final asynchronous checkpoint. Finish it before the next
// test resets the shared native mocks.
enableAutoUnmount(unmount => afterEach(async () => {
  unmount()
  await flushPromises()
}))

beforeEach(() => {
  images.snapshot.mockReset().mockResolvedValue(null)
  images.restore.mockReset().mockResolvedValue()
  images.canCheckpoint.mockReset().mockReturnValue(true)
  images.dispose.mockReset()
  vi.clearAllMocks()
  xterm.terminals.length = 0
  xterm.fits.length = 0
  xterm.serializers.length = 0
  xterm.linkProviders.length = 0
  xterm.webLinkAddons.length = 0
  xterm.webglAddons.length = 0
  xterm.failWebgl = false
  xterm.deferWrites = false
  xterm.pendingWriteCallbacks.length = 0
  xterm.proposedSize = null
  xterm.bufferText = 'visible screen'
  api.callback = null
  api.listen.mockImplementation(async (callback) => {
    api.callback = callback
    return api.unlisten
  })
  api.attach.mockResolvedValue(snapshot())
  api.proposeTitle.mockResolvedValue({
    ...agent,
    title: 'Restore Activity titles',
    titleSource: 'provisional',
  })
  api.checkpoint.mockResolvedValue({ revision: 1, throughSequence: 2 })
  api.release.mockResolvedValue(true)
  api.resize.mockResolvedValue()
  api.stop.mockResolvedValue()
  api.write.mockResolvedValue()
  externalLinks.open.mockResolvedValue()
  dataDir.get.mockResolvedValue('/Users/test/.mimir')

  resizeObservers = []
  vi.stubGlobal('ResizeObserver', class ResizeObserver {
    constructor(callback) {
      this.callback = callback
      this.observe = vi.fn()
      this.disconnect = vi.fn()
      resizeObservers.push(this)
    }
  })

  rafCallbacks = new Map()
  nextRafId = 0
  vi.stubGlobal('requestAnimationFrame', vi.fn((callback) => {
    const id = ++nextRafId
    rafCallbacks.set(id, callback)
    return id
  }))
  vi.stubGlobal('cancelAnimationFrame', vi.fn((id) => rafCallbacks.delete(id)))
  vi.spyOn(HTMLElement.prototype, 'getBoundingClientRect').mockReturnValue({
    width: 640,
    height: 480,
    top: 0,
    left: 0,
    right: 640,
    bottom: 480,
    x: 0,
    y: 0,
    toJSON() {},
  })
})

function snapshot(overrides = {}) {
  return {
    record: { ...agent },
    runId: 'run-1',
    ownerId: 'owner',
    leaseGeneration: 1,
    checkpoint: null,
    revision: 0,
    baseSequence: 0,
    firstSequence: 1,
    lastSequence: 2,
    truncated: false,
    cols: 100,
    rows: 30,
    events: [
      { type: 'output', sequence: 1, bytes: [0xf0, 0x9f] },
      { type: 'output', sequence: 2, bytes: [0x99, 0x82] },
    ],
    live: true,
    ...overrides,
  }
}

function render(props = {}, { stubTeleport = true } = {}) {
  const stubs = {
    IconPlayerPause: true,
    IconPlayerStop: true,
    IconRefresh: true,
    IconX: true,
  }
  if (stubTeleport) stubs.Teleport = true

  return mount(TerminalActivity, {
    props: { activity: agent, active: true, ...props },
    global: {
      stubs,
    },
  })
}

async function initialize(wrapper = render()) {
  await flushPromises()
  flushRaf()
  await flushPromises()
  await nextTick()
  return wrapper
}

function flushRaf() {
  const callbacks = [...rafCallbacks.values()]
  rafCallbacks.clear()
  for (const callback of callbacks) callback(performance.now())
}

function terminalBufferLine(text, columns) {
  return {
    isWrapped: false,
    length: columns,
    translateToString: () => text,
    getCell(index, cell) {
      cell.chars = index < text.length ? text[index] : ''
      cell.width = 1
      return cell
    },
  }
}

function terminalBufferCell() {
  return {
    chars: '',
    width: 1,
    getChars() {
      return this.chars
    },
    getWidth() {
      return this.width
    },
  }
}

function writtenBytes(terminal) {
  return terminal.write.mock.calls.map(([bytes]) => Array.from(bytes))
}

describe('TerminalActivity', () => {
  it('queues workbench entry focus until xterm is ready', async () => {
    const wrapper = render()

    expect(wrapper.vm.focusEntry()).toBe(false)
    await initialize(wrapper)

    expect(xterm.terminals[0].focus).toHaveBeenCalled()
    expect(wrapper.vm.focusEntry()).toBe(true)
  })

  it('subscribes before restore and replays raw bytes without decoding', async () => {
    const order = []
    api.listen.mockImplementationOnce(async (callback) => {
      order.push('listen')
      api.callback = callback
      return api.unlisten
    })
    api.attach.mockImplementationOnce(async () => {
      order.push('attach')
      return snapshot()
    })
    const wrapper = await initialize()

    expect(order).toEqual(['listen', 'attach'])
    const terminal = xterm.terminals[0]
    expect(writtenBytes(terminal)).toEqual([[0xf0, 0x9f, 0x99, 0x82]])
    expect(terminal.open.mock.invocationCallOrder[0])
      .toBeLessThan(terminal.write.mock.invocationCallOrder[0])
    expect(wrapper.emitted('ready')[0][0]).toMatchObject({ activityId: 'agent:one' })
    expect(xterm.terminals[0].loadAddon).toHaveBeenCalledTimes(5)
    expect(xterm.terminals[0].unicode.activeVersion).toBe('11')
    expect(xterm.terminals[0].options).toMatchObject({
      fontWeight: '400',
      fontWeightBold: '600',
      lineHeight: 1.15,
      minimumContrastRatio: 3,
    })
    // The Unicode 11 addon throws at load time without the proposed API flag.
    expect(xterm.terminals[0].options.allowProposedApi).toBe(true)
    expect(wrapper.get('[data-terminal-surface]').attributes('data-renderer')).toBe('webgl')
  })

  it('routes detected and OSC 8 web links through the external opener', async () => {
    await initialize()
    const terminal = xterm.terminals[0]

    expect(terminal.registerLinkProvider).toHaveBeenCalledOnce()
    xterm.webLinkAddons[0].handler(new MouseEvent('click'), 'https://example.com/addon')
    terminal.options.linkHandler.activate(new MouseEvent('click'), 'https://example.com/osc8')
    await flushPromises()

    expect(externalLinks.open).toHaveBeenNthCalledWith(1, 'https://example.com/addon')
    expect(externalLinks.open).toHaveBeenNthCalledWith(2, 'https://example.com/osc8')
  })

  it('opens OSC 8 file targets in the editor, including labels with spaces', async () => {
    const wrapper = await initialize()
    const handler = xterm.terminals[0].options.linkHandler
    expect(handler.allowNonHttpProtocols).toBe(true)
    handler.activate(new MouseEvent('click'), 'file:///workspace/My%20Notes.md#L12C3')
    handler.activate(new MouseEvent('click'), 'docs/report.html')
    expect(wrapper.emitted('open-file').map(([file]) => ({ path: file.path, line: file.line })))
      .toEqual([{ path: '/workspace/My Notes.md', line: 12 }, { path: '/workspace/docs/report.html', line: null }])
    expect(externalLinks.open).not.toHaveBeenCalled()
    handler.activate(new MouseEvent('click'), 'javascript:alert(1)')
    expect(wrapper.emitted('diagnostic').at(-1)[0]).toContain('unsupported or invalid')
    expect(wrapper.emitted('open-file')).toHaveLength(2)
  })

  it('updates and restores terminal contrast and palette without reattaching the session', async () => {
    const root = document.documentElement
    const before = root.getAttribute('style')
    const wrapper = await initialize()
    const terminal = xterm.terminals[0]
    const originalTheme = { ...terminal.options.theme }
    try {
      root.style.setProperty('--terminal-minimum-contrast', '7')
      root.style.setProperty('--terminal-blue', '#9dceff')
      root.style.setProperty('--terminal-selection', '#265448')
      await vi.waitFor(() => {
        expect(terminal.options.minimumContrastRatio).toBe(7)
        expect(terminal.options.theme.blue).toBe('#9dceff')
        expect(terminal.options.theme.selectionBackground).toBe('#265448')
      })

      if (before === null) root.removeAttribute('style')
      else root.setAttribute('style', before)
      await vi.waitFor(() => {
        expect(terminal.options.minimumContrastRatio).toBe(3)
        expect(terminal.options.theme).toEqual(originalTheme)
      })
      expect(api.attach).toHaveBeenCalledTimes(1)
    } finally {
      wrapper.unmount()
      if (before === null) root.removeAttribute('style')
      else root.setAttribute('style', before)
    }
  })

  it('opens detected and OSC 8 Graph links through the Workbench event', async () => {
    xterm.bufferText = 'mimir://graph/issue-1787176211-88fe'
    const wrapper = await initialize()
    const links = await new Promise(resolve => (
      xterm.linkProviders[0].provider.provideLinks(1, resolve)
    ))
    links[0].activate(new MouseEvent('click'), links[0].text)
    xterm.terminals[0].options.linkHandler.activate(new MouseEvent('click'), 'mimir://graph/jon')
    expect(wrapper.emitted('open-graph-node')).toEqual([
      ['issue-1787176211-88fe'], ['jon'],
    ])
    expect(externalLinks.open).not.toHaveBeenCalled()
    expect(wrapper.emitted('open-file')).toBeUndefined()
  })

  it('resolves a home-relative file from the native data directory', async () => {
    xterm.bufferText = '~/Desktop/project/src/App.vue:42'
    const wrapper = await initialize()
    const links = await new Promise(resolve => (
      xterm.linkProviders[0].provider.provideLinks(1, resolve)
    ))

    links[0].activate(new MouseEvent('click'), links[0].text)

    expect(dataDir.get).toHaveBeenCalled()
    expect(wrapper.emitted('open-file').at(-1)).toEqual([{
      kind: 'file',
      text: '~/Desktop/project/src/App.vue:42',
      path: '/Users/test/Desktop/project/src/App.vue',
      line: 42,
      column: null,
      start: 0,
      end: 32,
    }])
  })

  it('starts when the data directory is unavailable', async () => {
    dataDir.get.mockRejectedValueOnce(new Error('Data directory unavailable'))

    const wrapper = await initialize()

    expect(xterm.terminals).toHaveLength(1)
    expect(wrapper.emitted('surface-error')).toBeUndefined()
  })

  it('reports a web-link open failure without marking the Activity as failed', async () => {
    externalLinks.open.mockRejectedValueOnce(new Error('No browser is available.'))
    const wrapper = await initialize()

    xterm.webLinkAddons[0].handler(new MouseEvent('click'), 'https://example.com')
    await flushPromises()

    expect(wrapper.emitted('diagnostic').at(-1)).toEqual([
      'Could not open the link: No browser is available.',
    ])
    expect(wrapper.emitted('surface-error')).toBeUndefined()
  })

  it('falls back to the DOM renderer after WebGL context loss', async () => {
    const wrapper = await initialize()
    const addon = xterm.webglAddons[0]

    addon.contextLossCallback()
    await nextTick()

    expect(addon.contextLossDisposable.dispose).toHaveBeenCalledOnce()
    expect(addon.dispose).toHaveBeenCalledOnce()
    expect(wrapper.get('[data-terminal-surface]').attributes('data-renderer')).toBe('dom')
  })

  it('keeps the DOM renderer when WebGL cannot initialize', async () => {
    xterm.failWebgl = true

    const wrapper = await initialize()

    expect(xterm.terminals[0].loadAddon).toHaveBeenCalledTimes(4)
    expect(xterm.webglAddons).toHaveLength(0)
    expect(wrapper.get('[data-terminal-surface]').attributes('data-renderer')).toBe('dom')
    expect(wrapper.find('[data-terminal-error]').exists()).toBe(false)
  })

  it('keeps process controls and leaves identity chrome to the shared pane header', async () => {
    const wrapper = await initialize()

    expect(wrapper.find('header').exists()).toBe(false)
    expect(wrapper.text()).not.toContain('Agent session')
    expect(wrapper.text()).not.toContain('/workspace')
    expect(wrapper.get('[data-terminal-controls]').attributes('aria-label')).toBe('Codex process controls')
    expect(wrapper.find('[data-terminal-paste]').exists()).toBe(false)
    expect(wrapper.find('[data-terminal-stop]').exists()).toBe(false)
    expect(wrapper.find('[data-terminal-interrupt]').exists()).toBe(false)
  })

  it('explains an automatic resume failure without asking for another Resume click', async () => {
    const interrupted = {
      ...agent,
      status: 'interrupted',
      error: 'Automatic resume failed: provider session unavailable',
    }
    api.attach.mockResolvedValueOnce(snapshot({
      record: interrupted,
      live: false,
    }))

    const wrapper = await initialize(render({ activity: interrupted }))

    expect(wrapper.get('[data-terminal-error]').text()).toContain('provider session unavailable')
    expect(wrapper.find('[data-terminal-restart]').exists()).toBe(false)
    expect(wrapper.find('[data-terminal-interrupt]').exists()).toBe(false)
    expect(wrapper.find('[data-terminal-stop]').exists()).toBe(false)

    await wrapper.get('[data-terminal-error-dismiss]').trigger('click')
    expect(wrapper.find('[data-terminal-error]').exists()).toBe(false)
  })

  it('places active process controls in the shared Activity header target', async () => {
    const target = document.createElement('div')
    target.dataset.paneActions = 'activity'
    document.body.append(target)
    const wrapper = await initialize(render({}, { stubTeleport: false }))

    expect(target.querySelector('[data-terminal-controls]')).not.toBeNull()
    expect(target.querySelector('[data-terminal-stop]')).toBeNull()
    expect(target.querySelector('[data-terminal-interrupt]')).toBeNull()

    await wrapper.setProps({ active: false })
    expect(target.querySelector('[data-terminal-controls]')).toBeNull()

    wrapper.unmount()
    target.remove()
  })

  it('queues hydration output, filters by id, and removes replay duplicates', async () => {
    let resolveAttachment
    api.attach.mockReturnValueOnce(new Promise((resolve) => {
      resolveAttachment = resolve
    }))
    const wrapper = render()
    await flushPromises()
    api.callback({ type: 'output', activityId: 'other', sequence: 3, bytes: [99] })
    api.callback({ type: 'output', activityId: 'agent:one', sequence: 3, bytes: [3] })
    resolveAttachment(snapshot())
    await initialize(wrapper)

    expect(writtenBytes(xterm.terminals[0])).toEqual([
      [0xf0, 0x9f, 0x99, 0x82],
      [3],
    ])
    api.callback({ type: 'output', activityId: 'agent:one', sequence: 2, bytes: [2] })
    expect(xterm.terminals[0].write).toHaveBeenCalledTimes(2)
  })

  it('advances checkpoint progress only after xterm finishes each asynchronous write', async () => {
    xterm.deferWrites = true
    api.attach.mockResolvedValueOnce(snapshot({
      events: [{ type: 'output', sequence: 1, bytes: [1] }],
      lastSequence: 1,
    }))
    const wrapper = render()
    await flushPromises()

    api.callback({ type: 'output', activityId: 'agent:one', sequence: 2, bytes: [2] })
    api.callback({
      type: 'exit',
      activityId: 'agent:one',
      exit: { reason: 'completed', code: 0 },
      record: { ...agent, status: 'done' },
    })
    expect(api.checkpoint).not.toHaveBeenCalled()

    xterm.pendingWriteCallbacks.shift()()
    await flushPromises()
    expect(api.checkpoint).not.toHaveBeenCalled()
    expect(xterm.pendingWriteCallbacks).toHaveLength(1)

    xterm.pendingWriteCallbacks.shift()()
    await flushPromises()
    expect(api.checkpoint).toHaveBeenCalledWith(expect.objectContaining({
      throughSequence: 2,
      baseRevision: 0,
    }))
    wrapper.unmount()
    await flushPromises()
  })

  it('coalesces exit and teardown checkpoints while xterm finishes a write', async () => {
    const wrapper = await initialize()
    xterm.deferWrites = true

    api.callback({ type: 'output', activityId: 'agent:one', sequence: 3, bytes: [3] })
    await flushPromises()
    expect(xterm.pendingWriteCallbacks).toHaveLength(1)
    api.callback({
      type: 'exit',
      activityId: 'agent:one',
      exit: { reason: 'completed', code: 0 },
      record: { ...agent, status: 'done' },
    })
    wrapper.unmount()

    expect(api.checkpoint).not.toHaveBeenCalled()
    xterm.pendingWriteCallbacks.shift()()
    await flushPromises()

    expect(api.checkpoint).toHaveBeenCalledTimes(1)
    expect(api.checkpoint).toHaveBeenCalledWith(expect.objectContaining({
      throughSequence: 3,
      baseRevision: 0,
    }))
  })

  it('restores a checkpoint at its original size before ordered resize and output events', async () => {
    api.attach.mockResolvedValueOnce(snapshot({
      checkpoint: {
        revision: 4,
        throughSequence: 5,
        cols: 80,
        rows: 24,
        formatVersion: 1,
        engineVersion: '6.0.0',
        unicodeVersion: '11',
        data: '\u001b[2Jrestored',
      },
      revision: 4,
      baseSequence: 5,
      firstSequence: 6,
      lastSequence: 7,
      events: [
        { type: 'resize', sequence: 6, cols: 132, rows: 42 },
        { type: 'output', sequence: 7, bytes: [65] },
      ],
    }))

    await initialize()
    const terminal = xterm.terminals[0]
    expect(terminal.resize.mock.calls[0]).toEqual([80, 24])
    expect(terminal.resize.mock.calls[1]).toEqual([132, 42])
    expect(terminal.write.mock.calls[0][0]).toBe('\u001b[2Jrestored')
    expect(Array.from(terminal.write.mock.calls[1][0])).toEqual([65])
  })

  it('restores image state before replaying later output', async () => {
    let finishRestore
    images.restore.mockImplementationOnce(() => new Promise(resolve => { finishRestore = resolve }))
    const imageState = { images: [], uploads: [], cells: [], links: [] }
    api.attach.mockResolvedValueOnce(snapshot({
      checkpoint: { formatVersion: 2, cols: 80, rows: 24, throughSequence: 5,
        data: JSON.stringify({ text: 'screen', images: imageState }) },
      baseSequence: 5,
      events: [{ type: 'output', sequence: 6, bytes: [65] }],
    }))
    const wrapper = render()
    await flushPromises()
    expect(images.restore).toHaveBeenCalledWith(imageState)
    expect(xterm.terminals[0].write.mock.calls.map(call => call[0])).toEqual(['screen'])
    finishRestore()
    await initialize(wrapper)
    expect(writtenBytes(xterm.terminals[0]).at(-1)).toEqual([65])
  })

  it('holds output and resize at one checkpoint boundary while encoding images', async () => {
    vi.useFakeTimers({ toFake: ['setTimeout', 'clearTimeout'] })
    let finishSnapshot
    const wrapper = await initialize()
    images.snapshot.mockImplementationOnce(() => new Promise(resolve => { finishSnapshot = resolve }))
    vi.advanceTimersByTime(800)
    await flushPromises()
    const terminal = xterm.terminals[0]
    const writes = terminal.write.mock.calls.length
    api.callback({ type: 'resize', activityId: agent.id, sequence: 3, cols: 60, rows: 20 })
    api.callback({ type: 'output', activityId: agent.id, sequence: 4, bytes: [65] })
    await flushPromises()
    expect(terminal.write).toHaveBeenCalledTimes(writes)
    expect(terminal.resize).not.toHaveBeenCalledWith(60, 20)
    finishSnapshot({ images: [], uploads: [], cells: [], links: [] })
    await flushPromises()
    expect(api.checkpoint).toHaveBeenCalledWith(expect.objectContaining({ throughSequence: 2, cols: 100, rows: 30, formatVersion: 2 }))
    expect(terminal.resize).toHaveBeenCalledWith(60, 20)
    expect(writtenBytes(terminal).at(-1)).toEqual([65])
    wrapper.unmount()
    await flushPromises()
    vi.useRealTimers()
  })

  it('keeps the raw tail while an image transmission is incomplete', async () => {
    vi.useFakeTimers({ toFake: ['setTimeout', 'clearTimeout'] })
    images.canCheckpoint.mockReturnValue(false)
    const wrapper = await initialize()
    vi.advanceTimersByTime(800)
    await flushPromises()
    expect(api.checkpoint).not.toHaveBeenCalled()
    images.canCheckpoint.mockReturnValue(true)
    api.callback({ type: 'output', activityId: agent.id, sequence: 3, bytes: [65] })
    await flushPromises()
    vi.advanceTimersByTime(800)
    await flushPromises()
    expect(api.checkpoint).toHaveBeenCalledWith(expect.objectContaining({ throughSequence: 3 }))
    wrapper.unmount()
    await flushPromises()
    vi.useRealTimers()
  })

  it('reports agent attention without obscuring the terminal and renders authoritative exit state', async () => {
    const wrapper = await initialize()
    api.callback({
      type: 'status',
      activityId: 'agent:one',
      status: 'done',
    })
    await nextTick()
    expect(wrapper.find('[data-terminal-stop]').exists()).toBe(false)
    expect(wrapper.find('[data-terminal-restart]').exists()).toBe(false)

    api.callback({
      type: 'status',
      activityId: 'agent:one',
      status: 'needs-input',
      needsInputIsBlocking: true,
    })
    await nextTick()

    expect(wrapper.find('[data-terminal-attention]').exists()).toBe(false)
    expect(wrapper.emitted('status')).toBeUndefined()

    api.callback({
      type: 'exit',
      activityId: 'agent:one',
      exit: { reason: 'completed', code: 0 },
      record: { ...agent, status: 'done' },
    })
    await nextTick()
    const resume = wrapper.get('[data-terminal-restart]')
    expect(resume.exists()).toBe(true)
    expect(resume.attributes('data-resume-emphasis')).toBe('accent')
    expect(resume.classes()).toContain('bg-accent-soft')
    expect(resume.classes()).toContain('text-accent')
    expect(wrapper.emitted('exit')).toHaveLength(1)
    expect(wrapper.emitted('restart-ready')[0][0]).toMatchObject({
      activityId: 'agent:one',
    })
  })

  it('sends exact UTF-8 input in arrival order', async () => {
    let releaseFirst
    api.write
      .mockImplementationOnce(() => new Promise((resolve) => {
        releaseFirst = resolve
      }))
      .mockResolvedValueOnce()
    await initialize()
    const terminal = xterm.terminals[0]

    terminal.dataCallback('🙂')
    terminal.dataCallback('é')
    await flushPromises()
    expect(api.write).toHaveBeenCalledTimes(1)
    expect(Array.from(api.write.mock.calls[0][1])).toEqual([240, 159, 153, 130])

    releaseFirst()
    await flushPromises()
    expect(api.write).toHaveBeenCalledTimes(2)
    expect(Array.from(api.write.mock.calls[1][1])).toEqual([195, 169])
  })

  it('blocks input during restoration and reports the first later user interaction', async () => {
    const wrapper = await initialize(render({ restoring: true }))
    const terminal = xterm.terminals[0]

    terminal.dataCallback('blocked')
    terminal.binaryCallback('\x1b[M`!!')
    await flushPromises()
    expect(api.write).not.toHaveBeenCalled()
    expect(wrapper.vm.focusEntry()).toBe(false)

    await wrapper.setProps({ restoring: false })
    terminal.dataCallback('ready')
    terminal.dataCallback('\r')
    await flushPromises()

    expect(api.write).toHaveBeenCalledTimes(2)
    expect(wrapper.emitted('activity-input')).toEqual([[
      { activityId: 'agent:one' },
    ]])
  })

  it('forwards binary mouse reports as exact bytes in the same input queue', async () => {
    const wrapper = await initialize()
    const terminal = xterm.terminals[0]
    terminal.dataCallback('é')
    terminal.binaryCallback('\x1b[M`\u00c8\u00ff')
    terminal.dataCallback('a')
    await flushPromises()

    expect(api.write.mock.calls.map(([, bytes]) => Array.from(bytes))).toEqual([
      [195, 169], [27, 91, 77, 96, 200, 255], [97],
    ])
    expect(wrapper.emitted('activity-input')).toBeUndefined()
    await wrapper.setProps({ activity: { ...agent, status: 'done', session: { ...agent.session, exit: { reason: 'completed' } } } })
    terminal.binaryCallback('\x1b[M`!!')
    await flushPromises()
    expect(api.write).toHaveBeenCalledTimes(3)
  })

  it('reports a pasted carriage return as a submitted user interaction', async () => {
    const wrapper = await initialize()

    await wrapper.vm.pasteText('continue\r')
    await flushPromises()

    expect(wrapper.emitted('activity-input')).toEqual([[
      { activityId: 'agent:one' },
    ]])
  })

  it.each(['codex', 'claude', 'pi', 'gemini'])(
    'proposes a first-prompt title through the shared terminal path for %s',
    async (launcherId) => {
      await initialize(render({
        activity: {
          ...agent,
          title: launcherId,
          source: { launcherId },
        },
      }))
      const terminal = xterm.terminals[0]

      terminal.dataCallback('Please restore Activity titles across providers')
      terminal.dataCallback('\r')
      await flushPromises()

      expect(api.proposeTitle).toHaveBeenCalledWith(
        'agent:one',
        'Restore Activity titles across providers',
      )
    },
  )

  it('never proposes over a manual title', async () => {
    await initialize(render({
      activity: { ...agent, title: 'Pinned title', titleSource: 'manual' },
    }))
    const terminal = xterm.terminals[0]

    terminal.dataCallback('Investigate the title regression')
    terminal.dataCallback('\r')
    await flushPromises()

    expect(api.proposeTitle).not.toHaveBeenCalled()
  })

  it('keeps terminal color replies out of the proposed title', async () => {
    await initialize()
    const terminal = xterm.terminals[0]

    terminal.dataCallback('\u001b]10;rgb:f8f8/f8f8/f2f2\u001b\\')
    terminal.dataCallback('\u001b]11;rgb:2727/2828/2222\u001b\\')
    terminal.dataCallback('tiny test')
    terminal.dataCallback('\r')
    await flushPromises()

    expect(api.proposeTitle).toHaveBeenCalledWith('agent:one', 'Tiny test')
    expect(api.write.mock.calls.map(([, bytes]) => new TextDecoder().decode(bytes))).toEqual([
      '\u001b]10;rgb:f8f8/f8f8/f2f2\u001b\\',
      '\u001b]11;rgb:2727/2828/2222\u001b\\',
      'tiny test',
      '\r',
    ])
  })

  it('keeps title fallback failures silent and leaves terminal input intact', async () => {
    api.proposeTitle.mockRejectedValueOnce(new Error('title persistence unavailable'))
    const wrapper = await initialize()
    const terminal = xterm.terminals[0]

    terminal.dataCallback('Investigate title persistence')
    terminal.dataCallback('\r')
    await flushPromises()

    expect(api.write).toHaveBeenCalledTimes(2)
    expect(wrapper.find('[data-terminal-error]').exists()).toBe(false)
    expect(wrapper.emitted('surface-error')).toBeUndefined()
  })

  it('reports a local terminal API failure to the Activity owner', async () => {
    api.write.mockRejectedValueOnce(new Error('terminal transport unavailable'))
    const wrapper = await initialize()

    await expect(wrapper.vm.pasteText('retry')).resolves.toBe(false)

    expect(wrapper.get('[data-terminal-error]').text()).toBe('terminal transport unavailable')
    expect(wrapper.emitted('surface-error')).toEqual([[
      {
        activityId: 'agent:one',
        error: 'terminal transport unavailable',
      },
    ]])

    await wrapper.get('[data-terminal-error-dismiss]').trigger('click')
    expect(wrapper.find('[data-terminal-error]').exists()).toBe(false)
  })

  it('snaps the surface onto the device pixel grid so WebGL glyphs stay crisp', async () => {
    vi.stubGlobal('devicePixelRatio', 2)
    vi.spyOn(HTMLElement.prototype, 'getBoundingClientRect').mockReturnValue({
      width: 640,
      height: 480,
      top: 50.6,
      left: 100.3,
      right: 740.3,
      bottom: 530.6,
      x: 100.3,
      y: 50.6,
      toJSON() {},
    })
    const wrapper = await initialize()

    // 100.3 CSS px = 200.6 device px → nearest whole device pixel is 100.5;
    // 50.6 CSS px = 101.2 device px → nearest is 50.5.
    expect(wrapper.get('[data-terminal-surface]').element.style.transform)
      .toBe('translate(0.2px, -0.1px)')
  })

  it('turns Shift+Enter into a line feed instead of a submit', async () => {
    await initialize()
    const terminal = xterm.terminals[0]
    const key = (overrides = {}) => ({
      type: 'keydown',
      key: 'Enter',
      shiftKey: true,
      ctrlKey: false,
      metaKey: false,
      altKey: false,
      isComposing: false,
      ...overrides,
    })

    expect(terminal.customKeyHandler(key())).toBe(false)
    await flushPromises()
    expect(api.write).toHaveBeenCalledTimes(1)
    expect(Array.from(api.write.mock.calls[0][1])).toEqual([10])

    // keyup for the same combo stays blocked but must not send twice.
    expect(terminal.customKeyHandler(key({ type: 'keyup' }))).toBe(false)
    await flushPromises()
    expect(api.write).toHaveBeenCalledTimes(1)

    // Plain Enter and modified combos keep xterm's default handling.
    expect(terminal.customKeyHandler(key({ shiftKey: false }))).toBe(true)
    expect(terminal.customKeyHandler(key({ metaKey: true }))).toBe(true)
    expect(terminal.customKeyHandler(key({ isComposing: true }))).toBe(true)
    await flushPromises()
    expect(api.write).toHaveBeenCalledTimes(1)
  })

  it.each(['terminal', 'agent'])('handles Command navigation and line deletion for %s', async (kind) => {
    const wrapper = await initialize(render({ activity: { ...agent, kind } }))
    const terminal = xterm.terminals[0]
    const press = (key, overrides = {}) => {
      const event = new KeyboardEvent('keydown', {
        key, metaKey: true, cancelable: true, ...overrides,
      })
      expect(terminal.customKeyHandler(event)).toBe(false)
      expect(event.defaultPrevented).toBe(true)
      expect(terminal.customKeyHandler(new KeyboardEvent('keyup', {
        key, metaKey: true, ...overrides,
      }))).toBe(false)
    }

    press('ArrowUp')
    press('ArrowDown')
    expect(terminal.scrollToTop).toHaveBeenCalledOnce()
    expect(terminal.scrollToBottom).toHaveBeenCalledOnce()
    expect(api.write).not.toHaveBeenCalled()
    press('ArrowLeft')
    press('ArrowRight')
    press('Backspace')
    press('Delete')
    await flushPromises()
    expect(api.write.mock.calls.map(([, bytes]) => Array.from(bytes))).toEqual([
      [1], [5], [5, 21], [5, 21],
    ])
    expect(wrapper.emitted('activity-input')).toBeUndefined()
    wrapper.unmount()
    await flushPromises()
  })

  it('retains other shortcuts and composition, and blocks line edits during restore', async () => {
    const wrapper = await initialize(render({ restoring: true }))
    const terminal = xterm.terminals[0]
    for (const overrides of [
      { shiftKey: true }, { altKey: true }, { ctrlKey: true },
      { isComposing: true }, { metaKey: false }, { key: 'c' },
    ]) {
      const event = new KeyboardEvent('keydown', {
        key: 'ArrowLeft', metaKey: true, cancelable: true, ...overrides,
      })
      expect(terminal.customKeyHandler(event)).toBe(true)
      expect(event.defaultPrevented).toBe(false)
    }
    terminal.customKeyHandler(new KeyboardEvent('keydown', { key: 'Backspace', metaKey: true }))
    terminal.customKeyHandler(new KeyboardEvent('keydown', { key: 'ArrowUp', metaKey: true }))
    await flushPromises()
    expect(api.write).not.toHaveBeenCalled()
    expect(terminal.scrollToTop).toHaveBeenCalledOnce()
    wrapper.unmount()
    await flushPromises()
  })

  it('sends Pi full-screen navigation once and keeps normal scrollback navigation', async () => {
    const wrapper = await initialize(render({ activity: { ...agent, host: { type: 'pty', resumeStrategy: 'pi' } } }))
    const terminal = xterm.terminals[0]
    terminal.buffer.active.type = 'alternate'
    for (const key of ['ArrowDown', 'ArrowUp']) {
      for (const type of ['keydown', 'keyup']) {
        expect(terminal.customKeyHandler(new KeyboardEvent(type, { key, metaKey: true }))).toBe(false)
      }
    }
    await flushPromises()
    expect(api.write.mock.calls.map(([, bytes]) => new TextDecoder().decode(bytes)))
      .toEqual(['\x1b[1;5F', '\x1b[1;5H'])
    expect(terminal.scrollToBottom).not.toHaveBeenCalled()
    expect(terminal.scrollToTop).not.toHaveBeenCalled()
    expect(wrapper.emitted('activity-input')).toBeUndefined()
    terminal.buffer.active.type = 'normal'
    terminal.customKeyHandler(new KeyboardEvent('keydown', { key: 'ArrowDown', metaKey: true }))
    expect(terminal.scrollToBottom).toHaveBeenCalledOnce()
    await wrapper.setProps({ restoring: true })
    terminal.buffer.active.type = 'alternate'
    terminal.customKeyHandler(new KeyboardEvent('keydown', { key: 'ArrowDown', metaKey: true }))
    await flushPromises()
    expect(api.write).toHaveBeenCalledTimes(2)
    wrapper.unmount()
  })

  it('keeps deleted input out of the first-prompt title', async () => {
    const wrapper = await initialize()
    const terminal = xterm.terminals[0]
    terminal.dataCallback('Discard this line')
    terminal.customKeyHandler(new KeyboardEvent('keydown', { key: 'ArrowLeft', metaKey: true }))
    terminal.customKeyHandler(new KeyboardEvent('keydown', { key: 'Backspace', metaKey: true }))
    terminal.dataCallback('Fix terminal shortcuts\r')
    await flushPromises()
    expect(api.proposeTitle).toHaveBeenCalledWith('agent:one', 'Fix terminal shortcuts')
    wrapper.unmount()
    await flushPromises()
  })

  it('batches a backlog without crossing resize or advancing a checkpoint before parsing', async () => {
    const wrapper = await initialize()
    const terminal = xterm.terminals[0]
    terminal.write.mockClear()
    terminal.resize.mockClear()
    xterm.deferWrites = true
    const output = (sequence, bytes) => api.callback({
      type: 'output', activityId: agent.id, sequence, bytes,
    })
    output(3, [0xf0, 0x9f])
    output(4, [0x99, 0x82])
    api.callback({ type: 'resize', activityId: agent.id, sequence: 5, cols: 80, rows: 24 })
    output(6, [65])
    output(7, [66])
    // Duplicate delivery must not add bytes to the batch.
    output(7, [66])
    await flushPromises()
    expect(writtenBytes(terminal)).toEqual([[0xf0, 0x9f, 0x99, 0x82]])
    expect(terminal.resize).not.toHaveBeenCalled()
    api.callback({ type: 'exit', activityId: agent.id, exit: { reason: 'completed' } })
    expect(api.checkpoint).not.toHaveBeenCalled()
    xterm.pendingWriteCallbacks.shift()()
    await flushPromises()
    expect(terminal.resize).toHaveBeenCalledWith(80, 24)
    expect(writtenBytes(terminal)).toEqual([[0xf0, 0x9f, 0x99, 0x82], [65, 66]])
    expect(api.checkpoint).not.toHaveBeenCalled()
    xterm.pendingWriteCallbacks.shift()()
    await flushPromises()
    expect(api.checkpoint).toHaveBeenCalledWith(expect.objectContaining({ throughSequence: 7 }))
    wrapper.unmount()
    await flushPromises()
  })

  it('bounds each combined write while keeping every byte', async () => {
    const wrapper = await initialize()
    const terminal = xterm.terminals[0]
    terminal.write.mockClear()
    for (let index = 0; index < 5; index += 1) {
      api.callback({
        type: 'output', activityId: agent.id, sequence: index + 3,
        bytes: new Uint8Array(128 * 1024).fill(65 + index),
      })
    }
    await flushPromises()
    const writes = terminal.write.mock.calls.map(([bytes]) => bytes)
    expect(writes.map(bytes => bytes.length)).toEqual([256 * 1024, 256 * 1024, 128 * 1024])
    expect(writes.map(bytes => [bytes[0], bytes.at(-1)])).toEqual([[65, 66], [67, 68], [69, 69]])
    wrapper.unmount()
    await flushPromises()
  })

  it('does not save or advance past a failed terminal write', async () => {
    const wrapper = await initialize()
    const terminal = xterm.terminals[0]
    terminal.write.mockClear()
    terminal.write.mockImplementationOnce(() => { throw new Error('Terminal write failed') })
    api.callback({ type: 'output', activityId: agent.id, sequence: 3, bytes: [65] })
    api.callback({ type: 'resize', activityId: agent.id, sequence: 4, cols: 90, rows: 25 })
    // Exit requests a checkpoint before the pending write has failed.
    api.callback({ type: 'exit', activityId: agent.id, exit: { reason: 'completed' } })
    await flushPromises()
    expect(wrapper.get('[data-terminal-error]').text()).toBe('Terminal write failed')
    api.callback({ type: 'output', activityId: agent.id, sequence: 5, bytes: [66] })
    api.callback({ type: 'exit', activityId: agent.id, exit: { reason: 'completed' } })
    await flushPromises()
    wrapper.unmount()
    await flushPromises()
    expect(terminal.write).toHaveBeenCalledOnce()
    expect(terminal.resize).not.toHaveBeenCalledWith(90, 25)
    expect(api.checkpoint).not.toHaveBeenCalled()
    expect(api.release).toHaveBeenCalledOnce()
  })

  it('does not replace a checkpoint when its restoration fails', async () => {
    api.attach.mockResolvedValueOnce(snapshot({
      checkpoint: { formatVersion: 999, throughSequence: 2, data: 'unreadable' },
      baseSequence: 2,
      events: [],
    }))
    const wrapper = await initialize()
    expect(wrapper.get('[data-terminal-error]').text()).toContain('Unsupported terminal checkpoint')
    wrapper.unmount()
    await flushPromises()
    expect(api.checkpoint).not.toHaveBeenCalled()
    expect(api.release).toHaveBeenCalledOnce()
  })

  it('disposes a terminal while a catch-up write and reveal are pending', async () => {
    const wrapper = await initialize()
    const terminal = xterm.terminals[0]
    xterm.deferWrites = true
    api.callback({ type: 'output', activityId: agent.id, sequence: 3, bytes: [65] })
    await flushPromises()
    window.dispatchEvent(new Event('focus'))
    await nextTick()
    expect(wrapper.get('[data-terminal-surface]').element.style.opacity).toBe('0')
    wrapper.unmount()
    xterm.pendingWriteCallbacks.shift()()
    await flushPromises()
    flushRaf()
    expect(terminal.refresh).not.toHaveBeenCalled()
    expect(terminal.dispose).toHaveBeenCalledOnce()
    expect(api.checkpoint).toHaveBeenCalledWith(expect.objectContaining({ throughSequence: 3 }))
  })

  it('starts a resumed run without the failed run output queue', async () => {
    const wrapper = await initialize(render({ activity: { ...agent, session: { runId: 'run-1' } } }))
    const terminal = xterm.terminals[0]
    terminal.write.mockImplementationOnce(() => { throw new Error('Terminal write failed') })
    api.callback({ type: 'output', activityId: agent.id, sequence: 3, bytes: [65] })
    api.callback({ type: 'resize', activityId: agent.id, sequence: 4, cols: 90, rows: 25 })
    await flushPromises()
    api.attach.mockResolvedValueOnce(snapshot({
      runId: 'run-2', events: [{ type: 'output', sequence: 1, bytes: [67] }], lastSequence: 1,
    }))
    await wrapper.setProps({ activity: { ...agent, session: { runId: 'run-2' } } })
    await flushPromises()
    expect(terminal.resize).not.toHaveBeenCalledWith(90, 25)
    expect(writtenBytes(terminal).at(-1)).toEqual([67])
    expect(wrapper.find('[data-terminal-error]').exists()).toBe(false)
    wrapper.unmount()
    await flushPromises()
    expect(api.checkpoint).toHaveBeenCalledWith(expect.objectContaining({ runId: 'run-2', throughSequence: 1 }))
  })

  it.each(['focus', 'visibility', 'activity'])('conceals old frames on return through %s', async (route) => {
    const wrapper = await initialize()
    const terminal = xterm.terminals[0]
    xterm.deferWrites = true
    if (route === 'activity') await wrapper.setProps({ active: false })
    api.callback({ type: 'output', activityId: agent.id, sequence: 3, bytes: [65] })
    await flushPromises()
    if (route === 'focus') window.dispatchEvent(new Event('focus'))
    else if (route === 'visibility') document.dispatchEvent(new Event('visibilitychange'))
    else await wrapper.setProps({ active: true })
    await nextTick()
    expect(wrapper.get('[data-terminal-surface]').element.style.opacity).toBe('0')
    xterm.pendingWriteCallbacks.shift()()
    await flushPromises()
    expect(terminal.refresh).toHaveBeenCalledWith(0, terminal.rows - 1)
    // More output before the reveal frame must keep the surface concealed.
    api.callback({ type: 'output', activityId: agent.id, sequence: 4, bytes: [66] })
    await flushPromises()
    flushRaf()
    await nextTick()
    expect(wrapper.get('[data-terminal-surface]').element.style.opacity).toBe('0')
    xterm.pendingWriteCallbacks.shift()()
    await flushPromises()
    flushRaf()
    await nextTick()
    expect(wrapper.get('[data-terminal-surface]').element.style.opacity).toBe('1')
    expect(api.attach).toHaveBeenCalledOnce()
    wrapper.unmount()
    await flushPromises()
  })

  it('retains Ctrl-C for a plain terminal', async () => {
    const wrapper = await initialize(render({ activity: { ...agent, kind: 'terminal' } }))
    await wrapper.get('[data-terminal-interrupt]').trigger('click')
    await flushPromises()
    expect(Array.from(api.write.mock.calls[0][1])).toEqual([3])
    expect(wrapper.emitted('request-stop-and-archive')).toBeUndefined()
  })

  it('leaves agent closure to its tab and retains restart after exit', async () => {
    const wrapper = await initialize()
    await wrapper.vm.pasteText('pasted')
    await flushPromises()
    expect(Array.from(api.write.mock.calls[0][1])).toEqual([112, 97, 115, 116, 101, 100])

    expect(wrapper.find('[data-terminal-stop]').exists()).toBe(false)
    expect(api.write).toHaveBeenCalledTimes(1)
    expect(wrapper.emitted('request-stop-and-archive')).toBeUndefined()
    expect(wrapper.emitted('interrupt')).toBeUndefined()

    api.callback({
      type: 'exit',
      activityId: 'agent:one',
      exit: { reason: 'stopped' },
      record: { ...agent, status: 'stopped' },
    })
    await nextTick()
    await wrapper.get('[data-terminal-restart]').trigger('click')
    expect(wrapper.emitted('restart')[0][0]).toMatchObject({ activityId: 'agent:one' })
  })

  it('resizes and updates props without rebuilding the xterm instance', async () => {
    const wrapper = await initialize()
    const terminal = xterm.terminals[0]
    expect(api.resize).toHaveBeenCalledWith('agent:one', 100, 30)

    xterm.proposedSize = { cols: 132, rows: 42 }
    resizeObservers[0].callback()
    flushRaf()
    await flushPromises()
    expect(api.resize).toHaveBeenLastCalledWith('agent:one', 132, 42)
    expect(terminal.resize).not.toHaveBeenCalledWith(132, 42)

    api.callback({
      type: 'resize',
      activityId: 'agent:one',
      sequence: 3,
      cols: 132,
      rows: 42,
    })
    await flushPromises()
    expect(terminal.resize).toHaveBeenLastCalledWith(132, 42)

    await wrapper.setProps({
      activity: { ...agent, status: 'idle' },
      active: true,
      fontSize: 14,
    })
    flushRaf()
    await flushPromises()
    expect(xterm.terminals).toHaveLength(1)
    expect(api.attach).toHaveBeenCalledTimes(1)
    expect(terminal.options.fontSize).toBe(14)
    expect(terminal.focus).toHaveBeenCalled()
  })

  it('restores after ordered resize and only after redraw output has been parsed', async () => {
    const wrapper = await initialize()
    const terminal = xterm.terminals[0]
    await wrapper.get('[data-terminal-surface]').trigger('wheel')
    Object.assign(terminal.buffer.active, { viewportY: 40, baseY: 100, cursorY: 20 })
    xterm.proposedSize = { cols: 60, rows: 30 }
    resizeObservers[0].callback()
    flushRaf()
    expect(terminal.registerMarker).toHaveBeenLastCalledWith(-80)
    const marker = terminal.registerMarker.mock.results.at(-1).value
    marker.line = 55
    api.callback({ type: 'resize', activityId: agent.id, sequence: 3, cols: 60, rows: 30 })
    await flushPromises()
    flushRaf()
    expect(terminal.scrollToLine).toHaveBeenLastCalledWith(55)

    // A CLI's automatic terminal response must not count as user input.
    terminal.dataCallback('\x1b[1;1R')
    xterm.deferWrites = true
    terminal.scrollToLine.mockClear()
    api.callback({ type: 'output', activityId: agent.id, sequence: 4, bytes: [65] })
    await flushPromises()
    flushRaf()
    expect(terminal.scrollToLine).not.toHaveBeenCalled()
    marker.isDisposed = true
    terminal.buffer.active.baseY = 200
    xterm.pendingWriteCallbacks.shift()()
    await flushPromises()
    flushRaf()
    expect(terminal.scrollToLine).toHaveBeenLastCalledWith(80)
    wrapper.unmount()
  })

  it.each(['wheel', 'pointerdown', 'touchstart', 'keydown', 'input', 'paste'])(
    'cancels a pending resize anchor on %s before the native reply',
    async (event) => {
      const wrapper = await initialize()
      const terminal = xterm.terminals[0]
      await wrapper.get('[data-terminal-surface]').trigger('wheel')
      Object.assign(terminal.buffer.active, { viewportY: 40, baseY: 100, cursorY: 20 })
      xterm.proposedSize = { cols: 60, rows: 30 }
      resizeObservers[0].callback()
      flushRaf()
      const marker = terminal.registerMarker.mock.results.at(-1).value
      await wrapper.get('[data-terminal-surface]').trigger(event)
      api.callback({ type: 'resize', activityId: agent.id, sequence: 3, cols: 60, rows: 30 })
      await flushPromises()
      flushRaf()
      expect(marker.dispose).toHaveBeenCalledOnce()
      expect(terminal.scrollToLine).not.toHaveBeenCalled()
      wrapper.unmount()
    },
  )

  it('cancels the resize anchor for programmatic paste and hidden surfaces', async () => {
    const wrapper = await initialize()
    const terminal = xterm.terminals[0]
    await wrapper.get('[data-terminal-surface]').trigger('wheel')
    Object.assign(terminal.buffer.active, { viewportY: 40, baseY: 100, cursorY: 20 })
    xterm.proposedSize = { cols: 60, rows: 30 }
    resizeObservers[0].callback()
    flushRaf()
    const first = terminal.registerMarker.mock.results.at(-1).value
    await wrapper.vm.pasteText('hello')
    expect(first.dispose).toHaveBeenCalledOnce()

    xterm.proposedSize = { cols: 65, rows: 30 }
    resizeObservers[0].callback()
    flushRaf()
    const second = terminal.registerMarker.mock.results.at(-1).value
    await wrapper.setProps({ active: false })
    expect(second.dispose).toHaveBeenCalledOnce()
    wrapper.unmount()
  })

  it('keeps one hidden xterm model current while suspending layout observers', async () => {
    const wrapper = await initialize()
    const terminal = xterm.terminals[0]
    const firstObserver = resizeObservers[0]

    await wrapper.setProps({ active: false })
    expect(api.unlisten).not.toHaveBeenCalled()
    expect(firstObserver.disconnect).toHaveBeenCalledTimes(1)

    api.callback({ type: 'output', activityId: 'agent:one', sequence: 3, bytes: [65] })
    await flushPromises()
    await wrapper.setProps({ active: true })
    await flushPromises()

    expect(api.listen).toHaveBeenCalledTimes(1)
    expect(api.attach).toHaveBeenCalledTimes(1)
    expect(writtenBytes(terminal).at(-1)).toEqual([65])
    expect(xterm.terminals).toHaveLength(1)
  })

  it('restarts replay in place when a resumed session reuses the Activity identity', async () => {
    const first = { ...agent, session: { runId: 'run-1' } }
    const wrapper = await initialize(render({ activity: first }))
    const terminal = xterm.terminals[0]

    api.callback({
      type: 'exit',
      activityId: 'agent:one',
      exit: { reason: 'interrupted' },
      record: { ...first, status: 'interrupted', session: { runId: 'run-1', exit: { reason: 'interrupted' } } },
    })
    await nextTick()
    expect(wrapper.find('[data-terminal-restart]').exists()).toBe(false)

    api.attach.mockResolvedValueOnce(snapshot({
      record: { ...agent, status: 'idle', session: { runId: 'run-2' } },
      runId: 'run-2',
      events: [{ type: 'output', sequence: 1, bytes: [66] }],
      lastSequence: 1,
    }))
    await wrapper.setProps({
      activity: { ...agent, status: 'idle', session: { runId: 'run-2' } },
    })
    await flushPromises()

    expect(terminal.reset).toHaveBeenCalledTimes(1)
    expect(xterm.terminals).toHaveLength(1)
    expect(api.attach).toHaveBeenLastCalledWith('agent:one', expect.any(String))
    expect(writtenBytes(terminal).at(-1)).toEqual([66])
    expect(wrapper.find('[data-terminal-restart]').exists()).toBe(false)
    expect(wrapper.find('[data-terminal-stop]').exists()).toBe(false)
    expect(wrapper.find('[data-terminal-interrupt]').exists()).toBe(false)
  })

  it('does not reset or attach twice when initial attachment already acquired the resumed run', async () => {
    let resolveAttachment
    api.attach.mockReturnValueOnce(new Promise((resolve) => {
      resolveAttachment = resolve
    }))
    const first = { ...agent, session: { runId: 'run-1' } }
    const wrapper = render({ activity: first })
    await flushPromises()

    await wrapper.setProps({
      activity: { ...agent, status: 'idle', session: { runId: 'run-2' } },
    })
    resolveAttachment(snapshot({
      record: { ...agent, status: 'idle', session: { runId: 'run-2' } },
      runId: 'run-2',
      events: [{ type: 'output', sequence: 1, bytes: [66] }],
      lastSequence: 1,
    }))
    await initialize(wrapper)

    expect(api.attach).toHaveBeenCalledTimes(1)
    expect(xterm.terminals[0].reset).not.toHaveBeenCalled()
    expect(writtenBytes(xterm.terminals[0]).at(-1)).toEqual([66])
  })

  it('keeps the event owner stable across rapid active changes', async () => {
    const wrapper = await initialize(render({ active: true }))
    await wrapper.setProps({ active: false })
    await wrapper.setProps({ active: true })
    await flushPromises()

    expect(api.listen).toHaveBeenCalledTimes(1)
    expect(api.attach).toHaveBeenCalledTimes(1)
    expect(api.unlisten).not.toHaveBeenCalled()

    api.callback({ type: 'output', activityId: 'agent:one', sequence: 3, bytes: [65] })
    await flushPromises()
    expect(writtenBytes(xterm.terminals[0]).at(-1)).toEqual([65])
  })

  it('detaches cleanly without stopping the supervised process', async () => {
    const wrapper = await initialize()
    const terminal = xterm.terminals[0]
    const addon = xterm.webglAddons[0]
    const observer = resizeObservers[0]
    wrapper.unmount()
    await flushPromises()

    expect(api.unlisten).toHaveBeenCalledTimes(1)
    expect(terminal.dataDisposable.dispose).toHaveBeenCalledTimes(1)
    expect(terminal.binaryDisposable.dispose).toHaveBeenCalledTimes(1)
    expect(xterm.linkProviders[0].disposable.dispose).toHaveBeenCalledTimes(1)
    expect(observer.disconnect).toHaveBeenCalledTimes(1)
    expect(addon.contextLossDisposable.dispose).toHaveBeenCalledTimes(1)
    expect(terminal.dispose).toHaveBeenCalledTimes(1)
    expect(api.checkpoint).toHaveBeenCalled()
    expect(api.release).toHaveBeenCalledWith('agent:one', expect.any(String), 1)
    expect(api.stop).not.toHaveBeenCalled()
    expect(api.write).not.toHaveBeenCalled()
  })

  it('does not schedule a follow-up checkpoint or throw when unmounted mid-checkpoint or mid-restore', async () => {
    vi.useFakeTimers({ toFake: ['setTimeout', 'clearTimeout'] })
    try {
      let resolveCheckpoint
      api.checkpoint.mockImplementationOnce(() => new Promise(resolve => { resolveCheckpoint = resolve }))
      const wrapper = await initialize()
      vi.advanceTimersByTime(800)
      await flushPromises()
      expect(api.checkpoint).toHaveBeenCalledTimes(1)

      // Trigger another output while checkpoint is in flight, then unmount.
      api.callback({ type: 'output', activityId: agent.id, sequence: 3, bytes: [65] })
      await flushPromises()
      wrapper.unmount()
      resolveCheckpoint({ revision: 1, throughSequence: 2 })
      await flushPromises()
      vi.advanceTimersByTime(5000)
      await flushPromises()
      expect(api.checkpoint).toHaveBeenCalledTimes(1)

      // Unmount during checkpoint image restoration should exit cleanly.
      let resolveRestore
      images.restore.mockImplementationOnce(() => new Promise(resolve => { resolveRestore = resolve }))
      api.attach.mockResolvedValueOnce(snapshot({
        checkpoint: { formatVersion: 2, cols: 80, rows: 24, throughSequence: 5,
          data: JSON.stringify({ text: 'screen', images: { images: [], uploads: [], cells: [], links: [] } }) },
        baseSequence: 5,
        events: [{ type: 'output', sequence: 6, bytes: [65] }],
      }))
      const second = render()
      await flushPromises()
      second.unmount()
      resolveRestore()
      await flushPromises()
    } finally {
      vi.useRealTimers()
    }
  })
})
