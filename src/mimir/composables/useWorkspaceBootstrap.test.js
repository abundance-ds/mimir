import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { createPinia, setActivePinia } from 'pinia'
import { nextTick } from 'vue'

const graphApi = vi.hoisted(() => ({
  createGraphNode: vi.fn(),
  getGraphNode: vi.fn(),
  openBusinessGraph: vi.fn(),
  queryGraph: vi.fn(),
  listenForGraphChanges: vi.fn(),
  graphDiagnostics: vi.fn(),
  graphEvents: vi.fn(),
}))
const config = vi.hoisted(() => ({
  loadWorkspaceConfig: vi.fn(),
  saveWorkspaceConfig: vi.fn(),
  cachedWorkspaceConfig: vi.fn(),
  projectWorkspacePaths: vi.fn(),
}))
vi.mock('../../services/businessGraph.js', () => graphApi)
vi.mock('../../services/workspaceConfig.js', () => config)
vi.mock('../../services/agentInstructions.js', () => ({ ensureWorkspaceAgentInstructions: vi.fn() }))

import { invoke } from '@tauri-apps/api/core'
import { save } from '@tauri-apps/plugin-dialog'
import { useBusinessGraphStore } from '../../stores/businessGraph.js'
import { useWorkbenchStore } from '../../stores/workbench.js'
import { useWorkspaceBootstrap } from './useWorkspaceBootstrap.js'
import { ensureWorkspaceAgentInstructions } from '../../services/agentInstructions.js'

const teamRoot = '/home/me/.mimir/team-graph'
const project = { id: 'vandage-engagement', kind: 'project', title: 'Vandage', scopeId: 'team:main' }
const mounted = { scopes: [{ id: 'team:main', kind: 'team', root: teamRoot }], graphRevision: 1 }
const savedConfig = { version: 1, id: 'ws-vandage', project: project.id, graphScope: 'team' }
const controllers = []

function setup(overrides = {}) {
  const settings = {
    agentsTemplate: 'Custom project rules\n',
    recentWorkspaceFolders: [],
    set: vi.fn((key, value) => { settings[key] = value }),
  }
  const workspaceFiles = {
    workspacePath: '/old',
    openWorkspace: vi.fn(async path => { workspaceFiles.workspacePath = path }),
    refresh: vi.fn(async () => ({ added: 1 })),
  }
  const editorFiles = { currentFile: null, setWorkspaceScope: vi.fn(), refreshGraphDocuments: vi.fn(async () => {}) }
  const requestWorkspaceSetup = vi.fn(async () => ({ project: project.id, graphScope: 'team' }))
  const diagnostic = { value: '' }
  const bootstrap = useWorkspaceBootstrap({
    settings,
    workbench: { activeActivityId: 'files', selectWorkspaceActivity: vi.fn(), setPaneState: vi.fn() },
    activities: { byId: vi.fn(), visibleActivities: [] },
    activityRuntime: {}, launchers: { byId: vi.fn() }, appsCatalog: {},
    workspaceFiles, editorFiles, toolRuntime: {}, diagnostic, coreActivities: [],
    openCoreActivity: vi.fn(), getFocusOwner: () => 'none', requestWorkspaceSetup,
    ...overrides,
  })
  controllers.push(bootstrap)
  return { bootstrap, workspaceFiles, editorFiles, requestWorkspaceSetup, diagnostic, graph: useBusinessGraphStore() }
}

beforeEach(() => {
  setActivePinia(createPinia())
  vi.resetAllMocks()
  window.__TAURI_INTERNALS__ = {}
  vi.mocked(invoke).mockImplementation(async command => command === 'team_repository_status'
    ? { managed: true, root: teamRoot } : true)
  graphApi.openBusinessGraph.mockResolvedValue(mounted)
  graphApi.queryGraph.mockResolvedValue({ items: [project], total: 1, graphRevision: 1 })
  graphApi.listenForGraphChanges.mockResolvedValue(vi.fn())
  graphApi.graphDiagnostics.mockResolvedValue([])
  graphApi.graphEvents.mockResolvedValue({ items: [], total: 0 })
  graphApi.getGraphNode.mockResolvedValue(project)
  config.loadWorkspaceConfig.mockResolvedValue(null)
  config.saveWorkspaceConfig.mockResolvedValue(savedConfig)
  config.cachedWorkspaceConfig.mockReturnValue(savedConfig)
  vi.mocked(ensureWorkspaceAgentInstructions).mockResolvedValue({ created: false })
})
afterEach(() => {
  controllers.splice(0).forEach(bootstrap => bootstrap.dispose())
  delete window.__TAURI_INTERNALS__
})

