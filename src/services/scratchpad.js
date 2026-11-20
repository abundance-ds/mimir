import { invoke } from '@tauri-apps/api/core'

export const scratchpadSnapshot = path => invoke('scratchpad_snapshot', { path })
export const saveScratchpad = (path, content, expected) => invoke('scratchpad_save', { path, content, expected })
export const resolveScratchpad = path => invoke('scratchpad_resolve', { path })
export const prepareScratchpad = workspace => invoke('scratchpad_prepare', { workspace })
export const scratchpadMigration = (dismiss = false) => invoke('scratchpad_migration', { dismiss })
