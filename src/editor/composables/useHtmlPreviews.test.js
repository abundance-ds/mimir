import { effectScope, nextTick } from 'vue'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { useFileStore } from '../../stores/files.js'
import { useHtmlPreviews } from './useHtmlPreviews.js'
import { openHtmlPreview, closeHtmlPreview } from '../../services/htmlPreview.js'
import { readFile } from '../../services/fileSystem.js'

vi.mock('../../services/htmlPreview.js', () => ({ openHtmlPreview: vi.fn(), closeHtmlPreview: vi.fn(async () => {}) }))
vi.mock('../../services/fileSystem.js', () => ({ readFile: vi.fn(async () => '<p>disk</p>'), saveFile: vi.fn() }))
let scope, previews, files
beforeEach(() => {
  vi.clearAllMocks()
  openHtmlPreview.mockImplementation(async () => ({ id: `native-${openHtmlPreview.mock.calls.length}`, url: `html-preview://page-${openHtmlPreview.mock.calls.length}.localhost/index.html` }))
  scope = effectScope()
  files = useFileStore()
  previews = scope.run(() => useHtmlPreviews(files))
})
afterEach(() => { previews.dispose(); scope.stop() })

async function source(path = '/work/index.html') {
  await files.openFile(path, '<p>source</p>', { preview: true, workspacePath: '/work' })
  return files.currentFile
}

describe('rendered HTML tabs', () => {
  it('uses the buffer, reuses the tab, and leaves page state alone until refresh', async () => {
    const file = await source()
    files.updateContent('<p>unsaved</p>')
    await previews.render(file)
    const entry = previews.active.value
    expect(file.preview).toBe(false)
    expect(openHtmlPreview).toHaveBeenCalledWith({ path: file.path, content: '<p>unsaved</p>', workspacePath: '/work' })
    files.updateContent('<p>unfinished')
    previews.activeId.value = null
    previews.activeId.value = entry.id
    expect(entry.content).toBe('<p>unsaved</p>')
    expect(entry.revision).toBe(1)
    await previews.render(file)
    expect(previews.entries.value).toHaveLength(1)
    expect(entry.content).toBe('<p>unfinished')
    expect(entry.revision).toBe(2)
    expect(closeHtmlPreview).toHaveBeenCalledWith('native-1')
    expect(file.dirty).toBe(true)
    expect(readFile).not.toHaveBeenCalled()
  })

  it('follows source renames and reads disk after the source closes', async () => {
    const file = await source()
    await previews.render(file)
    const entry = previews.active.value
    files.moveWorkspacePath('/work/index.html', '/work/renamed.html')
    expect(entry.path).toBe('/work/renamed.html')
    expect(entry.revision).toBe(1)
    files.closeFile(files.openFiles.indexOf(file), { ensureOne: false })
    files.moveWorkspacePath('/work/renamed.html', '/work/closed.html')
    await previews.refresh(entry)
    expect(readFile).toHaveBeenCalledWith('/work/closed.html')
    expect(entry.content).toBe('<p>disk</p>')
    expect(entry.revision).toBe(2)
  })

  it('retains the loaded page and reports a failed refresh', async () => {
    await previews.render(await source())
    const entry = previews.active.value
    openHtmlPreview.mockRejectedValueOnce(new Error('File is missing.'))
    await previews.refresh()
    expect(entry).toMatchObject({ revision: 1, locationId: 'native-1', error: 'File is missing.', busy: false })
    expect(closeHtmlPreview).not.toHaveBeenCalled()
  })

  it('reattaches a reopened source before a Save As changes its path', async () => {
    const file = await source()
    await previews.render(file)
    const entry = previews.active.value
    files.closeFile(files.openFiles.indexOf(file), { ensureOne: false })
    const reopened = await source()
    expect(reopened.id).not.toBe(file.id)
    expect(entry.sourceFileId).toBe(reopened.id)
    reopened.path = '/work/copy.html'
    expect(entry.path).toBe('/work/copy.html')
    await previews.refresh(entry)
    expect(openHtmlPreview).toHaveBeenLastCalledWith({ path: reopened.path, content: reopened.content, workspacePath: '/work' })
    expect(previews.entries.value).toHaveLength(1)
  })

  it('releases a pending native page after the tab closes', async () => {
    let finish
    openHtmlPreview.mockImplementationOnce(() => new Promise(resolve => { finish = resolve }))
    const pending = previews.render(await source())
    const entry = previews.active.value
    previews.close(entry.id)
    finish({ id: 'late', url: 'html-preview://late.localhost/index.html' })
    await pending
    expect(previews.entries.value).toEqual([])
    expect(closeHtmlPreview).toHaveBeenCalledWith('late')
  })

  it('hides project previews during a workspace switch without reloading them', async () => {
    files.setWorkspaceScope('/work', ['/work', '/other'])
    await previews.render(await source())
    const entry = previews.active.value
    files.setWorkspaceScope('/other', ['/work', '/other'])
    await nextTick()
    expect(previews.visible.value).toBe(false)
    expect(previews.tabs.value).toEqual([])
    expect(previews.entries.value).toHaveLength(1)
    files.setWorkspaceScope('/work', ['/work', '/other'])
    previews.activeId.value = entry.id
    expect(previews.active.value.revision).toBe(1)
    expect(openHtmlPreview).toHaveBeenCalledTimes(1)
  })
})