describe('workspace Graph hydration', () => {
  it('links the current workspace through setup without switching its folder', async () => {
    const { bootstrap, graph, workspaceFiles, requestWorkspaceSetup } = setup()
    await bootstrap.openWorkspace('/new', { activate: false })
    config.loadWorkspaceConfig.mockResolvedValue({ id: 'ws-vandage', graphScope: 'team' })
    requestWorkspaceSetup.mockClear()
    workspaceFiles.openWorkspace.mockClear()
    await bootstrap.configureWorkspace()
    expect(requestWorkspaceSetup).toHaveBeenCalledWith(expect.objectContaining({ path: '/new', projects: [project] }))
    expect(config.saveWorkspaceConfig).toHaveBeenLastCalledWith('/new', { id: 'ws-vandage', project: project.id, graphScope: 'team' })
    expect(graph.workspaceProjectId).toBe(project.id)
    expect(workspaceFiles.openWorkspace).not.toHaveBeenCalled()
  })

  it('does not apply workspace setup after the active folder changes', async () => {
    const { bootstrap, workspaceFiles, requestWorkspaceSetup } = setup()
    let finish
    requestWorkspaceSetup.mockImplementation(() => new Promise(resolve => { finish = resolve }))
    const pending = bootstrap.configureWorkspace()
    await vi.waitFor(() => expect(requestWorkspaceSetup).toHaveBeenCalled())
    workspaceFiles.workspacePath = '/different'
    finish({ project: project.id, graphScope: 'team' })
    await pending
    expect(config.saveWorkspaceConfig).not.toHaveBeenCalled()
  })

  it('shows the saved terminal at startup and keeps a later user selection', async () => {
    delete window.__TAURI_INTERNALS__
    const workbench = useWorkbenchStore()
    const { bootstrap, workspaceFiles } = setup({
      settings: { settingsReady: true, mimirWorkspaceFolder: '/new', recentWorkspaceFolders: [],
        workbenchLayout: { activeActivityId: 'terminal:saved', openTabIds: ['terminal:saved'] }, set: vi.fn() },
      workbench,
      activities: { byId: id => id ? { id, kind: 'terminal', workspacePath: '/new' } : null, visibleActivities: [] },
      launchers: { load: vi.fn() }, activityRuntime: { initialize: vi.fn() },
      appsCatalog: { load: vi.fn(), apps: [] }, toolRuntime: { start: vi.fn() },
    })
    let finishScan
    workspaceFiles.openWorkspace.mockImplementationOnce((path, rootReady) => {
      workspaceFiles.workspacePath = path
      rootReady()
      return new Promise(resolve => { finishScan = resolve })
    })
    const pending = bootstrap.start()
    await vi.waitFor(() => expect(workbench.activeActivityId).toBe('terminal:saved'))
    workbench.openActivity('terminal:other')
    finishScan()
    await pending
    expect(workbench.activeActivityId).toBe('terminal:other')
  })

  it('selects the workspace before the file scan and Graph document refresh finish', async () => {
    const { bootstrap, workspaceFiles, editorFiles } = setup()
    let finishScan, finishGraph
    workspaceFiles.openWorkspace.mockImplementationOnce((path, rootReady) => {
      workspaceFiles.workspacePath = path
      rootReady()
      return new Promise(resolve => { finishScan = resolve })
    })
    editorFiles.refreshGraphDocuments.mockImplementationOnce(() => new Promise(resolve => { finishGraph = resolve }))
    const pending = bootstrap.openWorkspace('/new', { activate: false })
    await vi.waitFor(() => expect(editorFiles.refreshGraphDocuments).toHaveBeenCalled())
    expect(editorFiles.setWorkspaceScope).toHaveBeenCalledWith('/new', ['/new'])
    finishScan()
    finishGraph()
    expect(await pending).toBe(true)
    expect(editorFiles.setWorkspaceScope).toHaveBeenCalledOnce()
  })

  it('adopts the setup mount and hydrates scopes before refreshing Editor documents', async () => {
    const { bootstrap, workspaceFiles, requestWorkspaceSetup, editorFiles, graph } = setup()
    await expect(bootstrap.openWorkspace('/new', { activate: false })).resolves.toBe(true)
    expect(requestWorkspaceSetup).toHaveBeenCalledWith(expect.objectContaining({ path: '/new', projects: [project] }))
    expect(config.saveWorkspaceConfig).toHaveBeenCalledWith('/new', { id: undefined, project: project.id, graphScope: 'team' })
    expect(workspaceFiles.openWorkspace).toHaveBeenCalledWith('/new', expect.any(Function))
    expect(graphApi.openBusinessGraph.mock.calls).toEqual([['/new']])
    expect(graphApi.listenForGraphChanges).toHaveBeenCalledOnce()
    expect(graph.projectRoot).toBe('/new')
    expect(graph.activeScopeIds).toEqual(['team:main'])
    expect(graph.nodes).toEqual([project])
    expect(editorFiles.refreshGraphDocuments).toHaveBeenCalledOnce()
    expect(graphApi.queryGraph.mock.invocationCallOrder.at(-1)).toBeLessThan(editorFiles.refreshGraphDocuments.mock.invocationCallOrder[0])
  })

  it('opens a Team Project without a local folder and releases the previous workspace', async () => {
    const { bootstrap, graph, workspaceFiles, editorFiles } = setup()
    config.cachedWorkspaceConfig.mockReturnValue(null)
    await graph.start('/old')
    config.projectWorkspacePaths.mockResolvedValue([])
    expect(await bootstrap.selectProject(project)).toBe(true)
    expect(workspaceFiles.workspacePath).toBe('')
    expect(editorFiles.setWorkspaceScope).toHaveBeenCalledWith('', [])
    expect(graphApi.openBusinessGraph).toHaveBeenLastCalledWith('')
    expect(graph.homeProjectId).toBe(project.id)
    expect(graph.section).toBe('home')
  })

  it('keeps the active folder when the user switches back before it closes', async () => {
    let resume
    const prepareEditorWorkspaceSwitch = vi.fn().mockImplementationOnce(() => new Promise(resolve => { resume = resolve }))
    const { bootstrap, graph, workspaceFiles } = setup({ prepareEditorWorkspaceSwitch })
    config.loadWorkspaceConfig.mockResolvedValue(savedConfig)
    await graph.start('/old')
    config.projectWorkspacePaths.mockResolvedValue([])
    const pending = bootstrap.selectProject({ ...project, id: 'another-project' })
    await vi.waitFor(() => expect(prepareEditorWorkspaceSwitch).toHaveBeenCalled())
    expect(await bootstrap.selectProject(project)).toBe(true)
    resume()
    expect(await pending).toBe(false)
    expect(workspaceFiles.workspacePath).toBe('/old')
    expect(graph.projectRoot).toBe('/old')
    expect(graph.homeProjectId).toBe(project.id)
  })

  it('recognizes a terminal clone from its origin without another setup dialog', async () => {
    const { bootstrap, requestWorkspaceSetup } = setup()
    config.loadWorkspaceConfig.mockResolvedValue(null)
    graphApi.queryGraph.mockResolvedValue({ items: [{ ...project, repositories: ['https://github.com/company/work'] }], total: 1 })
    vi.mocked(invoke).mockImplementation(async cmd => cmd === 'project_repository_origin' ? 'git@github.com:Company/Work.git'
      : cmd === 'team_repository_status' ? { managed: true, root: teamRoot } : null)
    expect(await bootstrap.openWorkspace('/clone', { activate: false })).toBe(true)
    expect(requestWorkspaceSetup).not.toHaveBeenCalled()
    expect(config.saveWorkspaceConfig).toHaveBeenCalledWith('/clone', expect.objectContaining({ project: project.id }))
    expect(invoke).toHaveBeenCalledWith('managed_project_status', { workspace: '/clone', firstOpen: true })
  })

  it('asks when two records list the same repository and preserves cancellation', async () => {
    const { bootstrap, requestWorkspaceSetup, workspaceFiles } = setup()
    config.loadWorkspaceConfig.mockResolvedValue(null)
    const repositories = ['https://github.com/company/work']
    graphApi.queryGraph.mockResolvedValue({ items: [{ ...project, repositories }, { ...project, id: 'another', repositories }], total: 2 })
    vi.mocked(invoke).mockImplementation(async cmd => cmd === 'project_repository_origin' ? repositories[0]
      : cmd === 'team_repository_status' ? { managed: true, root: teamRoot } : null)
    requestWorkspaceSetup.mockResolvedValue(null)
    expect(await bootstrap.openWorkspace('/clone')).toBe(false)
    expect(requestWorkspaceSetup.mock.calls[0][0].error).toMatch(/Several Projects/)
    expect(workspaceFiles.workspacePath).toBe('/old')
    expect(config.saveWorkspaceConfig).not.toHaveBeenCalled()
  })

  it('hydrates an existing workspace without opening the Graph app or repeating setup', async () => {
    config.loadWorkspaceConfig.mockResolvedValue(savedConfig)
    const { bootstrap, requestWorkspaceSetup, graph, editorFiles } = setup()
    await bootstrap.openWorkspace('/new', { activate: false })
    expect(requestWorkspaceSetup).not.toHaveBeenCalled()
    expect(graphApi.openBusinessGraph).toHaveBeenCalledOnce()
    expect(graph.workspaceProjectId).toBe(project.id)
    expect(editorFiles.refreshGraphDocuments).toHaveBeenCalledOnce()
  })

  it('mounts the new folder after temporary Team setup during creation', async () => {
    const { bootstrap, graph } = setup()
    await bootstrap.openWorkspace('/new', { create: true, activate: false })
    expect(graphApi.openBusinessGraph.mock.calls).toEqual([[null], ['/new']])
    expect(graph.projectRoot).toBe('/new')
    expect(graphApi.listenForGraphChanges).toHaveBeenCalledOnce()
  })

  it('restores the active graph after cancellation and suppresses temporary source events', async () => {
    const { bootstrap, graph, editorFiles, requestWorkspaceSetup, workspaceFiles } = setup()
    await graph.start('/old')
    const staleChange = graphApi.listenForGraphChanges.mock.calls[0][0]
    let finishSetup
    requestWorkspaceSetup.mockImplementation(() => new Promise(resolve => { finishSetup = resolve }))
    const pending = bootstrap.openWorkspace('/new', { activate: false })
    await vi.waitFor(() => expect(requestWorkspaceSetup).toHaveBeenCalled())
    staleChange({ graphRevision: 2, changedIds: [project.id] })
    graph.changedSources = { graphRevision: 2, changedIds: [project.id] }
    await nextTick()
    expect(editorFiles.refreshGraphDocuments).not.toHaveBeenCalled()
    finishSetup(null)
    expect(await pending).toBe(false)
    expect(workspaceFiles.openWorkspace).not.toHaveBeenCalled()
    expect(graphApi.openBusinessGraph.mock.calls).toEqual([['/old'], ['/new'], ['/old']])
    expect(ensureWorkspaceAgentInstructions).not.toHaveBeenCalled()
    expect(graph.projectRoot).toBe('/old')
    expect(editorFiles.refreshGraphDocuments).toHaveBeenCalledOnce()
  })

  it('restores the active mount after setup fails and reports the setup error', async () => {
    const { bootstrap, graph, diagnostic, workspaceFiles, editorFiles } = setup()
    await graph.start('/old')
    config.saveWorkspaceConfig.mockRejectedValueOnce(new Error('Configuration is read-only'))
    expect(await bootstrap.openWorkspace('/new', { activate: false })).toBe(false)
    expect(workspaceFiles.openWorkspace).not.toHaveBeenCalled()
    expect(graph.projectRoot).toBe('/old')
    expect(graphApi.openBusinessGraph.mock.calls).toEqual([['/old'], ['/new'], ['/old']])
    expect(editorFiles.refreshGraphDocuments).toHaveBeenCalledOnce()
    expect(diagnostic.value).toContain('Configuration is read-only')
  })

  it('resumes the previous Graph after the new native mount fails', async () => {
    const { bootstrap, graph, diagnostic } = setup()
    await graph.start('/old')
    graphApi.openBusinessGraph.mockRejectedValueOnce(new Error('Cannot read the new folder'))
    expect(await bootstrap.openWorkspace('/new')).toBe(false)
    expect(graphApi.openBusinessGraph.mock.calls).toEqual([['/old'], ['/new'], ['/old']])
    expect(graph.status).toMatchObject(mounted)
    expect(diagnostic.value).toContain('Cannot read the new folder')
  })

  it('forwards ready source changes and stops the listener on disposal', async () => {
    const { bootstrap, graph, editorFiles } = setup()
    await bootstrap.openWorkspace('/new', { activate: false })
    const onChanged = graphApi.listenForGraphChanges.mock.calls[0][0]
    const cleanup = await graphApi.listenForGraphChanges.mock.results[0].value
    const payload = { graphRevision: 2, changedIds: [project.id], changedPaths: ['/team/project.md'] }
    onChanged(payload)
    await nextTick()
    expect(editorFiles.refreshGraphDocuments).toHaveBeenLastCalledWith(payload)
    bootstrap.dispose()
    expect(cleanup).toHaveBeenCalledOnce()
    onChanged({ graphRevision: 3 })
    await nextTick()
    expect(graph.changedSources).toBeNull()
    expect(editorFiles.refreshGraphDocuments).toHaveBeenCalledTimes(2)
  })

  it('does not resume workspace setup after disposal', async () => {
    const { bootstrap, requestWorkspaceSetup, workspaceFiles, editorFiles } = setup()
    let finishSetup
    requestWorkspaceSetup.mockImplementation(() => new Promise(resolve => { finishSetup = resolve }))
    const pending = bootstrap.openWorkspace('/new', { activate: false })
    await vi.waitFor(() => expect(requestWorkspaceSetup).toHaveBeenCalled())
    bootstrap.dispose()
    finishSetup({ project: project.id, graphScope: 'team' })
    expect(await pending).toBe(false)
    expect(workspaceFiles.openWorkspace).not.toHaveBeenCalled()
    expect(config.saveWorkspaceConfig).not.toHaveBeenCalled()
    expect(graphApi.listenForGraphChanges).not.toHaveBeenCalled()
    expect(ensureWorkspaceAgentInstructions).not.toHaveBeenCalled()
    expect(editorFiles.refreshGraphDocuments).not.toHaveBeenCalled()
  })

  it('does not revive hydration or source refresh when a native mount finishes after disposal', async () => {
    delete window.__TAURI_INTERNALS__
    const { bootstrap, graph, editorFiles } = setup()
    let finishMount
    graphApi.openBusinessGraph.mockImplementationOnce(() => new Promise(resolve => { finishMount = resolve }))
    const pending = bootstrap.openWorkspace('/new', { activate: false })
    await vi.waitFor(() => expect(graphApi.openBusinessGraph).toHaveBeenCalled())
    bootstrap.dispose()
    finishMount(mounted)
    expect(await pending).toBe(false)
    expect(graph.loading).toBe(false)
    expect(graph.status).toBeNull()
    expect(graphApi.listenForGraphChanges).not.toHaveBeenCalled()
    expect(editorFiles.refreshGraphDocuments).not.toHaveBeenCalled()
  })
})

