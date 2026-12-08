import { afterEach, describe, expect, it, vi } from 'vitest'
import { createImageEncodingCache, createTerminalImageCache, placementGeometry } from './terminalImageCache.js'

const cell = { width: 7, height: 14 }
const image = () => ({ data: new Blob(['png']) })
const source = (width = 80, height = 80) => ({ width, height, close: vi.fn() })

function setup(options = {}) {
  const canvases = []
  vi.spyOn(document, 'createElement').mockImplementation(() => {
    const context = { drawImage: vi.fn() }
    const canvas = { width: 0, height: 0, getContext: () => context, context }
    canvases.push(canvas)
    return canvas
  })
  const decode = vi.fn(async () => source())
  const cache = createTerminalImageCache({ decode, pixelLimit: 100_000, ...options })
  return { cache, decode, canvases }
}

afterEach(() => vi.restoreAllMocks())

describe('terminal image reuse', () => {
  it('decodes an upload once and reuses an immutable placement canvas', async () => {
    const { cache, decode, canvases } = setup()
    const upload = image()
    const command = { columns: 8, rows: 4 }
    const first = await cache.prepare(upload, command, cell)
    const second = await cache.prepare(upload, { ...command, cursorMovement: 1, zIndex: -1 }, cell)
    expect(decode).toHaveBeenCalledTimes(1)
    expect(second.canvas).toBe(first.canvas)
    expect(canvases).toHaveLength(1)
    expect(first.canvas.context.drawImage).toHaveBeenCalledWith(expect.anything(), 0, 0, 80, 80, 0, 0, 56, 56)
  })

  it('crops and resizes without decoding again or mutating older placements', async () => {
    const { cache, decode } = setup()
    const upload = image()
    const first = await cache.prepare(upload, { columns: 8, rows: 4 }, cell)
    const cropped = await cache.prepare(upload, { columns: 8, rows: 2, y: 40, sourceHeight: 40 }, cell)
    const resized = await cache.prepare(upload, { columns: 8, rows: 2, y: 40, sourceHeight: 40 }, { width: 9, height: 18 })
    expect(decode).toHaveBeenCalledTimes(1)
    expect(cropped.canvas).not.toBe(first.canvas)
    expect(resized.canvas).not.toBe(cropped.canvas)
    expect(first.canvas).toMatchObject({ width: 56, height: 56 })
    expect(cropped.canvas.context.drawImage).toHaveBeenCalledWith(expect.anything(), 0, 40, 80, 40, 0, 0, 56, 28)
    expect(resized.canvas).toMatchObject({ width: 72, height: 36 })
  })

  it('uses upload identity, not a reused Kitty ID', async () => {
    const { cache, decode } = setup()
    const first = { ...image(), id: 7 }
    const replacement = { ...image(), id: 7 }
    await cache.prepare(first, {}, cell)
    const oldSource = await decode.mock.results[0].value
    cache.retain([replacement])
    expect(oldSource.close).toHaveBeenCalledOnce()
    await cache.prepare(replacement, {}, cell)
    expect(decode).toHaveBeenCalledTimes(2)
    cache.retain([])
    expect((await decode.mock.results[1].value).close).toHaveBeenCalledOnce()
  })

  it('drops prepared canvases before evicting decoded sources at the budget', async () => {
    const decode = vi.fn(async () => source(2, 2))
    const { cache } = setup({ decode, pixelLimit: 8 })
    const uploads = [image(), image(), image()]
    const cells = { width: 1, height: 1 }
    const first = await cache.prepare(uploads[0], {}, cells)
    await cache.prepare(uploads[1], {}, cells)
    await cache.prepare(uploads[0], {}, cells)
    expect(decode).toHaveBeenCalledTimes(2)
    expect((await decode.mock.results[0].value).close).not.toHaveBeenCalled()
    await cache.prepare(uploads[2], {}, cells)
    // Upload 1, not the most recently used upload 0, is evicted.
    expect((await decode.mock.results[1].value).close).toHaveBeenCalledOnce()
    expect(first.canvas).toMatchObject({ width: 2, height: 2 })
    cache.clear()
    expect((await decode.mock.results[0].value).close).toHaveBeenCalledOnce()
    expect((await decode.mock.results[2].value).close).toHaveBeenCalledOnce()
  })

  it('closes a pending decode after reset instead of repopulating the cache', async () => {
    let finish
    const decode = vi.fn(() => new Promise(resolve => { finish = resolve }))
    const { cache, canvases } = setup({ decode })
    const pending = cache.prepare(image(), {}, cell)
    cache.clear()
    const bitmap = source()
    finish(bitmap)
    await expect(pending).rejects.toThrow('cancelled')
    expect(bitmap.close).toHaveBeenCalledOnce()
    expect(canvases).toHaveLength(0)
  })

  it('does not cache failed or oversized decodes', async () => {
    const bitmap = source(400, 400)
    const decode = vi.fn().mockRejectedValueOnce(new Error('Invalid PNG')).mockResolvedValue(bitmap)
    const { cache } = setup({ decode })
    const upload = image()
    await expect(cache.prepare(upload, {}, cell)).rejects.toThrow('Invalid PNG')
    await expect(cache.prepare(upload, {}, cell)).rejects.toThrow('cache limit')
    expect(bitmap.close).toHaveBeenCalledOnce()
  })
})

