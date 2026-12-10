import { beforeEach, describe, expect, it, vi } from 'vitest'
import { createPinia, setActivePinia } from 'pinia'

vi.mock('../services/fileIndex.js', () => ({
  openWorkspaceIndex: vi.fn(),
  listIndexedFiles: vi.fn(),
  lookupIndexedPaths: vi.fn(),
  getLastIndexTotal: vi.fn(),
  filterIndexedFiles: vi.fn(),
  refreshWorkspaceIndex: vi.fn(),
  beginContentSearch: vi.fn(),
  cancelContentSearch: vi.fn(),
  searchIndexedContent: vi.fn(),
}))
vi.mock('../services/workspaceFileOperations.js', () => ({
  listWorkspaceDirectory: vi.fn(),
}))

import * as api from '../services/fileIndex.js'
import { listWorkspaceDirectory } from '../services/workspaceFileOperations.js'
import { loadIpcFixture } from '../test/ipcFixtures.js'
import { useFileStore } from './files.js'
import { useSettingsStore } from './settings.js'
import { useWorkspaceFilesStore } from './workspaceFiles.js'

// Golden Rust payloads: recent-first index of /w/new.md and /w/src/old.rs, a
// /w directory listing (docs/, new.md), and a content-search report whose only
// match hits src/old.rs.
const files = loadIpcFixture('file_index_files')
const searchReport = loadIpcFixture('file_index_search')