describe('project repository downloads', () => {
  const url = 'https://github.com/company/work'
  const target = { ...project, sourcePath: '/team/work.md', repositories: [url] }
  const node = { ...project, properties: { repositories: [url] }, provenance: { sourcePath: target.sourcePath } }
  const clone = vi.fn()

  beforeEach(() => {
    graphApi.getGraphNode.mockResolvedValue(node)
    graphApi.queryGraph.mockResolvedValue({ items: [target], total: 1 })
    config.projectWorkspacePaths.mockResolvedValue([])
    vi.mocked(save).mockResolvedValue('/download')
    vi.mocked(invoke).mockImplementation(async (command, args) => {
      if (command === 'project_repository_clone') return clone(args)
      if (command === 'project_repository_origin') return 'git@github.com:Company/Work.git'
      if (command === 'team_repository_status') return { managed: true, root: teamRoot }
    })
  })

  it('applies the portable mode after validating a fresh checkout', async () => {
    graphApi.getGraphNode.mockResolvedValue({ ...node, properties: { ...node.properties, repositoryModes: { [url]: 'github' } } })
    const { bootstrap } = setup()
    expect(await bootstrap.getProjectFiles(target, url)).toBe(true)
    expect(invoke).toHaveBeenCalledWith('managed_project_set_mode', { workspace: '/download', mode: 'github', initialize: false, expectedOrigin: url })
  })

  it('uses the registered checkout even if it is absent from recent folders', async () => {
    config.projectWorkspacePaths.mockResolvedValue([{ path: '/already-here' }])
    config.loadWorkspaceConfig.mockResolvedValue(savedConfig)
    const { bootstrap, workspaceFiles } = setup()
    expect(await bootstrap.getProjectFiles(target, url)).toBe(true)
    expect(workspaceFiles.workspacePath).toBe('/already-here')
    expect(save).not.toHaveBeenCalled()
    expect(clone).not.toHaveBeenCalled()
    expect(invoke.mock.calls.some(([cmd]) => cmd === 'managed_project_set_mode')).toBe(false)
  })

  it('does not switch or write on cancellation or clone failure and permits a retry', async () => {
    const { bootstrap, workspaceFiles, diagnostic } = setup()
    vi.mocked(save).mockResolvedValueOnce(null)
    expect(await bootstrap.getProjectFiles(target, url)).toBe(false)
    expect(clone).not.toHaveBeenCalled()
    expect(diagnostic.value).toBe('')
    clone.mockRejectedValueOnce(new Error('Access denied'))
    expect(await bootstrap.getProjectFiles(target, url)).toBe(false)
    expect(diagnostic.value).toContain('Access denied')
    expect(bootstrap.gettingProjectFiles.value).toBe('')
    expect(workspaceFiles.openWorkspace).not.toHaveBeenCalled()
    expect(config.saveWorkspaceConfig).not.toHaveBeenCalled()
    expect(await bootstrap.getProjectFiles(target, url)).toBe(true)
  })

  it('checks the project source and link after confirmation and again before attachment', async () => {
    const { bootstrap, workspaceFiles, diagnostic } = setup()
    graphApi.getGraphNode.mockResolvedValueOnce({ ...node, provenance: { sourcePath: '/private/work.md' } })
    expect(await bootstrap.getProjectFiles(target, url)).toBe(false)
    expect(clone).not.toHaveBeenCalled()
    clone.mockImplementationOnce(() => { graphApi.getGraphNode.mockResolvedValue({ ...node, properties: {} }) })
    expect(await bootstrap.getProjectFiles(target, url)).toBe(false)
    expect(clone).toHaveBeenCalledOnce()
    expect(diagnostic.value).toContain('/download')
    expect(diagnostic.value).toContain('no longer linked')
    expect(workspaceFiles.workspacePath).toBe('/old')
    expect(config.saveWorkspaceConfig).not.toHaveBeenCalled()
  })

  it('rejects a checkout whose actual origin differs from the selected repository', async () => {
    const { bootstrap, workspaceFiles, diagnostic } = setup()
    const base = vi.mocked(invoke).getMockImplementation()
    vi.mocked(invoke).mockImplementation((cmd, args) => cmd === 'project_repository_origin'
      ? 'https://github.com/other/work' : base(cmd, args))
    expect(await bootstrap.getProjectFiles(target, url)).toBe(false)
    expect(diagnostic.value).toContain('does not contain the selected GitHub repository')
    expect(workspaceFiles.openWorkspace).not.toHaveBeenCalled()
    expect(config.saveWorkspaceConfig).not.toHaveBeenCalled()
  })

  it('rejects duplicate requests and never switches back after a later project selection', async () => {
    const { bootstrap, workspaceFiles, diagnostic } = setup()
    let finish
    clone.mockImplementationOnce(() => new Promise(resolve => { finish = resolve }))
    const pending = bootstrap.getProjectFiles(target, url)
    await vi.waitFor(() => expect(clone).toHaveBeenCalledOnce())
    expect(bootstrap.gettingProjectFiles.value).toBe('company/work')
    expect(await bootstrap.getProjectFiles(target, url)).toBe(false)
    expect(save).toHaveBeenCalledOnce()
    expect(await bootstrap.selectProject({ ...project, id: 'later' })).toBe(true)
    finish()
    expect(await pending).toBe(false)
    expect(workspaceFiles.workspacePath).toBe('')
    expect(config.saveWorkspaceConfig).not.toHaveBeenCalled()
    expect(diagnostic.value).toContain('/download')
  })

  it('ignores a folder choice returned after disposal', async () => {
    const { bootstrap } = setup()
    let choose
    vi.mocked(save).mockImplementationOnce(() => new Promise(resolve => { choose = resolve }))
    const pending = bootstrap.getProjectFiles(target, url)
    await vi.waitFor(() => expect(save).toHaveBeenCalledOnce())
    bootstrap.dispose()
    choose('/late')
    expect(await pending).toBe(false)
    expect(clone).not.toHaveBeenCalled()
  })
})

