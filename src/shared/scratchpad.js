// Path spelling only. Native Scratchpad resolution validates ownership and links.
export function scratchpadPath(workspace) {
  const root = String(workspace || '').replaceAll('\\', '/').replace(/\/+$/, '')
  return root ? `${root}/.mimir/scratchpad.md` : ''
}

export function scratchpadWorkspace(path) {
  const value = String(path || '').replaceAll('\\', '/')
  const suffix = '/.mimir/scratchpad.md'
  return value.endsWith(suffix) ? value.slice(0, -suffix.length) : ''
}