describe('workspace files store', () => {
  beforeEach(() => {
    setActivePinia(createPinia())
    vi.resetAllMocks()
    api.openWorkspaceIndex.mockResolvedValue(files)
    api.listIndexedFiles.mockResolvedValue(files)
    api.lookupIndexedPaths.mockResolvedValue([])
    api.getLastIndexTotal.mockReturnValue(null)
    api.filterIndexedFiles.mockResolvedValue([{ file: files[1], score: 44 }])
    api.refreshWorkspaceIndex.mockResolvedValue(loadIpcFixture('file_index_refresh'))
    api.beginContentSearch.mockResolvedValue({ requestGeneration: 1, workspaceGeneration: 1 })
    api.searchIndexedContent.mockResolvedValue(searchReport)
    listWorkspaceDirectory.mockResolvedValue(loadIpcFixture('workspace_file_list_directory'))
  })

  it('switches the file actions and shows the directory before the index scan ends', async () => {
    const store = useWorkspaceFilesStore()
    let finish
    api.openWorkspaceIndex.mockImplementationOnce((path, selectRoot) => {
      selectRoot()
      return new Promise(resolve => { finish = resolve })
    })
    const onReady = vi.fn()
    const pending = store.openWorkspace('/new', onReady)
    expect(onReady).toHaveBeenCalledOnce()
    expect(store.workspacePath).toBe('/new')
    expect(store.loading).toBe(true)
    await vi.waitFor(() => expect(store.directoryEntries.length).toBeGreaterThan(0))
    finish(files)
    await pending
    expect(store.files).toEqual(files)
    expect(store.loading).toBe(false)
  })

  it('restores expanded folders when returning to a workspace', async () => {
    const store = useWorkspaceFilesStore()
    await store.openWorkspace('/alpha')
    await store.toggleDirectory('docs')
    await store.openWorkspace('/beta')
    expect([...store.expandedDirectories]).toEqual([])
    await store.openWorkspace('/alpha')
    expect([...store.expandedDirectories]).toEqual(['docs'])
    expect(listWorkspaceDirectory).toHaveBeenLastCalledWith('docs')

    store.collapseAllDirectories()
    await store.openWorkspace('/beta')
    await store.toggleDirectory('src')
    await store.openWorkspace('/alpha')
    expect([...store.expandedDirectories]).toEqual([])
    await store.openWorkspace('/beta')
    expect([...store.expandedDirectories]).toEqual(['src'])
  })

  it.each(['toggle', 'reveal'])('keeps folders collapsed after a pending %s finishes', async action => {
    const store = useWorkspaceFilesStore()
    await store.openWorkspace('/w')
    await store.toggleDirectory('docs')
    let finishLoad
    listWorkspaceDirectory.mockImplementationOnce(() => new Promise(resolve => { finishLoad = resolve }))

    const pending = action === 'toggle'
      ? store.toggleDirectory('src')
      : store.revealTreePath('src/deep/file.md')
    store.collapseAllDirectories()
    await store.toggleDirectory('new-folder')
    finishLoad([])
    await pending

    expect([...store.expandedDirectories]).toEqual(['new-folder'])
    expect(listWorkspaceDirectory).not.toHaveBeenCalledWith('src/deep')
    // The loaded children remain cached for the next explicit expansion.
    const calls = listWorkspaceDirectory.mock.calls.length
    await store.toggleDirectory('src')
    expect([...store.expandedDirectories]).toEqual(['new-folder', 'src'])
    expect(listWorkspaceDirectory).toHaveBeenCalledTimes(calls)
  })

  it('keeps folders collapsed during workspace restoration', async () => {
    const store = useWorkspaceFilesStore()
    await store.openWorkspace('/alpha')
    await store.toggleDirectory('docs')
    await store.openWorkspace('/beta')
    let finishLoad
    listWorkspaceDirectory.mockImplementation(directory => directory === 'docs'
      ? new Promise(resolve => { finishLoad = resolve })
      : Promise.resolve([]))

    const restoring = store.openWorkspace('/alpha')
    await vi.waitFor(() => expect(finishLoad).toBeTypeOf('function'))
    await store.toggleDirectory('src')
    store.collapseAllDirectories()
    finishLoad([])
    await restoring

    expect([...store.expandedDirectories]).toEqual([])
  })

  it('opens a workspace as a recent-first review inbox', async () => {
    const store = useWorkspaceFilesStore()
    await store.openWorkspace('/w')

    expect(store.workspacePath).toBe('/w')
    expect(store.files.map((file) => file.relativePath)).toEqual(['new.md', 'src/old.rs'])
    expect(listWorkspaceDirectory).toHaveBeenCalledWith('')
    expect(store.directoryEntries.map((entry) => entry.name)).toEqual(['docs', 'new.md'])
    expect(store.selectionIndex).toBe(0)
  })

  it('navigates directories and exposes a root-aware breadcrumb', async () => {
    const store = useWorkspaceFilesStore()
    await store.openWorkspace('/w')
    listWorkspaceDirectory.mockResolvedValueOnce([{
      path: '/w/docs/guide.md',
      relativePath: 'docs/guide.md',
      name: 'guide.md',
      isDirectory: false,
    }])

    await store.openDirectory('docs')

    expect(listWorkspaceDirectory).toHaveBeenLastCalledWith('docs')
    expect(store.currentDirectory).toBe('docs')
    expect(store.breadcrumbs).toEqual([
      { label: 'workspace', path: '' },
      { label: 'docs', path: 'docs' },
    ])
    expect(store.directoryEntries[0].name).toBe('guide.md')

    await store.openParentDirectory()
    expect(store.currentDirectory).toBe('')
  })

  it('keeps precise directory errors and preserves the previous location on failure', async () => {
    const store = useWorkspaceFilesStore()
    await store.openWorkspace('/w')
    listWorkspaceDirectory.mockRejectedValueOnce(new Error('Permission denied for docs'))

    await expect(store.openDirectory('docs')).rejects.toThrow('Permission denied for docs')

    expect(store.currentDirectory).toBe('')
    expect(store.directoryError).toBe('Permission denied for docs')
  })

  it('uses Rust fuzzy filtering and keeps selection valid', async () => {
    const store = useWorkspaceFilesStore()
    await store.openWorkspace('/w')

    await store.setQuery('old')

    expect(api.filterIndexedFiles).toHaveBeenCalledWith('old', 250)
    expect(store.visibleFiles).toEqual([files[1]])
    expect(store.selectedFile).toEqual(files[1])
  })

  it('ignores a stale fuzzy result when a newer query finishes first', async () => {
    const store = useWorkspaceFilesStore()
    await store.openWorkspace('/w')
    let resolveOld
    api.filterIndexedFiles
      .mockImplementationOnce(() => new Promise((resolve) => { resolveOld = resolve }))
      .mockResolvedValueOnce([{ file: files[0], score: 80 }])

    const oldSearch = store.setQuery('old')
    await store.setQuery('new')
    resolveOld([{ file: files[1], score: 90 }])
    await oldSearch

    expect(store.query).toBe('new')
    expect(store.visibleFiles).toEqual([files[0]])
  })

  it('moves keyboard selection with bounded wraparound', async () => {
    const store = useWorkspaceFilesStore()
    await store.openWorkspace('/w')

    store.moveSelection(-1)
    expect(store.selectedFile).toEqual(files[1])
    store.moveSelection(1)
    expect(store.selectedFile).toEqual(files[0])
  })

  it('refreshes external writes and reloads only when the index changed', async () => {
    const store = useWorkspaceFilesStore()
    await store.openWorkspace('/w')
    await store.refresh()

    expect(api.listIndexedFiles).toHaveBeenCalledTimes(1)
    expect(listWorkspaceDirectory).toHaveBeenCalledTimes(2)
    expect(store.files).toEqual(files)
  })

  it('does not poll and rebuild the entire workspace index while Files is idle', async () => {
    vi.useFakeTimers()
    try {
      const store = useWorkspaceFilesStore()
      await store.openWorkspace('/w')
      api.refreshWorkspaceIndex.mockClear()

      await vi.advanceTimersByTimeAsync(10_000)

      expect(api.refreshWorkspaceIndex).not.toHaveBeenCalled()
    } finally {
      vi.useRealTimers()
    }
  })

  it('applies watcher metadata deltas without refetching the complete index', async () => {
    const store = useWorkspaceFilesStore()
    await store.openWorkspace('/w')
    store.treeChildren = {
      '': [],
      src: [],
      docs: [],
    }
    api.listIndexedFiles.mockClear()
    listWorkspaceDirectory.mockClear()

    await store.applyWorkspaceChange({
      report: { added: 0, changed: 1, removed: 0, total: 2 },
      paths: ['/w/src/old.rs'],
      replaceAll: false,
      files: [{
        ...files[1],
        mtime: files[0].mtime + 60_000,
        size: 14,
      }],
    })

    expect(api.listIndexedFiles).not.toHaveBeenCalled()
    expect(store.files.map(file => file.relativePath)).toEqual(['src/old.rs', 'new.md'])
    expect(store.files[0].size).toBe(14)
    expect(listWorkspaceDirectory).toHaveBeenCalledTimes(1)
    expect(listWorkspaceDirectory).toHaveBeenCalledWith('src')
  })

  it('accepts an authoritative watcher snapshot after structural changes', async () => {
    const store = useWorkspaceFilesStore()
    await store.openWorkspace('/w')
    const added = {
      path: '/w/docs/new.md',
      relativePath: 'docs/new.md',
      name: 'new.md',
      mtime: files[0].mtime + 120_000,
      size: 4,
      textReadable: true,
    }
    api.listIndexedFiles.mockClear()

    await store.applyWorkspaceChange({
      report: { added: 1, changed: 0, removed: 0, total: 3 },
      paths: ['/w/docs/new.md'],
      replaceAll: true,
      files: [...files, added],
    })

    expect(api.listIndexedFiles).not.toHaveBeenCalled()
    expect(store.files[0]).toEqual(added)
  })

  it('refreshes output folders after create, rename, delete, and manual Refresh without index changes', async () => {
    const store = useWorkspaceFilesStore()
    const out = { path: '/w/out', relativePath: 'out', name: 'out', isDirectory: true }
    let outputEntries = []
    listWorkspaceDirectory.mockImplementation(async directory => directory === '' ? [out] : outputEntries)
    await store.openWorkspace('/w')
    expect(store.treeChildren['']).toEqual([out])
    expect(listWorkspaceDirectory).not.toHaveBeenCalledWith('out')
    await store.toggleDirectory('out')
    await store.setQuery('old')
    const indexedFiles = store.files
    const report = { added: 0, changed: 0, removed: 0, total: files.length }
    const entry = name => ({ path: `/w/out/${name}`, relativePath: `out/${name}`, name, isDirectory: false })

    api.filterIndexedFiles.mockClear()
    api.listIndexedFiles.mockClear()
    for (const [names, paths] of [
      [['report.md'], ['/w/out/report.md']],
      [['renamed.md'], ['/w/out/report.md', '/w/out/renamed.md']],
      [[], ['/w/out/renamed.md']],
    ]) {
      outputEntries = names.map(entry)
      listWorkspaceDirectory.mockClear()
      await store.applyWorkspaceChange({ report, paths, replaceAll: false, files: [], moves: [] })
      expect(store.treeChildren.out).toEqual(outputEntries)
      expect(listWorkspaceDirectory).toHaveBeenCalledTimes(1)
      expect(listWorkspaceDirectory).toHaveBeenCalledWith('out')
      expect(store.files).toBe(indexedFiles)
    }
    outputEntries = [entry('manual.md')]
    api.refreshWorkspaceIndex.mockResolvedValue(report)
    await store.refresh()
    expect(store.treeChildren.out).toEqual(outputEntries)
    expect(store.treeChildren['']).toEqual([out])
    expect([...store.expandedDirectories]).toEqual(['out'])
    expect(api.listIndexedFiles).not.toHaveBeenCalled()
    expect(api.filterIndexedFiles).not.toHaveBeenCalled()
    expect(store.files).toBe(indexedFiles)
  })

  it('follows watcher-recognized external moves into open tabs, recents, and file favorites', async () => {
    const store = useWorkspaceFilesStore()
    await store.openWorkspace('/w')
    const editorFiles = useFileStore()
    await editorFiles.openFile('/w/notes.md', 'body')
    // Even a dirty buffer follows its file: that is the point of the
    // reconciliation — a later save must land on the moved path.
    editorFiles.openFiles[0].dirty = true
    const settings = useSettingsStore()
    settings.set('workbenchFileFavorites', {
      '/w': [
        { relativePath: 'notes.md', isDirectory: false },
        { relativePath: 'docs', isDirectory: true },
      ],
    })

    await store.applyWorkspaceChange({
      report: { generation: 3, added: 1, removed: 1, changed: 0, total: 2 },
      paths: ['/w/notes.md', '/w/archive/notes.md'],
      replaceAll: true,
      files,
      moves: [{ from: '/w/notes.md', to: '/w/archive/notes.md' }],
    })

    expect(editorFiles.openFiles[0].path).toBe('/w/archive/notes.md')
    expect(editorFiles.openFiles[0].dirty).toBe(true)
    expect(editorFiles.recentFiles).toContain('/w/archive/notes.md')
    // The moved file favorite follows; the untouched directory favorite stays.
    expect(settings.workbenchFileFavorites['/w']).toEqual([
      { relativePath: 'archive/notes.md', isDirectory: false },
      { relativePath: 'docs', isDirectory: true },
    ])
  })

  it('cancels the prior bounded content search before starting another', async () => {
    const store = useWorkspaceFilesStore()
    await store.openWorkspace('/w')
    await store.searchContent('needle')
    api.beginContentSearch.mockResolvedValueOnce({ requestGeneration: 2, workspaceGeneration: 1 })

    await store.searchContent('next')

    expect(api.cancelContentSearch).toHaveBeenCalledWith({
      requestGeneration: 1,
      workspaceGeneration: 1,
    })
    expect(store.contentMatches[0].excerpt).toBe(searchReport.matches[0].excerpt)
  })

  it('exposes a shared reactive indexedPaths Set', async () => {
    const store = useWorkspaceFilesStore()
    await store.openWorkspace('/w')
    const firstSet = store.indexedPaths
    expect(firstSet).toBeInstanceOf(Set)
    expect(firstSet.has(files[0].path)).toBe(true)
    expect(firstSet.has(files[1].path)).toBe(true)
    expect(store.indexedPaths).toBe(firstSet)
  })

  it('ignores stale openWorkspace, loadDirectory, and loadTreeDirectory responses after switching workspaces', async () => {
    const store = useWorkspaceFilesStore()
    let finishAlphaIndex
    api.openWorkspaceIndex
      .mockImplementationOnce(() => new Promise((resolve) => { finishAlphaIndex = resolve }))
      .mockResolvedValueOnce([files[0]])

    const alphaOpen = store.openWorkspace('/alpha')
    const betaOpen = store.openWorkspace('/beta')
    await betaOpen
    expect(store.workspacePath).toBe('/beta')
    expect(store.files).toEqual([files[0]])

    finishAlphaIndex(files)
    await alphaOpen
    expect(store.workspacePath).toBe('/beta')
    expect(store.files).toEqual([files[0]])
    expect(store.loading).toBe(false)

    let finishStaleDir
    let finishStaleTree
    listWorkspaceDirectory
      .mockImplementationOnce(() => new Promise((resolve) => { finishStaleDir = resolve }))
      .mockImplementationOnce(() => new Promise((resolve) => { finishStaleTree = resolve }))
      .mockResolvedValue([{ path: '/gamma/ok.md', relativePath: 'ok.md', name: 'ok.md', isDirectory: false }])

    const staleDir = store.loadDirectory('stale-dir')
    const staleTree = store.loadTreeDirectory('stale-tree')
    await store.openWorkspace('/gamma')
    finishStaleDir([{ path: '/beta/stale.md', relativePath: 'stale.md', name: 'stale.md', isDirectory: false }])
    finishStaleTree([{ path: '/beta/tree.md', relativePath: 'tree.md', name: 'tree.md', isDirectory: false }])
    await Promise.all([staleDir, staleTree])

    expect(store.currentDirectory).toBe('')
    expect(store.directoryEntries.map(entry => entry.name)).toEqual(['ok.md'])
    expect(store.treeChildren['stale-dir']).toBeUndefined()
    expect(store.treeChildren['stale-tree']).toBeUndefined()
  })

  it('restores multiple expanded directories in parallel', async () => {
    const store = useWorkspaceFilesStore()
    await store.openWorkspace('/alpha')
    await store.toggleDirectory('docs')
    await store.toggleDirectory('src')
    await store.openWorkspace('/beta')

    const pending = new Map()
    listWorkspaceDirectory.mockImplementation((directory) => {
      if (directory === 'docs' || directory === 'src') {
        return new Promise((resolve) => { pending.set(directory, resolve) })
      }
      return Promise.resolve([])
    })

    const reopening = store.openWorkspace('/alpha')
    await vi.waitFor(() => {
      expect(pending.has('docs')).toBe(true)
      expect(pending.has('src')).toBe(true)
    })
    pending.get('src')([])
    pending.get('docs')([])
    await reopening
    expect([...store.expandedDirectories].sort()).toEqual(['docs', 'src'])
  })

  it('immediately unlistens if dispose completes while startWatching is awaiting listen', async () => {
    const { listen } = await import('@tauri-apps/api/event')
    let finishListen
    const unlisten = vi.fn()
    vi.mocked(listen).mockImplementationOnce(() => new Promise((resolve) => { finishListen = resolve }))
    window.__TAURI_INTERNALS__ = {}
    try {
      const store = useWorkspaceFilesStore()
      const watching = store.startWatching()
      await vi.waitFor(() => expect(finishListen).toBeTypeOf('function'))
      await store.dispose()
      finishListen(unlisten)
      await expect(watching).resolves.toBe(false)
      expect(unlisten).toHaveBeenCalledTimes(1)
    } finally {
      delete window.__TAURI_INTERNALS__
    }
  })

  it('tracks partial snapshots and lazily resolves older paths with caching', async () => {
    api.getLastIndexTotal.mockReturnValue(500)
    const older = {
      path: '/w/archive/older.md',
      name: 'older.md',
      relativePath: 'archive/older.md',
      mtime: 100,
      size: 12,
      textReadable: true,
    }
    api.lookupIndexedPaths.mockResolvedValueOnce([older])

    const store = useWorkspaceFilesStore()
    await store.openWorkspace('/w')
    expect(store.isIndexPartial).toBe(true)
    expect(store.indexedPaths.has(older.path)).toBe(false)

    await store.ensureEntries([files[0].path, older.path, '/w/missing.md'])
    expect(api.lookupIndexedPaths).toHaveBeenCalledTimes(1)
    expect(api.lookupIndexedPaths).toHaveBeenCalledWith([older.path, '/w/missing.md'])
    expect(store.indexedPaths.has(older.path)).toBe(true)
    expect(store.resolvedEntries.get('/w/missing.md')).toBeNull()

    // Cached hits and misses return null synchronously without repeat IPC.
    expect(store.ensureEntries([older.path, '/w/missing.md'])).toBeNull()
    expect(api.lookupIndexedPaths).toHaveBeenCalledTimes(1)
  })
})
