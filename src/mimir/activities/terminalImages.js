import { ImageAddon } from '@xterm/addon-image'
import { createTerminalImageCache, createImageEncodingCache } from './terminalImageCache.js'

export const XTERM_VERSION = '6.1.0-beta.337'
const MAX_SOURCE_BYTES = 16 * 1024 * 1024
const MAX_SNAPSHOT_BYTES = 16 * 1024 * 1024
const MAX_IMAGES = 256
const MAX_PIXELS = 8 * 1024 * 1024

// Version-bound bridge for addon-image 0.10.0-beta.332. Keep all private
// xterm access here. The real-browser check is required on dependency updates.
export function createTerminalImages(terminal) {
  const addon = new ImageAddon({
    kittySupport: true,
    sixelSupport: false,
    iipSupport: false,
    enableSizeReports: true,
    pixelLimit: MAX_PIXELS,
    kittySizeLimit: 8 * 1024 * 1024,
    storageLimit: 32,
    showPlaceholder: true,
  })
  terminal.loadAddon(addon)
  const storage = addon._storage
  const handler = addon._handlers.get('kitty')
  const kitty = handler?._kittyStorage
  const core = terminal._core
  if (!storage?._images || !kitty?._images || !core?.buffers) {
    throw new Error('The terminal image library is incompatible.')
  }
  // The upstream pixel limit is checked after decoding and cropping. Check
  // source dimensions first, and bound decompression before allocating pixels.
  const createBitmap = handler._createBitmap.bind(handler)
  handler._createBitmap = async image => {
    if (image.compression === 'z') {
      let data
      try { data = await inflateImage(image.data, 'deflate') }
      catch { data = await inflateImage(image.data, 'deflate-raw') }
      image = { ...image, data, compression: '' }
    }
    if (image.format === 100) validatePng(new Uint8Array(await image.data.slice(0, 24).arrayBuffer()))
    else if (!Number.isSafeInteger(image.width) || !Number.isSafeInteger(image.height)
      || image.width < 1 || image.height < 1 || image.width * image.height > MAX_PIXELS) {
      throw new Error('Terminal image exceeds the pixel limit.')
    }
    return createBitmap(image)
  }

  // Keep the original tile stride across DOM/WebGL and font-size changes.
  // Rounding a resized bitmap before computing its column count can add a
  // phantom column and scramble every subsequent row (upstream beta).
  const renderer = addon._renderer
  const bitmaps = createTerminalImageCache({ decode: image => handler._createBitmap(image), pixelLimit: MAX_PIXELS })
  const encodings = createImageEncodingCache(MAX_SNAPSHOT_BYTES)
  renderer.draw = (spec, tile, col, row, count = 1) => {
    const context = renderer._layers.get(spec.layer)
    const image = spec.orig
    const cell = renderer.cellSize
    if (!context || !image || cell.width <= 0 || cell.height <= 0) return
    const original = spec.origCellSize
    const columns = Math.ceil(image.width / original.width)
    const sx = (tile % columns) * original.width
    const sy = Math.floor(tile / columns) * original.height
    const width = Math.min(count * original.width, image.width - sx)
    const height = Math.min(original.height, image.height - sy)
    if (width <= 0 || height <= 0) return
    context.drawImage(image, sx, sy, width, height,
      col * cell.width, row * cell.height,
      width * cell.width / original.width, height * cell.height / original.height)
  }

  let synchronized = false
  let placements = []
  let hasImageTiles = false
  const imageAdded = storage.onImageAdded
  storage.onImageAdded = () => { hasImageTiles = true; imageAdded?.() }
  const buffers = () => [['normal', core.buffers.normal], ['alternate', core.buffers.alt]]
  const visitCells = visit => {
    for (const [type, buffer] of buffers()) {
      for (let y = 0; y < buffer.lines.length; y++) {
        const line = buffer.lines.get(y)
        for (const key of Object.keys(line._extendedAttrs)) {
          const x = Number(key)
          if (x >= terminal.cols) continue
          const tile = line.getExtended(x)?.payload
          if (tile?.imageId > 0 && tile.tileId >= 0) visit(type, buffer, line, x, y, tile)
        }
      }
    }
  }
  const clearTiles = ids => visitCells((_type, _buffer, line, x, _y, tile) => {
    if (ids.has(tile.imageId)) storage._writeToCell(line, x, -1, -1)
  })

  // Upstream exits early with an empty store even if evicted tiles remain.
  // Keep its existing placeholder drawing path available in that case.
  const render = storage.render.bind(storage)
  storage.render = range => {
    if (storage._images.size || !hasImageTiles) return render(range)
    let missing = false
    for (let y = range.start; y <= range.end && !missing; y++) {
      const line = core.buffer.lines.get(y + core.buffer.ydisp)
      if (!line) continue
      missing = Object.keys(line._extendedAttrs).some(x => Number(x) < terminal.cols && line.getExtended(Number(x))?.payload?.imageId > 0)
    }
    if (!missing) return render(range)
    storage._images.set(0, { layer: 'top' })
    try { return render(range) } finally { storage._images.delete(0) }
  }
  const resetStorage = storage.reset.bind(storage)
  storage.reset = () => {
    // Alternate-buffer images do not always have an eviction marker.
    for (const id of [...storage._images.keys()]) storage.deleteImage(id)
    resetStorage()
    hasImageTiles = false
  }

  // Erasing text or a placement must not discard the uploaded Kitty data.
  // Pi sends a=p on later frames instead of sending the same PNG again.
  storage.onImageDeleted = id => {
    const kittyId = kitty._storageIdToKittyId.get(id)
    if (kittyId !== undefined) {
      kitty._storageIdToKittyId.delete(id)
      kitty._kittyIdToStorageId.delete(kittyId)
    }
  }
  const deleteCommand = handler._handleDelete.bind(handler)
  handler._handleDelete = command => {
    const selector = command.deleteSelector ?? 'a'
    if (!['a', 'A', 'i', 'I'].includes(selector)) return deleteCommand(command)
    const all = selector.toLowerCase() === 'a'
    const ids = new Set(all ? kitty._kittyIdToStorageId.values() : [kitty._kittyIdToStorageId.get(command.id)])
    clearTiles(ids)
    placements = placements.filter(item => !all && item.image.id !== command.id)
    const keep = selector === selector.toLowerCase() ? new Map(kitty._images) : null
    const result = deleteCommand(command)
    if (keep) for (const [id, image] of keep) kitty._images.set(id, image)
    bitmaps.retain(kitty._images.values())
    terminal.refresh(0, terminal.rows - 1)
    return result
  }

  // The upstream limit covers decoded placements, not undisplayed uploads.
  const storeImage = kitty.storeImage.bind(kitty)
  kitty.storeImage = (id, data) => {
    const storedId = storeImage(id, data)
    let bytes = [...kitty._images.values()].reduce((sum, image) => sum + image.data.size, 0)
    for (const [oldId, image] of kitty._images) {
      if (bytes <= MAX_SOURCE_BYTES && kitty._images.size <= MAX_IMAGES) break
      bytes -= image.data.size
      kitty.deleteById(oldId)
    }
    bitmaps.retain(kitty._images.values())
    return storedId
  }
  const finishCommand = handler.end.bind(handler)
  handler.end = success => {
    const result = finishCommand(success)
    let bytes = 0
    let count = 0
    // Each pending decoder also reserves memory before its payload is full.
    for (const [id, pending] of [...handler._pendingTransmissions].reverse()) {
      if (count >= 4 || bytes + pending.totalEncodedSize > MAX_SOURCE_BYTES) {
        pending.decoder.release()
        handler._removePendingEntry(id)
      } else {
        bytes += pending.totalEncodedSize
        count++
      }
    }
    return result
  }

  // Pi paints image anchors before clearing the rows below them. Apply its
  // cursor-preserving placements at the end of the synchronized frame, so
  // those row clears do not erase the lower image tiles.
  const display = async (image, command) => {
    try {
      const { canvas, columns } = await bitmaps.prepare(image, command, renderer.cellSize)
      if (kitty.getImage(image.id) !== image) return false
      const buffer = core.buffer
      const { x, y, ybase } = buffer
      kitty.addImage(image.id, canvas, true, command.zIndex < 0 ? 'bottom' : 'top', command.zIndex ?? 0)
      if (command.cursorMovement === 1) {
        buffer.x = x
        buffer.y = Math.max(y - (buffer.ybase - ybase), 0)
      } else {
        buffer.x = Math.min(x + columns, terminal.cols)
      }
      return true
    } catch { return false }
  }
  handler._displayImage = (image, command) => {
    if (!synchronized || terminal.buffer.active.type !== 'alternate' || command.cursorMovement !== 1) return display(image, command)
    if (placements.length >= MAX_IMAGES) return Promise.resolve(false)
    placements.push({ image, command: { ...command }, buffer: core.buffer, x: core.buffer.x, y: core.buffer.y })
    return Promise.resolve(true)
  }
  const syncStart = terminal.parser.registerCsiHandler({ prefix: '?', final: 'h' }, params => {
    if (params.includes(2026)) synchronized = true
    return false
  })
  const syncEnd = terminal.parser.registerCsiHandler({ prefix: '?', final: 'l' }, params => {
    if (!params.includes(2026)) return false
    synchronized = false
    const pending = placements
    placements = []
    if (!pending.length) return false
    return (async () => {
      const buffer = core.buffer
      const { x, y } = buffer
      try {
        for (const item of pending) {
          if (item.buffer !== buffer) continue
          buffer.x = item.x
          buffer.y = item.y
          await display(item.image, item.command)
        }
      } finally {
        buffer.x = x
        buffer.y = y
      }
      return false
    })()
  })
  const reset = handler.reset.bind(handler)
  handler.reset = () => {
    synchronized = false
    placements = []
    bitmaps.clear()
    encodings.clear()
    reset()
  }
  // xterm's public reset does not fire the input-handler reset event used
  // by this addon. Clear uploads and unfinished decoders on that path too.
  const resetTerminal = terminal.reset
  terminal.reset = () => { addon.reset(); resetTerminal.call(terminal) }

  async function snapshot() {
    const cells = []
    const used = new Map()
    visitCells((type, _buffer, _line, x, y, tile) => {
      const previous = cells.at(-1)
      if (previous && previous[0] === type && previous[1] === y
        && previous[2] + previous[5] === x && previous[3] === tile.imageId
        && previous[4] + previous[5] === tile.tileId) previous[5]++
      else cells.push([type, y, x, tile.imageId, tile.tileId, 1])
      used.set(tile.imageId, type)
    })
    if (!used.size && !kitty._images.size) return null
    let budget = MAX_SNAPSHOT_BYTES - JSON.stringify(cells).length
    const images = []
    // Prefer the most recent placements when the checkpoint budget is full.
    for (const [id, type] of [...used].reverse()) {
      if (images.length >= MAX_IMAGES) break
      const spec = storage._images.get(id)
      if (!spec?.orig) continue
      const png = encodings.get(spec.orig) ?? canvasData(spec.orig)
      if (png.length > budget) continue
      encodings.set(spec.orig, png)
      budget -= png.length
      images.push({ id, type, png, cell: spec.origCellSize, layer: spec.layer, z: spec.zIndex })
    }
    const uploads = []
    for (const image of [...kitty._images.values()].reverse()) {
      const length = Math.ceil(image.data.size / 3) * 4
      if (length > budget) continue
      const data = encodings.get(image.data) ?? await encodeBlob(image.data)
      encodings.set(image.data, data)
      budget -= data.length
      uploads.push({ id: image.id, format: image.format, width: image.width, height: image.height, compression: image.compression, data })
    }
    return { images, uploads, cells, links: [...kitty._kittyIdToStorageId], nextImageId: kitty._nextImageId }
  }

  async function restore(state) {
    if (!state) return
    validateSnapshot(state, terminal)
    hasImageTiles = state.cells.length > 0
    const ids = new Map()
    for (const [, , , id] of state.cells) {
      if (!ids.has(id)) ids.set(id, ++storage._lastId)
    }
    for (const image of state.uploads) {
      const data = new Blob([decodeBase64(image.data)])
      kitty.storeImage(image.id, { ...image, data })
      encodings.set(data, image.data)
    }
    kitty._nextImageId = state.nextImageId ?? 1
    // The shared store evicts by increasing ID. Insert in that order even
    // though the snapshot prefers recent images when its byte budget fills.
    for (const image of [...state.images].sort((a, b) => ids.get(a.id) - ids.get(b.id))) {
      const id = ids.get(image.id)
      if (id === undefined) continue
      const bitmap = await decodePng(image.png)
      encodings.set(bitmap, image.png)
      storage._evictOldest(bitmap.width * bitmap.height)
      storage._images.set(id, {
        orig: bitmap, actual: bitmap, origCellSize: image.cell, actualCellSize: { ...image.cell },
        marker: undefined, tileCount: 0, bufferType: image.type, layer: image.layer, zIndex: image.z,
      })
    }
    const lastRows = new Map()
    for (const [type, y, x, oldId, tile, count] of state.cells) {
      const buffer = type === 'normal' ? core.buffers.normal : core.buffers.alt
      const line = buffer.lines.get(y)
      if (!line) continue
      const id = ids.get(oldId)
      for (let offset = 0; offset < count; offset++) storage._writeToCell(line, x + offset, id, tile + offset)
      const spec = storage._images.get(id)
      if (spec) spec.tileCount += count
      lastRows.set(id, { buffer, y })
    }
    for (const [id, { buffer, y }] of lastRows) {
      const spec = storage._images.get(id)
      if (!spec) continue
      spec.marker = buffer.addMarker(y)
      spec.marker.onDispose(() => storage._delImg(id))
    }
    for (const [kittyId, oldId] of state.links) {
      const id = ids.get(oldId)
      if (id === undefined || !storage._images.has(id)) continue
      kitty._kittyIdToStorageId.set(kittyId, id)
      kitty._storageIdToKittyId.set(id, kittyId)
    }
    terminal.refresh(0, terminal.rows - 1)
  }

  return {
    snapshot, restore,
    canCheckpoint: () => !synchronized && !handler._pendingTransmissions.size && core._inputHandler._parser.currentState === 0,
    dispose() {
      syncStart.dispose(); syncEnd.dispose()
      bitmaps.clear(); encodings.clear()
      terminal.reset = resetTerminal
    },
  }
}

