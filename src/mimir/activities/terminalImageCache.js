// Uploads own decoded sources. Placements own immutable canvases, so deleting
// a placement cannot close a source or change pixels still in scrollback.
export function createTerminalImageCache({ decode, pixelLimit, cachePixelLimit = pixelLimit }) {
  const sources = new Map()
  let generation = 0

  const pixels = image => image.width * image.height
  function trim() {
    let used = 0
    for (const entry of sources.values()) used += pixels(entry.source) + (entry.prepared ? pixels(entry.prepared.canvas) : 0)
    // Prefer sources to prepared canvases. Two large visible uploads must not
    // evict each other's decoded pixels just to cache a small placement.
    for (const entry of sources.values()) {
      if (used <= cachePixelLimit) break
      if (!entry.prepared) continue
      used -= pixels(entry.prepared.canvas)
      entry.prepared = null
    }
    for (const [key, entry] of sources) {
      if (used <= cachePixelLimit) break
      used -= pixels(entry.source)
      entry.source.close()
      sources.delete(key)
    }
  }

  return {
    async prepare(image, command, cell) {
      const version = generation
      const key = image.data
      let entry = sources.get(key)
      if (!entry) {
        const source = await decode(image)
        if (version !== generation || pixels(source) > cachePixelLimit) {
          source.close()
          throw new Error('Terminal image decode was cancelled or exceeds the cache limit.')
        }
        entry = { source, prepared: null }
      }
      sources.delete(key)
      sources.set(key, entry)
      trim()
      const geometry = placementGeometry(entry.source, command, cell, pixelLimit)
      const signature = JSON.stringify(geometry)
      if (entry.prepared?.signature === signature) return entry.prepared

      const canvas = document.createElement('canvas')
      canvas.width = geometry.canvasWidth
      canvas.height = geometry.canvasHeight
      const context = canvas.getContext('2d')
      if (!context) throw new Error('Could not create a terminal image canvas.')
      // Crop and scale in one draw. createImageBitmap(source, ...) copies the
      // full source in WebKit, even for an already-decoded image.
      context.drawImage(entry.source, geometry.x, geometry.y, geometry.cropWidth, geometry.cropHeight,
        geometry.offsetX, geometry.offsetY, geometry.width, geometry.height)
      const prepared = { canvas, columns: geometry.columns, signature }
      entry.prepared = prepared
      trim()
      return prepared
    },
    retain(uploads) {
      const keys = new Set([...uploads].map(image => image.data))
      for (const [key, entry] of sources) {
        if (keys.has(key)) continue
        entry.source.close()
        sources.delete(key)
      }
    },
    clear() {
      generation++
      for (const entry of sources.values()) entry.source.close()
      sources.clear()
    },
  }
}

// Match Kitty's source rectangle, cell sizing, offsets, and cursor geometry.
// This helper has no xterm-private dependencies.
export function placementGeometry(source, command, cell, pixelLimit) {
  const cw = cell.width > 0 ? cell.width : 7
  const ch = cell.height > 0 ? cell.height : 14
  const x = Math.max(0, command.x ?? 0)
  const y = Math.max(0, command.y ?? 0)
  const cropWidth = Math.min(command.sourceWidth || source.width - x, source.width - x)
  const cropHeight = Math.min(command.sourceHeight || source.height - y, source.height - y)
  if (![x, y, cropWidth, cropHeight].every(Number.isFinite) || cropWidth <= 0 || cropHeight <= 0) {
    throw new Error('Invalid terminal image source rectangle.')
  }
  let columns = command.columns ?? Math.ceil(cropWidth / cw)
  let rows = command.rows ?? Math.ceil(cropHeight / ch)
  if (command.columns !== undefined && command.rows === undefined) {
    rows = Math.max(1, Math.ceil(cropHeight / cropWidth * columns * cw / ch))
  } else if (command.rows !== undefined && command.columns === undefined) {
    columns = Math.max(1, Math.ceil(cropWidth / cropHeight * rows * ch / cw))
  }
  const scaled = command.columns !== undefined || command.rows !== undefined
  const width = scaled ? Math.round(columns * cw) : cropWidth
  const height = scaled ? Math.round(rows * ch) : cropHeight
  const offsetX = Math.min(Math.max(0, command.xOffset ?? 0), cw - 1)
  const offsetY = Math.min(Math.max(0, command.yOffset ?? 0), ch - 1)
  const canvasWidth = Math.floor(width + (command.columns === undefined ? offsetX : 0))
  const canvasHeight = Math.floor(height + (command.rows === undefined ? offsetY : 0))
  if (![width, height, canvasWidth, canvasHeight].every(value => Number.isSafeInteger(value) && value > 0)
    || ![offsetX, offsetY].every(Number.isFinite)
    || width * height > pixelLimit || canvasWidth * canvasHeight > pixelLimit) {
    throw new Error('Terminal image placement exceeds the pixel limit.')
  }
  if (command.columns === undefined && (offsetX || offsetY)) columns = Math.ceil(canvasWidth / cw)
  return { x, y, cropWidth, cropHeight, width, height, offsetX, offsetY, canvasWidth, canvasHeight, columns }
}

// Weak keys do not keep discarded canvases or upload Blobs alive. The strong
// LRU contains only strings, with the same encoded-byte budget as a snapshot.
export function createImageEncodingCache(limit) {
  let entries = new WeakMap()
  const recent = new Set()
  let size = 0
  return {
    get(key) {
      const entry = entries.get(key)
      if (!entry || !recent.has(entry)) return undefined
      recent.delete(entry)
      recent.add(entry)
      return entry.value
    },
    set(key, value) {
      const previous = entries.get(key)
      if (previous && recent.delete(previous)) size -= previous.value.length
      entries.delete(key)
      if (value.length > limit) return
      const entry = { value }
      entries.set(key, entry)
      recent.add(entry)
      size += value.length
      for (const oldest of recent) {
        if (size <= limit) break
        size -= oldest.value.length
        recent.delete(oldest)
      }
    },
    clear() {
      entries = new WeakMap()
      recent.clear()
      size = 0
    },
  }
}