describe('workspace instruction creation', () => {
  it.each([
    ['open', {}],
    ['create', { create: true }],
    ['restore', { persist: false, activate: false }],
  ])('creates missing instructions on %s and refreshes Files', async (_name, options) => {
    vi.mocked(ensureWorkspaceAgentInstructions).mockResolvedValue({ created: true })
    const { bootstrap, workspaceFiles } = setup()
    expect(await bootstrap.openWorkspace('/new', { activate: false, ...options })).toBe(true)
    await vi.waitFor(() => expect(workspaceFiles.refresh).toHaveBeenCalledOnce())
    expect(ensureWorkspaceAgentInstructions).toHaveBeenCalledExactlyOnceWith('/new', 'Custom project rules\n')
    expect(workspaceFiles.openWorkspace.mock.invocationCallOrder[0]).toBeLessThan(
      ensureWorkspaceAgentInstructions.mock.invocationCallOrder[0],
    )
  })

  it('also creates instructions without Team configuration', async () => {
    vi.mocked(invoke).mockResolvedValue(null)
    const { bootstrap, requestWorkspaceSetup } = setup()
    expect(await bootstrap.openWorkspace('/new', { create: true, activate: false })).toBe(true)
    expect(requestWorkspaceSetup).not.toHaveBeenCalled()
    await vi.waitFor(() => expect(ensureWorkspaceAgentInstructions).toHaveBeenCalledWith('/new', 'Custom project rules\n'))
  })

  it('does not refresh Files when instructions already exist', async () => {
    const { bootstrap, workspaceFiles } = setup()
    await bootstrap.openWorkspace('/new', { activate: false })
    await vi.waitFor(() => expect(ensureWorkspaceAgentInstructions).toHaveBeenCalled())
    expect(workspaceFiles.refresh).not.toHaveBeenCalled()
  })

  it('keeps the project open and retains both Graph and instruction errors', async () => {
    const { bootstrap, graph, diagnostic, workspaceFiles } = setup()
    vi.spyOn(graph, 'start').mockRejectedValue(new Error('Graph unavailable'))
    vi.mocked(ensureWorkspaceAgentInstructions).mockRejectedValue(new Error('Read-only folder'))
    expect(await bootstrap.openWorkspace('/new', { activate: false })).toBe(true)
    expect(workspaceFiles.workspacePath).toBe('/new')
    expect(diagnostic.value).toContain('Graph unavailable')
    await vi.waitFor(() => {
      expect(diagnostic.value).toContain('Graph unavailable')
      expect(diagnostic.value).toContain('AGENTS.md could not be created: Read-only folder')
    })
  })

  it('does not create instructions after file opening fails', async () => {
    const { bootstrap, workspaceFiles } = setup()
    workspaceFiles.openWorkspace.mockRejectedValue(new Error('Folder unavailable'))
    expect(await bootstrap.openWorkspace('/new', { activate: false })).toBe(false)
    expect(ensureWorkspaceAgentInstructions).not.toHaveBeenCalled()
  })

  it('does not create project instructions during configuration or browser previews', async () => {
    const { bootstrap } = setup()
    await bootstrap.configureWorkspace()
    expect(ensureWorkspaceAgentInstructions).not.toHaveBeenCalled()
    delete window.__TAURI_INTERNALS__
    await bootstrap.openWorkspace('/new', { activate: false })
    expect(ensureWorkspaceAgentInstructions).not.toHaveBeenCalled()
  })

  it.each(['dispose', 'switch'])('does not apply late instruction results after %s', async (action) => {
    const { bootstrap, workspaceFiles } = setup()
    let finish
    vi.mocked(ensureWorkspaceAgentInstructions).mockImplementation(() => new Promise(resolve => { finish = resolve }))
    expect(await bootstrap.openWorkspace('/new', { activate: false })).toBe(true)
    await vi.waitFor(() => expect(ensureWorkspaceAgentInstructions).toHaveBeenCalled())
    if (action === 'dispose') bootstrap.dispose()
    else workspaceFiles.workspacePath = '/different'
    finish({ created: true })
    await nextTick()
    expect(workspaceFiles.refresh).not.toHaveBeenCalled()
  })

  it('discards a superseded openWorkspace call when a newer workspace switch starts', async () => {
    const workbench = { activeActivityId: 'files', selectWorkspaceActivity: vi.fn(), setPaneState: vi.fn() }
    const { bootstrap, workspaceFiles, requestWorkspaceSetup } = setup({ workbench })
    let finishFirst
    requestWorkspaceSetup
      .mockImplementationOnce(() => new Promise(resolve => { finishFirst = resolve }))
      .mockResolvedValueOnce({ project: project.id, graphScope: 'team' })

    const first = bootstrap.openWorkspace('/first', { activate: false })
    await vi.waitFor(() => expect(finishFirst).toBeTypeOf('function'))
    const second = bootstrap.openWorkspace('/second', { activate: false })
    await expect(second).resolves.toBe(true)
    expect(workspaceFiles.workspacePath).toBe('/second')

    finishFirst({ project: project.id, graphScope: 'team' })
    await expect(first).resolves.toBe(false)
    expect(workspaceFiles.workspacePath).toBe('/second')
    expect(workspaceFiles.openWorkspace).toHaveBeenCalledTimes(1)
    expect(workspaceFiles.openWorkspace).toHaveBeenCalledWith('/second', expect.any(Function))
  })

  it('starts opening the saved workspace without waiting for launchers.load, then awaits launchers before auto-resume', async () => {
    delete window.__TAURI_INTERNALS__
    let finishLaunchers
    const interrupted = {
      id: 'agent:1',
      kind: 'agent',
      status: 'interrupted',
      workspacePath: '/saved',
      source: { presetId: 'codex', workspaceScope: 'workspace' },
      host: { type: 'pty', resumeStrategy: 'codex' },
      session: { cliSessionId: 'cli-1' },
    }
    const preset = { id: 'codex', cwd: { mode: 'workspace' } }
    let loadedPreset = null
    const launchers = {
      load: vi.fn(() => new Promise(resolve => { finishLaunchers = resolve })),
      byId: vi.fn(id => (id === 'codex' ? loadedPreset : null)),
    }
    const activityRuntime = {
      initialize: vi.fn(async () => {}),
      resumePreset: vi.fn(async () => {}),
      markAutomaticResumeFailure: vi.fn(),
    }
    const { bootstrap, workspaceFiles } = setup({
      settings: {
        settingsReady: true,
        mimirWorkspaceFolder: '/saved',
        recentWorkspaceFolders: [],
        workbenchLayout: {},
        set: vi.fn(),
      },
      workbench: {
        activeActivityId: '',
        openTabIds: [],
        paneLayout: {
          sidebar: { state: 'expanded' },
          activity: { state: 'expanded' },
          editor: { state: 'expanded' },
        },
        restoreLayout: vi.fn(),
        restoreTabs: vi.fn(),
        layoutSnapshot: vi.fn(() => ({})),
        setPaneState: vi.fn(),
        setSinglePaneMode: vi.fn(),
        openActivity: vi.fn(),
        selectWorkspaceActivity: vi.fn(),
      },
      activities: {
        byId: vi.fn(id => (id === 'agent:1' ? interrupted : null)),
        upsert: vi.fn(),
        visibleActivities: [interrupted],
      },
      activityRuntime,
      launchers,
      appsCatalog: { load: vi.fn(async () => {}), apps: [] },
      toolRuntime: { start: vi.fn(async () => {}) },
    })

    const starting = bootstrap.start()
    await vi.waitFor(() => expect(workspaceFiles.openWorkspace).toHaveBeenCalledWith('/saved', expect.any(Function)))
    expect(activityRuntime.resumePreset).not.toHaveBeenCalled()

    loadedPreset = preset
    finishLaunchers()
    await starting
    expect(activityRuntime.resumePreset).toHaveBeenCalledWith(preset, interrupted, {
      automatic: true,
      open: false,
    })
  })
})

