export const CHECKPOINT_FORMAT_VERSION = 2

export function encodeTerminalCheckpoint(text, images) {
  return JSON.stringify({ text, images })
}

export function decodeTerminalCheckpoint(checkpoint) {
  if (Number(checkpoint.formatVersion) === 1) return { text: String(checkpoint.data || ''), images: null }
  if (Number(checkpoint.formatVersion) !== CHECKPOINT_FORMAT_VERSION) {
    throw new Error(`Unsupported terminal checkpoint format ${checkpoint.formatVersion}.`)
  }
  const state = JSON.parse(checkpoint.data)
  if (!state || typeof state.text !== 'string') throw new Error('Invalid terminal checkpoint.')
  return state
}
