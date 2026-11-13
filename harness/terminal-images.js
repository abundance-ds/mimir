export async function runTerminalImageChecks() {
    const { Terminal } = await import('@xterm/xterm')
    const { SerializeAddon } = await import('@xterm/addon-serialize')
    const { WebglAddon } = await import('@xterm/addon-webgl')
    const { createTerminalImages } = await import('/src/mimir/activities/terminalImages.js')
    const { encodeTerminalCheckpoint, decodeTerminalCheckpoint } = await import('/src/mimir/activities/terminalCheckpoint.js')
    const check = (value, message) => { if (!value) throw new Error(message) }
    const settle = async () => { for (let i = 0; i < 4; i++) await new Promise(requestAnimationFrame) }
    const make = () => {
      const element = document.createElement('div')
      document.querySelector('#terminal').append(element)
      const terminal = new Terminal({ cols: 40, rows: 12, scrollback: 10000, allowProposedApi: true, fontSize: 14 })
      terminal.open(element)
      const serializer = new SerializeAddon()
      terminal.loadAddon(serializer)
      const images = createTerminalImages(terminal)
      return { terminal, serializer, images, element, write: data => new Promise(resolve => terminal.write(data, resolve)) }
    }
    const pixels = (instance, channel = 0) => {
      const canvas = instance.element.querySelector('.xterm-image-layer-top')
      if (!canvas) return 0
      const data = canvas.getContext('2d').getImageData(0, 0, canvas.width, canvas.height).data
      let count = 0
      for (let i = 0; i < data.length; i += 4) if (data[i + channel] > 200 && data[i + (channel === 0 ? 2 : 0)] < 50 && data[i + 3] > 200) count++
      return count
    }
    const png = document.createElement('canvas')
    png.width = 80; png.height = 80
    const context = png.getContext('2d')
    context.fillStyle = '#ff0000'; context.fillRect(0, 0, 80, 40)
    context.fillStyle = '#0000ff'; context.fillRect(0, 40, 80, 40)
    const data = png.toDataURL().split(',')[1]
    window.terminalImagePng = data
    window.checkPiImageFrames = async frames => {
      const pi = make()
      const counts = []
      try {
        for (const frame of frames) {
          pi.terminal.resize(frame.cols, frame.rows)
          // Exercise transport boundaries inside APC headers and base64 data.
          for (let offset = 0; offset < frame.output.length; offset += 97) await pi.write(frame.output.slice(offset, offset + 97))
          await settle()
          counts.push(pixels(pi))
          const hasImage = /\x1b_Ga=[Tp],/.test(frame.output)
          check(hasImage ? counts.at(-1) > 100 : counts.at(-1) === 0, `Real Pi frame lost images: ${JSON.stringify(counts)}`)
          const state = await pi.images.snapshot()
          check((!hasImage || state?.images.length > 0) && state?.uploads.length > 0, 'Real Pi image state is incomplete')
          const text = pi.serializer.serialize({ scrollback: 10000 })
          pi.terminal.reset()
          await pi.write(text)
          await pi.images.restore(state)
          await settle()
          check(pixels(pi) === counts.at(-1), 'Real Pi checkpoint changed image pixels')
        }
        return counts
      } finally {
        if (!window.keepTerminalImages) { pi.images.dispose(); pi.terminal.dispose(); pi.element.remove() }
      }
    }
    const upload = `\x1b_Ga=T,f=100,i=7,c=8,r=4,C=1,q=2;${data}\x1b\\`
    const placement = '\x1b_Ga=p,i=7,c=8,r=4,C=1,q=2\x1b\\'
    const begin = '\x1b[?2026h', end = '\x1b[?2026l'
    const frame = image => begin + '\x1b_Ga=d,d=a,q=2\x1b\\\x1b[2;1H\x1b[2K' + image
      + '\x1b[3;1H\x1b[2K\x1b[4;1H\x1b[2K\x1b[5;1H\x1b[2K\x1b[10;1Hprompt' + end
    const source = make()
    await source.write('\x1b[?1049h' + frame(upload))
    await settle()
    const first = pixels(source)
    check(first > 1000, `First image is missing: ${first}`)
    await source.write(frame(placement))
    await settle()
    check(pixels(source) === first, 'Placement-only redraw lost image data or tiles')
    const saved = encodeTerminalCheckpoint(source.serializer.serialize({ scrollback: 10000 }), await source.images.snapshot())
    const restored = make()
    const state = decodeTerminalCheckpoint({ formatVersion: 2, data: saved })
    await restored.write(state.text)
    await restored.images.restore(state.images)
    await settle()
    check(pixels(restored) === first, 'Checkpoint lost image pixels')
    const evicted = make()
    await evicted.write(state.text)
    await evicted.images.restore({ ...state.images, images: [], uploads: [], links: [] })
    await settle()
    const placeholder = evicted.element.querySelector('.xterm-image-layer-top')
    check(placeholder && placeholder.getContext('2d').getImageData(0, 0, placeholder.width, placeholder.height).data.some((value, index) => index % 4 === 3 && value > 0), 'Evicted checkpoint images have no placeholder')
    evicted.images.dispose(); evicted.terminal.dispose(); evicted.element.remove()
    // Compressed checkpoint PNGs can expand beyond the decoded store limit.
    // Restore newest-first input without trapping the store's ID-based eviction.
    const bounded = make()
    const large = document.createElement('canvas')
    large.width = large.height = 1024
    large.getContext('2d').fillRect(0, 0, 1024, 1024)
    const largePng = large.toDataURL().split(',')[1]
    const ids = Array.from({ length: 8 }, (_, i) => i + 1)
    await bounded.images.restore({
      images: [...ids].reverse().map(id => ({ id, type: 'normal', png: largePng, cell: { width: 8, height: 16 }, layer: 'top', z: 0 })),
      uploads: [], links: [], cells: ids.map(id => ['normal', id, 0, id, 0, 1]),
    })
    check((await bounded.images.snapshot()).images.length === 7, 'Checkpoint restore exceeded decoded image storage')
    bounded.images.dispose(); bounded.terminal.dispose(); bounded.element.remove()
    large.width = large.height = 0
    await restored.write(frame(placement))
    await settle()
    check(pixels(restored) === first, 'Checkpoint lost upload needed for next redraw')
    const webgl = new WebglAddon()
    restored.terminal.loadAddon(webgl)
    restored.terminal.refresh(0, 11)
    await settle()
    check(pixels(restored) > first * 0.8, `WebGL transition lost images: ${pixels(restored)} of ${first}`)
    restored.terminal.resize(28, 10)
    await restored.write(frame(placement))
    await settle()
    check(pixels(restored) > first * 0.8, 'Resize lost images')
    await restored.write(frame('\x1b_Ga=p,i=7,c=8,r=2,y=40,h=40,C=1,q=2\x1b\\'))
    await settle()
    check(pixels(restored) === 0 && pixels(restored, 2) > first * 0.8, 'Partial viewport crop shows the wrong source region')
    restored.element.style.display = 'none'
    await restored.write(frame(placement))
    restored.element.style.display = ''
    restored.terminal.refresh(0, 9)
    await settle()
    check(pixels(restored) > first * 0.8, 'Hidden terminal lost image state')
    webgl.dispose()
    restored.terminal.refresh(0, 9)
    await settle()
    check(pixels(restored) > first * 0.8, `DOM fallback lost images: ${pixels(restored)} of ${first}`)
    restored.terminal.options.fontSize = 18
    await settle()
    check(pixels(restored) > first && pixels(restored, 2) > first, 'Font resize lost image tiles')
    await restored.write('\x1b_Ga=d,d=A,q=2\x1b\\')
    await settle()
    check(pixels(restored) === 0, 'Explicit deletion left stale images')
    await restored.write(placement)
    await settle()
    check(pixels(restored) === 0, 'Deleted upload was reused')
    source.terminal.reset()
    await source.write('\x1b_Ga=T,f=100,i=8,m=1;')
    check(!source.images.canCheckpoint(), 'Partial image was checkpointable')
    await source.write(data + '\x1b\\')
    check(!source.images.canCheckpoint(), 'Multipart upload was checkpointable')
    await source.write('\x1b_Gm=0;\x1b\\')
    check(source.images.canCheckpoint(), 'Completed upload did not release checkpoint')
    source.terminal.reset()
    await source.write('normal buffer\r\n' + upload + '\x1b[9;1Htext after image')
    const normal = { text: source.serializer.serialize({ scrollback: 10000 }), images: await source.images.snapshot() }
    await settle()
    const normalPixels = pixels(source)
    source.terminal.reset()
    await source.write(normal.text)
    await source.images.restore(normal.images)
    await settle()
    check(normalPixels > 100 && pixels(source) === normalPixels, 'Normal buffer image checkpoint failed')
    for (let id = 20; id < 26; id++) await source.write(`\x1b_Ga=t,f=100,i=${id},m=1;${data}\x1b\\`)
    source.terminal.reset()
    check(source.images.canCheckpoint(), 'Reset retained unfinished images')
    const pngBytes = Uint8Array.from(atob(data), char => char.charCodeAt(0))
    const compressed = new Uint8Array(await new Response(new Blob([pngBytes]).stream()
      .pipeThrough(new CompressionStream('deflate'))).arrayBuffer())
    await source.write(upload.replace('f=100,', 'f=100,o=z,').replace(data, btoa(String.fromCharCode(...compressed))))
    await settle()
    check(pixels(source) > 100, 'Compressed image did not render')
    source.terminal.reset()
    const oversized = new Uint8Array(pngBytes)
    const header = new DataView(oversized.buffer)
    header.setUint32(16, 4096); header.setUint32(20, 4096)
    const createBitmap = window.createImageBitmap
    let decoded = false
    window.createImageBitmap = (...args) => { decoded = true; return createBitmap(...args) }
    try {
      await source.write(upload.replace(data, btoa(String.fromCharCode(...oversized))))
      check(!decoded, 'Oversized image reached the browser pixel decoder')
    } finally { window.createImageBitmap = createBitmap }
    for (const instance of [source, restored]) { instance.images.dispose(); instance.terminal.dispose(); instance.element.remove() }
    return { firstImagePixels: first, checkpointBytes: saved.length }
}