function canvasData(image) {
  const canvas = document.createElement('canvas')
  canvas.width = image.width
  canvas.height = image.height
  canvas.getContext('2d').drawImage(image, 0, 0)
  const data = canvas.toDataURL('image/png').split(',')[1]
  canvas.width = canvas.height = 0
  return data
}

function encodeBlob(blob) {
  // Use the browser encoder instead of copying megabytes through Uint8Array,
  // spread arguments, an intermediate binary string, and btoa on the UI thread.
  return new Promise((resolve, reject) => {
    const reader = new FileReader()
    reader.onload = () => resolve(reader.result.slice(reader.result.indexOf(',') + 1))
    reader.onerror = () => reject(reader.error || new Error('Could not encode a terminal image.'))
    reader.readAsDataURL(blob)
  })
}

function decodeBase64(value) {
  return Uint8Array.from(atob(value), char => char.charCodeAt(0))
}

async function decodePng(data) {
  const bytes = decodeBase64(data)
  validatePng(bytes)
  return createImageBitmap(new Blob([bytes], { type: 'image/png' }))
}

function validatePng(bytes) {
  const header = new DataView(bytes.buffer)
  if (bytes.length < 24 || header.getUint32(0) !== 0x89504e47
    || header.getUint32(4) !== 0x0d0a1a0a || header.getUint32(12) !== 0x49484452
    || !header.getUint32(16) || !header.getUint32(20)
    || header.getUint32(16) * header.getUint32(20) > MAX_PIXELS) {
    throw new Error('Invalid or oversized terminal image.')
  }
}