describe('Kitty placement geometry', () => {
  const geometry = (command, cells = cell) => placementGeometry({ width: 80, height: 40 }, command, cells, 10_000)

  it('preserves natural size, one-axis aspect ratio, and explicit cell sizing', () => {
    expect(geometry({})).toMatchObject({ width: 80, height: 40, columns: 12 })
    expect(geometry({ columns: 8 })).toMatchObject({ width: 56, height: 28, columns: 8 })
    expect(geometry({ rows: 4 })).toMatchObject({ width: 112, height: 56, columns: 16 })
    expect(geometry({ columns: 8, rows: 4 })).toMatchObject({ width: 56, height: 56 })
    expect(geometry({}, { width: -1, height: -1 })).toEqual(geometry({}))
  })

  it('clamps source rectangles and offsets; only pads unspecified axes', () => {
    expect(geometry({ x: 40, sourceWidth: 100 })).toMatchObject({ x: 40, cropWidth: 40 })
    expect(geometry({ xOffset: 100, yOffset: 100 })).toMatchObject({ offsetX: 6, offsetY: 13, canvasWidth: 86, canvasHeight: 53, columns: 13 })
    expect(geometry({ columns: 8, rows: 4, xOffset: 3, yOffset: 5 })).toMatchObject({ canvasWidth: 56, canvasHeight: 56 })
    expect(geometry({ xOffset: 1.5 })).toMatchObject({ canvasWidth: 81 })
  })

  it.each([{ x: 80 }, { y: 40 }, { sourceWidth: -1 }, { columns: 0 }, { columns: NaN }, { rows: Infinity }, { columns: 1000 }, { xOffset: NaN }])('rejects invalid or oversized geometry: %j', command => {
    expect(() => geometry(command)).toThrow()
  })
})

describe('checkpoint encoding reuse', () => {
  it('reuses values by immutable object identity with a bounded LRU', () => {
    const cache = createImageEncodingCache(6)
    const a = {}, b = {}, c = {}
    cache.set(a, 'aaa')
    cache.set(b, 'bbb')
    expect(cache.get(a)).toBe('aaa')
    cache.set(c, 'ccc')
    expect(cache.get(b)).toBeUndefined()
    expect(cache.get(a)).toBe('aaa')
    expect(cache.get(c)).toBe('ccc')
    cache.set(a, 'a')
    cache.set(b, 'bb')
    expect(cache.get(c)).toBe('ccc')
    cache.clear()
    expect(cache.get(c)).toBeUndefined()
  })

  it('does not retain an oversized replacement', () => {
    const cache = createImageEncodingCache(2)
    const key = {}
    cache.set(key, 'a')
    cache.set(key, 'abc')
    expect(cache.get(key)).toBeUndefined()
  })
})
