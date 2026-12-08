// Diagnostic timings only. Operation counts, not machine-specific timing
// thresholds, enforce that warm scrolling/checkpoints do not decode/encode.
export async function runTerminalImagePerformance() {
  const { Terminal } = await import('@xterm/xterm')
  const { WebglAddon } = await import('@xterm/addon-webgl')
  const { createTerminalImages } = await import('/src/mimir/activities/terminalImages.js')
  const element = document.createElement('div')
  document.body.append(element)
  const terminal = new Terminal({ cols: 100, rows: 45, scrollback: 10000, allowProposedApi: true, fontSize: 12, lineHeight: 1.15 })
  terminal.open(element)
  const images = createTerminalImages(terminal)
  terminal.loadAddon(new WebglAddon())
  const write = data => new Promise(resolve => terminal.write(data, resolve))
  const frameEnd = () => new Promise(requestAnimationFrame)
  const createBitmap = window.createImageBitmap
  const toDataURL = HTMLCanvasElement.prototype.toDataURL
  const readAsDataURL = FileReader.prototype.readAsDataURL
  let decodes = 0, pngEncodes = 0, blobReads = 0
  window.createImageBitmap = (...args) => { decodes++; return createBitmap(...args) }
  HTMLCanvasElement.prototype.toDataURL = function (...args) { pngEncodes++; return toDataURL.apply(this, args) }
  FileReader.prototype.readAsDataURL = function (...args) { blobReads++; return readAsDataURL.apply(this, args) }
  const result = { dpr: devicePixelRatio, cases: [] }
  try {
    for (const [size, count, crop] of [[0, 0, false], [1024, 1, false], [2048, 1, false], [2048, 1, true], [2048, 2, true]]) {
      terminal.reset()
      await write('\x1b[?1049h')
      const data = size ? samplePng(size) : ''
      for (let id = 1; id <= count; id++) await write(`\x1b_Ga=t,f=100,i=${id},q=2;${data}\x1b\\`)
      const frame = n => '\x1b[?2026h\x1b_Ga=d,d=a,q=2\x1b\\'
        + Array.from({ length: 45 }, (_, row) => `\x1b[${row + 1};1H\x1b[2Krow ${row} frame ${n}`).join('')
        + Array.from({ length: count }, (_, i) => `\x1b[${i * 20 + 2};1H\x1b_Ga=p,i=${i + 1},c=65,r=18,C=1,q=2${crop ? `,y=${n % 12 * 32},h=${size - 384}` : ''}\x1b\\`).join('')
        + '\x1b[?2026l'
      for (let n = 0; n < 5; n++) { await write(frame(n)); await frameEnd() }
      decodes = 0
      const timings = []
      for (let n = 0; n < 40; n++) {
        const start = performance.now()
        await write(frame(n))
        timings.push(performance.now() - start)
        await frameEnd()
      }
      if (decodes) throw new Error(`Warm scroll decoded ${decodes} images (${size}, ${count})`)
      const entry = { size, count, crop, sourceBytes: Math.floor(data.length * 3 / 4), writeMs: summarize(timings), repeatedDecodes: decodes }
      if (count) {
        const start = performance.now()
        const state = await images.snapshot()
        entry.coldSnapshotMs = performance.now() - start
        if (state.images.length !== count) throw new Error('Performance fixture lost an image')
        pngEncodes = blobReads = 0
        const snapshots = []
        for (let n = 0; n < 6; n++) {
          const start = performance.now()
          await images.snapshot()
          snapshots.push(performance.now() - start)
        }
        if (pngEncodes || blobReads) throw new Error(`Warm snapshot re-encoded ${pngEncodes} PNGs and read ${blobReads} uploads`)
        entry.warmSnapshotMs = summarize(snapshots)
      }
      result.cases.push(entry)
    }
    return result
  } finally {
    window.createImageBitmap = createBitmap
    HTMLCanvasElement.prototype.toDataURL = toDataURL
    FileReader.prototype.readAsDataURL = readAsDataURL
    images.dispose()
    terminal.dispose()
    element.remove()
  }
}

function summarize(samples) {
  const sorted = [...samples].sort((a, b) => a - b)
  return { median: +sorted[Math.floor(sorted.length * 0.5)].toFixed(2), p95: +sorted[Math.floor(sorted.length * 0.95)].toFixed(2) }
}

function samplePng(size) {
  const canvas = document.createElement('canvas')
  canvas.width = canvas.height = size
  const context = canvas.getContext('2d')
  const gradient = context.createLinearGradient(0, 0, size, size)
  gradient.addColorStop(0, '#234567')
  gradient.addColorStop(1, '#efddbc')
  context.fillStyle = gradient
  context.fillRect(0, 0, size, size)
  for (let i = 0; i < 2000; i++) {
    context.fillStyle = `hsl(${i * 29 % 360},70%,50%)`
    context.fillRect(i * 137 % size, i * 73 % size, 13 + i % 90, 5 + i % 28)
  }
  context.font = '18px monospace'
  context.fillStyle = '#111'
  for (let i = 0; i < 200; i++) context.fillText(`Terminal image performance sample ${i}`, i * 83 % size, i * 61 % size)
  const data = canvas.toDataURL('image/png').split(',')[1]
  canvas.width = canvas.height = 0
  return data
}