async function inflateImage(blob, format) {
  const reader = blob.stream().pipeThrough(new DecompressionStream(format)).getReader()
  const chunks = []
  let bytes = 0
  try {
    while (true) {
      const { done, value } = await reader.read()
      if (done) break
      bytes += value.byteLength
      if (bytes > MAX_PIXELS * 4) throw new Error('Terminal image exceeds the decoded byte limit.')
      chunks.push(value)
    }
    return new Blob(chunks)
  } finally {
    await reader.cancel().catch(() => {})
    reader.releaseLock()
  }
}

function validateSnapshot(state, terminal) {
  const validId = value => Number.isSafeInteger(value) && value > 0
  const validBuffer = value => value === 'normal' || value === 'alternate'
  if (!Array.isArray(state.images) || !Array.isArray(state.uploads)
    || !Array.isArray(state.cells) || !Array.isArray(state.links)
    || state.images.length > MAX_IMAGES || state.uploads.length > MAX_IMAGES
    || (state.nextImageId !== undefined && !validId(state.nextImageId))
    || JSON.stringify(state).length > MAX_SNAPSHOT_BYTES + 1024 * 1024
    || state.images.some(image => !validId(image.id) || !validBuffer(image.type)
      || typeof image.png !== 'string' || !Number.isFinite(image.cell?.width) || image.cell.width <= 0
      || !Number.isFinite(image.cell?.height) || image.cell.height <= 0)
    || state.uploads.some(image => !validId(image.id) || typeof image.data !== 'string'
      || ![24, 32, 100].includes(image.format) || !['', 'z'].includes(image.compression))
    || state.cells.some(cell => !Array.isArray(cell) || cell.length !== 6 || !validBuffer(cell[0])
      || !cell.slice(1).every(Number.isSafeInteger) || cell[1] < 0 || cell[1] > 10000 + terminal.rows
      || cell[2] < 0 || !validId(cell[3]) || cell[4] < 0 || cell[5] < 1 || cell[2] + cell[5] > terminal.cols)
    || state.links.some(link => !Array.isArray(link) || link.length !== 2 || !link.every(validId))) {
    throw new Error('Invalid terminal image checkpoint.')
  }
}
