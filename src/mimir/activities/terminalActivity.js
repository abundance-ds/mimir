const encoder = new TextEncoder()

const ENDED = new Set(['done', 'error', 'stopped', 'interrupted'])

const STATUS_LABELS = {
  ready: 'Ready',
  starting: 'Starting',
  working: 'Working',
  'needs-input': 'Input',
  idle: 'Idle',
  done: 'Done',
  error: 'Error',
  stopped: 'Stopped',
  interrupted: 'Interrupted',
}

export function terminalBytes(value) {
  if (typeof value === 'string') return encoder.encode(value)
  if (value instanceof Uint8Array) return value
  if (ArrayBuffer.isView(value)) {
    return new Uint8Array(value.buffer, value.byteOffset, value.byteLength)
  }
  if (value instanceof ArrayBuffer) return new Uint8Array(value)
  return Uint8Array.from(value || [])
}

export function terminalBinaryBytes(value) {
  // onBinary strings contain one byte per character, not UTF-8 text.
  return Uint8Array.from(value, character => character.charCodeAt(0))
}

export function isEndedStatus(status) {
  return ENDED.has(status)
}

export function terminalStatusLabel(status) {
  return STATUS_LABELS[status] || 'Unknown'
}

export function eventActivityId(event) {
  return event?.activityId || event?.activity_id || ''
}

export function orderedReplayChunks(snapshot) {
  return [...(snapshot?.scrollback?.chunks || [])]
    .filter((chunk) => Number.isFinite(Number(chunk?.sequence)))
    .sort((left, right) => Number(left.sequence) - Number(right.sequence))
}

export async function prepareTerminalFonts(
  _fontSize,
  fonts = typeof document === 'undefined' ? null : document.fonts,
) {
  // Native system font stacks need no webfont load. Waiting for the document
  // font set still prevents an unrelated in-flight face from changing layout
  // between xterm's initial measurement and its first paint.
  if (fonts?.ready) await Promise.resolve(fonts.ready)
}

export function readTerminalTheme(root = document.documentElement) {
  const styles = getComputedStyle(root)
  const token = (name, fallback) => styles.getPropertyValue(name).trim() || fallback
  const accent = token('--color-accent', '#c05d3c')
  const surface = token('--color-surface', '#ffffff')
  const ink = token('--color-ink', '#1a1a18')
  const ink2 = token('--color-ink-2', '#4a4a44')
  const ink3 = token('--color-ink-3', '#8a8a80')
  const dark = isDarkHex(surface)

  return {
    background: surface,
    foreground: ink,
    cursor: accent,
    cursorAccent: surface,
    selectionBackground: token('--terminal-selection', withAlpha(accent, '33')),
    selectionInactiveBackground: token('--terminal-selection-inactive', withAlpha(accent, '1f')),
    scrollbarSliderBackground: token('--terminal-scrollbar', withAlpha(ink3, '66')),
    scrollbarSliderHoverBackground: token('--terminal-scrollbar-hover', withAlpha(ink2, '99')),
    scrollbarSliderActiveBackground: token('--terminal-scrollbar-active', withAlpha(accent, 'aa')),
    black: dark ? token('--color-chrome', '#1e1e1e') : ink,
    red: token('--color-rem', '#c05d3c'),
    green: token('--color-add', '#5e8b3e'),
    yellow: token('--terminal-yellow', '#d4a520'),
    blue: token('--terminal-blue', '#4a7c9b'),
    magenta: token('--terminal-magenta', '#7c4dff'),
    cyan: token('--terminal-cyan', '#5a9e8f'),
    white: dark ? ink2 : ink3,
    brightBlack: ink3,
    brightRed: token('--terminal-bright-red', '#e07070'),
    brightGreen: token('--terminal-bright-green', '#7cc68a'),
    brightYellow: token('--terminal-bright-yellow', '#f0c040'),
    brightBlue: token('--terminal-bright-blue', '#6ea8c8'),
    brightMagenta: token('--terminal-bright-magenta', '#b39dff'),
    brightCyan: token('--terminal-bright-cyan', '#7cc6b8'),
    brightWhite: ink,
  }
}

export function readTerminalContrast(root = document.documentElement) {
  const value = Number.parseFloat(getComputedStyle(root).getPropertyValue('--terminal-minimum-contrast'))
  return Number.isFinite(value) ? Math.max(1, Math.min(21, value)) : 3
}

function withAlpha(color, alpha) {
  if (/^#[0-9a-f]{6}$/i.test(color)) return `${color}${alpha}`
  return color
}

function isDarkHex(color) {
  const match = /^#([0-9a-f]{6})$/i.exec(color)
  if (!match) return false
  const value = Number.parseInt(match[1], 16)
  const red = value >> 16
  const green = (value >> 8) & 0xff
  const blue = value & 0xff
  return (red * 299 + green * 587 + blue * 114) / 255_000 < 0.5
}