describe('project switcher tab restoration and Home fallback', () => {
  const alphaProject = { id: 'project-alpha', kind: 'project', title: 'Alpha', scopeId: 'team:main' }
  const betaProject = { id: 'project-beta', kind: 'project', title: 'Beta', scopeId: 'team:main' }
  const planningProject = { id: 'project-planning', kind: 'project', title: 'Planning', scopeId: 'team:main' }
  const secondPlanningProject = { id: 'project-planning-2', kind: 'project', title: 'Planning 2', scopeId: 'team:main' }
  const configsByPath = {
    '/alpha': { version: 1, id: 'ws-alpha', project: alphaProject.id, graphScope: 'team' },
    '/beta': { version: 1, id: 'ws-beta', project: betaProject.id, graphScope: 'team' },
  }

  function setupSwitcher(overrides = {}) {
    const workbench = useWorkbenchStore()
    const records = new Map([
      ['agent:alpha', { id: 'agent:alpha', kind: 'agent', workspacePath: '/alpha' }],
      ['agent:beta', { id: 'agent:beta', kind: 'agent', workspacePath: '/beta' }],
      ['chats', { id: 'chats', kind: 'chat', workspacePath: '' }],
      ['app:scribe', { id: 'app:scribe', kind: 'app', workspacePath: '' }],
      ['app:business-graph', { id: 'app:business-graph', kind: 'app', workspacePath: '' }],
    ])
    const openProjectHome = overrides.openProjectHome || vi.fn(async ({ shouldActivate = () => true, beforeActivate = () => {} } = {}) => {
      if (!shouldActivate()) return false
      beforeActivate()
      workbench.openActivity('app:business-graph')
      return true
    })
    const workspaceFiles = {
      workspacePath: '/alpha',
      openWorkspace: vi.fn(async (path, rootReady) => {
        workspaceFiles.workspacePath = path
        rootReady?.()
      }),
      refresh: vi.fn(async () => ({ added: 0 })),
    }
    const activities = {
      byId: vi.fn(id => records.get(id) || null),
      visibleActivities: [],
    }
    const allProjects = [alphaProject, betaProject, planningProject, secondPlanningProject]
    graphApi.queryGraph.mockResolvedValue({ items: allProjects, total: allProjects.length, graphRevision: 1 })
    graphApi.getGraphNode.mockImplementation(async id => allProjects.find(item => item.id === id) || null)
    config.loadWorkspaceConfig.mockImplementation(async path => configsByPath[path] || null)
    config.cachedWorkspaceConfig.mockImplementation(path => configsByPath[path] || null)
    config.projectWorkspacePaths.mockImplementation(async id => {
      if (id === alphaProject.id) return [{ path: '/alpha' }]
      if (id === betaProject.id) return [{ path: '/beta' }]
      return []
    })

    const result = setup({
      workbench,
      workspaceFiles,
      activities,
      openProjectHome,
      isActivityVisible: candidate => !candidate.workspacePath || candidate.workspacePath === workspaceFiles.workspacePath,
      ...overrides,
    })
    return { ...result, workbench, records, activities, openProjectHome }
  }

  it('restores the last open tab when switching back and forth and falls back to Home when missing', async () => {
    const { bootstrap, workbench, graph, openProjectHome } = setupSwitcher()
    await graph.start('/alpha')
    graph.setSection('work')
    workbench.openActivity('agent:alpha')

    // First visit to Beta has no remembered tab, so it falls back to Beta Home.
    expect(await bootstrap.selectProject(betaProject, { openHome: false })).toBe(true)
    expect(openProjectHome).toHaveBeenCalledTimes(1)
    expect(workbench.activeActivityId).toBe('app:business-graph')
    expect(graph.section).toBe('home')
    expect(graph.workspaceProjectId).toBe(betaProject.id)

    // Pick a session tab on Beta and move back to Alpha: Alpha restores agent:alpha without opening Home.
    workbench.openActivity('agent:beta')
    graph.setSection('work')
    openProjectHome.mockClear()

    expect(await bootstrap.selectProject(alphaProject, { openHome: false })).toBe(true)
    expect(workbench.activeActivityId).toBe('agent:alpha')
    expect(openProjectHome).not.toHaveBeenCalled()
    expect(graph.section).toBe('work')
    expect(graph.homeProjectId).toBe('')

    // Move back to Beta: Beta restores agent:beta without opening Home.
    expect(await bootstrap.selectProject(betaProject, { openHome: false })).toBe(true)
    expect(workbench.activeActivityId).toBe('agent:beta')
    expect(openProjectHome).not.toHaveBeenCalled()
    expect(graph.section).toBe('work')
  })

  it('falls back to Home when the remembered tab is archived, closed, or fails to restore', async () => {
    const { bootstrap, workbench, records, activities, graph, openProjectHome } = setupSwitcher()
    await graph.start('/alpha')
    workbench.openActivity('agent:alpha')

    expect(await bootstrap.selectProject(betaProject, { openHome: false })).toBe(true)
    workbench.openActivity('agent:beta')
    openProjectHome.mockClear()

    // Archived session tab falls back to Home.
    records.set('agent:alpha', { ...records.get('agent:alpha'), archivedAt: '2026-12-09T00:00:00Z' })
    expect(await bootstrap.selectProject(alphaProject, { openHome: false })).toBe(true)
    expect(workbench.activeActivityId).toBe('app:business-graph')
    expect(graph.section).toBe('home')
    expect(openProjectHome).toHaveBeenCalledTimes(1)

    // Restore throwing falls back to Home.
    records.set('agent:alpha', { id: 'agent:alpha', kind: 'agent', workspacePath: '/alpha' })
    workbench.openActivity('agent:alpha')
    expect(await bootstrap.selectProject(betaProject, { openHome: false })).toBe(true)
    openProjectHome.mockClear()
    activities.byId.mockImplementationOnce(() => { throw new Error('Broken record') })
    expect(await bootstrap.selectProject(alphaProject, { openHome: false })).toBe(true)
    expect(workbench.activeActivityId).toBe('app:business-graph')
    expect(openProjectHome).toHaveBeenCalledTimes(1)

    // Closed tool tab (removed from openTabIds after initialization) falls back to Home.
    bootstrap.initialized.value = true
    workbench.openActivity('app:scribe')
    expect(await bootstrap.selectProject(betaProject, { openHome: false })).toBe(true)
    workbench.closeTab('app:scribe')
    openProjectHome.mockClear()
    expect(await bootstrap.selectProject(alphaProject, { openHome: false })).toBe(true)
    expect(workbench.activeActivityId).toBe('app:business-graph')
    expect(openProjectHome).toHaveBeenCalledTimes(1)
  })

  it('leaves an unlinked folder empty when no tab is remembered instead of opening Home', async () => {
    const { bootstrap, workbench, openProjectHome } = setupSwitcher()
    config.loadWorkspaceConfig.mockResolvedValueOnce({ version: 1, id: 'ws-plain', project: '', graphScope: 'team' })
    config.cachedWorkspaceConfig.mockReturnValueOnce({ version: 1, id: 'ws-plain', project: '', graphScope: 'team' })
    workbench.openActivity('agent:alpha')

    expect(await bootstrap.openWorkspace('/plain')).toBe(true)
    expect(workbench.activeActivityId).toBe('')
    expect(openProjectHome).not.toHaveBeenCalled()
  })

  it('does not replace a tab the user selects while async Home fallback is pending', async () => {
    let finishPrepare
    const { bootstrap, workbench, graph, openProjectHome } = setupSwitcher({
      openProjectHome: vi.fn(({ shouldActivate = () => true, beforeActivate = () => {} } = {}) => (
        new Promise(resolve => {
          finishPrepare = () => {
            if (!shouldActivate()) return resolve(false)
            beforeActivate()
            workbench.openActivity('app:business-graph')
            resolve(true)
          }
        })
      )),
    })
    await graph.start('/alpha')
    graph.setSection('work')
    workbench.openActivity('agent:alpha')

    const pending = bootstrap.selectProject(betaProject, { openHome: false })
    await vi.waitFor(() => expect(finishPrepare).toBeTypeOf('function'))
    workbench.openActivity('agent:beta')
    finishPrepare()
    expect(await pending).toBe(true)
    expect(workbench.activeActivityId).toBe('agent:beta')
    expect(graph.section).toBe('work')
    expect(openProjectHome).toHaveBeenCalledTimes(1)
  })

  it('remembers the last tab for folderless projects and falls back to Home on unvisited ones', async () => {
    const { bootstrap, workbench, graph, openProjectHome } = setupSwitcher()
    await graph.start('/alpha')
    workbench.openActivity('agent:alpha')

    // First visit to folderless Planning falls back to Planning Home.
    expect(await bootstrap.selectProject(planningProject, { openHome: false })).toBe(true)
    expect(workbench.activeActivityId).toBe('app:business-graph')
    expect(graph.homeProjectId).toBe(planningProject.id)
    expect(graph.section).toBe('home')

    // Switch to Chats on Planning, visit Alpha, then return to Planning: Chats is restored.
    workbench.openActivity('chats')
    openProjectHome.mockClear()
    expect(await bootstrap.selectProject(alphaProject, { openHome: false })).toBe(true)
    expect(workbench.activeActivityId).toBe('agent:alpha')
    expect(openProjectHome).not.toHaveBeenCalled()

    expect(await bootstrap.selectProject(planningProject, { openHome: false })).toBe(true)
    expect(workbench.activeActivityId).toBe('chats')
    expect(graph.homeProjectId).toBe(planningProject.id)
    expect(openProjectHome).not.toHaveBeenCalled()

    // Switch from folderless Planning to an unvisited folderless project: opens its Home.
    expect(await bootstrap.selectProject(secondPlanningProject, { openHome: false })).toBe(true)
    expect(workbench.activeActivityId).toBe('app:business-graph')
    expect(graph.homeProjectId).toBe(secondPlanningProject.id)
    expect(openProjectHome).toHaveBeenCalledTimes(1)
  })

  it('opens Home directly without flashing the remembered session when openHome is true', async () => {
    const { bootstrap, workbench, graph, openProjectHome } = setupSwitcher()
    await graph.start('/alpha')
    workbench.openActivity('agent:alpha')
    expect(await bootstrap.selectProject(betaProject, { openHome: false })).toBe(true)
    workbench.openActivity('agent:beta')
    expect(await bootstrap.selectProject(alphaProject, { openHome: false })).toBe(true)

    const selectSpy = vi.spyOn(workbench, 'selectWorkspaceActivity')
    openProjectHome.mockClear()
    expect(await bootstrap.selectProject(betaProject, { openHome: true })).toBe(true)
    expect(selectSpy).not.toHaveBeenCalledWith('agent:beta')
    expect(openProjectHome).toHaveBeenCalledTimes(1)
    expect(workbench.activeActivityId).toBe('app:business-graph')
    expect(graph.section).toBe('home')
    expect(graph.homeProjectId).toBe(betaProject.id)
  })
})
