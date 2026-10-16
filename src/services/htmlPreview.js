import { invoke } from '@tauri-apps/api/core'

export function openHtmlPreview({ path, content, workspacePath }) {
  return invoke('html_preview_open', { path, content, workspacePath: workspacePath || null })
}

export function closeHtmlPreview(id) {
  return invoke('html_preview_close', { id })
}
