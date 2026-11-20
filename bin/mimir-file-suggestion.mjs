// Include the bound project Scratchpad even when Git excludes it.
// This run-local hook retains a user's fileSuggestion command when present.
import { spawnSync } from 'node:child_process'
import { readFileSync, realpathSync } from 'node:fs'
import { resolve } from 'node:path'
import { pathToFileURL } from 'node:url'

export function suggestions(input, environment = process.env, cwd = process.cwd()) {
  const query = String(JSON.parse(input || '{}').query || '').replace(/^@/, '').toLowerCase()
  const target = environment.MIMIR_SCRATCHPAD_PATH || ''
  const scratchpad = target && ('scratchpad.md'.includes(query) || target.toLowerCase().includes(query))
    ? [target] : []
  const forward = environment.MIMIR_CLAUDE_FILE_SUGGESTION
  let paths
  if (forward) {
    const result = spawnSync(forward, { shell: true, cwd, env: environment, input, encoding: 'utf8', timeout: 1500, maxBuffer: 2 * 1024 * 1024 })
    paths = (result.stdout || '').split('\n')
  } else {
    const result = spawnSync('rg', ['--files', '--hidden', '--follow', '-g', '!.git', '-g', '!node_modules'], {
      cwd, env: environment, encoding: 'utf8', timeout: 1500, maxBuffer: 8 * 1024 * 1024,
    })
    const fallback = result.error ? spawnSync('git', ['ls-files', '-co', '--exclude-standard'], {
      cwd, encoding: 'utf8', timeout: 1500, maxBuffer: 8 * 1024 * 1024,
    }).stdout : result.stdout
    paths = (fallback || '').split('\n').filter(path => path.toLowerCase().includes(query))
  }
  function sameScratchpad(path) {
    if (!target) return false
    if (resolve(cwd, path) === resolve(target)) return true
    try { return realpathSync(resolve(cwd, path)) === realpathSync(target) }
    catch { return false }
  }
  return [...new Set([...scratchpad, ...paths.filter(path => path && !sameScratchpad(path))])].slice(0, 100)
}

if (process.argv[1] && import.meta.url === pathToFileURL(process.argv[1]).href) {
  try { process.stdout.write(suggestions(readFileSync(0, 'utf8')).join('\n') + '\n') }
  catch { /* An invalid completion request must not disrupt terminal input. */ }
}
