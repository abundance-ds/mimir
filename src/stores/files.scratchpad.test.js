import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { useFileStore } from './files.js'
import { useScratchpadStore } from './scratchpad.js'
import { saveFile, saveFileDialog } from '../services/fileSystem.js'
import { resolveScratchpad, saveScratchpad, scratchpadSnapshot } from '../services/scratchpad.js'

vi.mock('../services/fileSystem.js', () => ({ openFileDialog: vi.fn(), saveFileDialog: vi.fn(), saveFile: vi.fn() }))
vi.mock('../services/scratchpad.js', () => ({ resolveScratchpad: vi.fn(), saveScratchpad: vi.fn(), scratchpadSnapshot: vi.fn() }))
const path = '/project/.mimir/scratchpad.md'
const other = '/another/.mimir/scratchpad.md'
const snapshot = (content, target = path) => ({ path: target, content, history: [{ time: 1, content }] })

beforeEach(() => {
  vi.resetAllMocks()
  window.__TAURI_INTERNALS__ = {}
  resolveScratchpad.mockImplementation(async value => [path, other].includes(value) ? value : null)
  scratchpadSnapshot.mockImplementation(async target => snapshot('Saved', target))
  saveScratchpad.mockImplementation(async (target, content) => snapshot(content, target))
})
afterEach(() => { delete window.__TAURI_INTERNALS__ })

async function openScratchpad() {
  const scratchpad = useScratchpadStore()
  await scratchpad.refresh(path)
  const files = useFileStore()
  await files.openFile(path, 'Saved')
  files.setWorkspaceScope('/project', ['/project', '/another'])
  return { files, scratchpad }
}

describe('project Scratchpad file integration', () => {
  it('hides the other project without closing or losing its dirty document', async () => {
    const { files } = await openScratchpad()
    const document = files.currentFile
    files.updateContent('Unsaved A')
    await files.openFile(other, 'B saved')
    files.setWorkspaceScope('/another', ['/project', '/another'])
    expect(files.currentFile.path).toBe(other)
    expect(files.visibleOpenFiles).toHaveLength(1)
    await files.save(document)
    expect(saveScratchpad).toHaveBeenCalledWith(path, 'Unsaved A', 'Saved')
    expect(files.currentFile.content).toBe('B saved')
    files.setWorkspaceScope('/project', ['/project', '/another'])
    expect(files.currentFile).toBe(document)
    expect(files.openFiles).toHaveLength(2)
  })

  it('deduplicates direct opens and does not adopt a root scratchpad.md', async () => {
    const { files } = await openScratchpad()
    const document = files.currentFile
    files.updateContent('Dirty')
    await files.openFile(path, 'Stale', { preview: true })
    expect(files.currentFile).toBe(document)
    expect(document).toMatchObject({ content: 'Dirty', preview: false })
    await files.openFile('/project/scratchpad.md', 'Ordinary document')
    expect(files.currentFile.meta?.scratchpad).not.toBe(true)
  })

  it('uses native canonical paths when the selected folder is a symbolic-link name', async () => {
    const { files, scratchpad } = await openScratchpad()
    scratchpad.workspaces['/project-alias'] = path
    files.setWorkspaceScope('/project-alias', ['/project-alias', '/another'])
    expect(files.currentFile.path).toBe(path)
    expect(files.pathIsVisible(path)).toBe(true)
    files.setWorkspaceScope('/another', ['/project-alias', '/another'])
    expect(files.visibleOpenFiles.some(file => file.path === path)).toBe(false)
  })

  it('exports a copy without moving the Scratchpad or changing its dirty state', async () => {
    const { files } = await openScratchpad()
    files.updateContent('Draft email')
    saveFileDialog.mockResolvedValue('/project/email.md')
    await files.saveAs()
    expect(saveFile).toHaveBeenCalledWith('/project/email.md', 'Draft email')
    expect(files.currentFile).toMatchObject({ path, content: 'Draft email', dirty: true })
    expect(saveScratchpad).not.toHaveBeenCalled()
  })

  it('uses the checked writer when Save As chooses the same document', async () => {
    const { files } = await openScratchpad()
    files.updateContent('Draft email')
    saveFileDialog.mockResolvedValue(path)
    await files.saveAs()
    expect(saveFile).not.toHaveBeenCalled()
    expect(saveScratchpad).toHaveBeenCalledWith(path, 'Draft email', 'Saved')
  })

  it('retains the dirty buffer and baseline after failure', async () => {
    const { files } = await openScratchpad()
    files.updateContent('Human text')
    saveScratchpad.mockRejectedValueOnce(new Error('Disk full'))
    await expect(files.save()).rejects.toThrow('Disk full')
    expect(files.currentFile).toMatchObject({ content: 'Human text', dirty: true, scratchpadBase: 'Saved', saveState: 'failed' })
  })
})
