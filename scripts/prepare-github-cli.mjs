// Cargo runs this at build time. The installed app only reads the bundled helper.
import { createHash, randomUUID } from 'node:crypto'
import { spawnSync } from 'node:child_process'
import { mkdir, readFile, rename, rm, writeFile } from 'node:fs/promises'
import { dirname, join } from 'node:path'
import { fileURLToPath } from 'node:url'

const version = '2.108.0'
const assets = {
  'aarch64-apple-darwin': ['macOS_arm64', '1d64e18a3b08c9c22109179b4c7e71efee59851afdcf36a67f0dbedbb77dc509'],
  'x86_64-apple-darwin': ['macOS_amd64', '6cbee34b495083414c5d24539741b1cd0628ac96f8ee1007ca205f1a4a3f50c4'],
  'x86_64-unknown-linux-gnu': ['linux_amd64', '09e70fd99387e52be0194131aafbac111d3404970ccc0a936f77654bba5f691e'],
  'aarch64-unknown-linux-gnu': ['linux_arm64', '46bb1b078dc84ce817b6a14dc1eeb3e1d7c7e6c16f61a84b73ed8a2f4466df02'],
  'x86_64-pc-windows-msvc': ['windows_amd64', 'fbf16c540c4c167fd0b55da15e52cd62ee47a36bdb54e3092583699eff301ef7'],
  'aarch64-pc-windows-msvc': ['windows_arm64', 'b5c83ab9c836e89ebbe779902495565903b9eddf98688c7bf4af8898693c087e'],
}
const target = process.argv[2]
const asset = assets[target]
if (!asset) throw new Error(`No GitHub helper is configured for ${target}.`)
const [platform, expected] = asset
const root = fileURLToPath(new URL('../src-tauri/', import.meta.url))
const stem = `gh_${version}_${platform}`
const archive = stem + (platform.startsWith('linux') ? '.tar.gz' : '.zip')
const cache = join(root, 'target', 'github-cli', archive)
const windows = platform.startsWith('windows')
const destination = join(root, 'binaries', 'mimir-gh-' + target + (windows ? '.exe' : ''))
const hash = data => createHash('sha256').update(data).digest('hex')

async function readOptional(path) {
  try { return await readFile(path) } catch (error) {
    if (error.code !== 'ENOENT') throw error
  }
}
async function replaceFile(path, bytes, mode) {
  await mkdir(dirname(path), { recursive: true })
  const temp = path + '.' + randomUUID()
  try {
    await writeFile(temp, bytes, { mode })
    await rename(temp, path)
  } finally { await rm(temp, { force: true }) }
}

let bytes = await readOptional(cache)
if (!bytes || hash(bytes) !== expected) {
  const url = `https://github.com/cli/cli/releases/download/v${version}/${archive}`
  const response = await fetch(url, { signal: AbortSignal.timeout(120000) })
  if (!response.ok) throw new Error(`Could not download ${archive}: HTTP ${response.status}`)
  bytes = Buffer.from(await response.arrayBuffer())
  if (hash(bytes) !== expected) throw new Error(`Checksum mismatch for ${archive}`)
  await replaceFile(cache, bytes, 0o644)
}
// BSD tar (macOS and Windows) also reads ZIP. Linux release archives use gzip.
const member = windows ? 'bin/gh.exe' : stem + '/bin/gh'
const result = spawnSync('tar', ['-xOf', cache, member], { maxBuffer: 128 * 1024 * 1024 })
if (result.error) throw result.error
if (result.status !== 0 || !result.stdout.length) throw new Error(`Could not extract ${member}: ${result.stderr}`)
const existing = await readOptional(destination)
if (!existing?.equals(result.stdout)) await replaceFile(destination, result.stdout, 0o755)
