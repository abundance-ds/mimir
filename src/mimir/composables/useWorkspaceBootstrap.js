import { invoke } from '@tauri-apps/api/core'
import { useBusinessGraphStore } from '../../stores/businessGraph.js'
import { useScratchpadStore } from '../../stores/scratchpad.js'
import { ref, watch } from 'vue'
import {
  createGraphNode,
  getGraphNode,
  openBusinessGraph,
} from '../../services/businessGraph.js'
import {
  loadWorkspaceConfig,
  projectWorkspacePaths,
  saveWorkspaceConfig,
} from '../../services/workspaceConfig.js'
import {
  cloneProjectRepository,
  checkoutMode,
  githubRepository,
  projectFoldersByOrigin,
  projectOrigin,
  projectRepositoryUrls,
  projectsForOrigin,
  workspaceProjectCatalog,
} from '../../services/projectRepositories.js'
import { workspacePathStatuses } from '../../services/workspaceAvailability.js'
import { ensureWorkspaceAgentInstructions } from '../../services/agentInstructions.js'
import { readFile } from '../../services/fileSystem.js'
import { scratchpadInstructionUpdate } from '../../shared/agentInstructions.js'
import {
  managedProjectStatus,
  setProjectGitMode,
  teamRepositoryStatus,
} from '../../services/managedRepositories.js'
import { activityWorkspacePath, normalizedWorkspacePath } from '../activityWorkspace.js'
import { applyResponsiveZone, responsiveZoneFor } from '../responsiveLayout.js'

const WORKSPACE_STATUS_TTL_MS = 30_000

export function useWorkspaceBootstrap({
  settings,
  workbench,
  activities,
  activityRuntime,
  launchers,
  appsCatalog,
  chat = null,
  workspaceFiles,
  editorFiles,
  toolRuntime,
  diagnostic,
  coreActivities,
  openCoreActivity,
  openProjectHome = async ({ shouldActivate = () => true, beforeActivate = () => {} } = {}) => {
    if (!shouldActivate()) return false
    beforeActivate()
    return true
  },
  isActivityVisible = () => true,
  getFocusOwner,
  prepareEditorWorkspaceSwitch = () => {},
  requestWorkspaceSetup = async () => null,
}) {
  const graph = useBusinessGraphStore()
  let disposed = false
  let openGeneration = 0
  let graphTransitionDepth = 0
  const stopGraphSourceWatch = watch(() => graph.changedSources, change => {
    if (!change || disposed || graphTransitionDepth || graph.loading) return
    void Promise.resolve(editorFiles.refreshGraphDocuments?.(change)).catch(cause => {
      if (!disposed) diagnostic.value = `Graph documents could not refresh: ${errorMessage(cause)}`
    })
  })
  const initialized = ref(false)
  const responsiveZone = ref('wide')
  const viewportWidth = ref(window.innerWidth)
  const unavailableWorkspacePaths = ref(new Set())
  const gettingProjectFiles = ref('')
  const workspaceViewByPath = new Map()
  let automaticResumeEnabled = false
  let automaticResumeLauncherFailure = ''
  let automaticResumeWorkers = 0
  let automaticResumeQueue = []
  let workspaceStatusPromise = null
  let workspaceStatusSignature = ''
  let workspaceStatusCheckedAt = 0
  const queuedAutomaticResumeIds = new Set()
  const attemptedAutomaticResumeIds = new Set()

  async function start() {
    ensureCoreActivities()
    if (!settings.settingsReady) await settings.load()
    registerRecentWorkspaceConfigs()
    restoreWorkbench()

    // The editor is a first-class startup surface, even when an old layout
    // snapshot predates the right-hand pane.
    workbench.setPaneState('editor', 'expanded')
    syncResponsiveLayout({ force: true, preferEditor: true })

    const launchersPromise = Promise.resolve()
      .then(() => launchers.load())
      .then(
        () => ({ status: 'fulfilled' }),
        reason => ({ status: 'rejected', reason }),
      )
    const [runtimeResult, toolRuntimeResult, appsResult] = await Promise.allSettled([
      activityRuntime.initialize(),
      toolRuntime.start(),
      appsCatalog.load(),
    ])
    if (runtimeResult.status === 'rejected') {
      diagnostic.value = activityRuntime.error || errorMessage(runtimeResult.reason)
    }
    if (toolRuntimeResult.status === 'rejected') {
      diagnostic.value = `MCP tools could not start: ${errorMessage(toolRuntimeResult.reason)}`
    }
    if (appsResult.status === 'rejected' && !diagnostic.value) {
      diagnostic.value = `Apps could not load: ${errorMessage(appsResult.reason)}`
    }

    const savedWorkspace = String(settings.mimirWorkspaceFolder || '').trim()
    const savedActivity = settings.workbenchLayout?.activeActivityId
    if (savedWorkspace) {
      if (savedActivity && savedActivity !== 'files') {
        workspaceViewByPath.set(normalizedWorkspacePath(savedWorkspace), { activityId: savedActivity })
      }
      await openWorkspace(savedWorkspace, { persist: false, activate: false })
    }
    if (!workspaceFiles.workspacePath && window.__TAURI_INTERNALS__) {
      const warning = await mountBusinessGraph('')
      if (warning) diagnostic.value = warning
      const saved = settings.folderlessProjectId
      if (saved && graph.navigationProjects.some(project => project.id === saved)) graph.homeProjectId = saved
    }
    void reconcileWorkspaces()

    // Renderer tools have no native session record. Recreate only saved tool
    // identities; mounting and selection remain lazy in ActivityHost.
    const savedTabs = Array.isArray(settings.workbenchLayout?.openTabIds) ? settings.workbenchLayout.openTabIds : []
    await Promise.allSettled([...new Set([...savedTabs, settings.workbenchLayout?.activeActivityId])].filter(id => typeof id === 'string' && id.startsWith('app:')).map(async id => {
      if (activities.byId(id)) return
      const app = appsCatalog.apps?.find(app => `app:${app.id}` === id)
      if (!app || ['terminal', 'process'].includes(app.mode)) return
      const payload = await appsCatalog.prepareActivity(app, workspaceFiles.workspacePath || '')
      activities.upsert(payload.activity)
    }))

    const savedRecord = savedActivity ? activities.byId(savedActivity) : null
    if (!workbench.activeActivityId && savedRecord && savedActivity !== 'files' && restorableActivityId({ activityId: savedActivity })) {
      workbench.openActivity(savedActivity)
    } else if (!activities.byId(workbench.activeActivityId)) {
      workbench.openActivity('')
    }
    initialized.value = true
    persistWorkbench()
    if (runtimeResult.status === 'fulfilled') {
      const launchersResult = await launchersPromise
      if (disposed) return
      const launcherLoadFailure = launchersResult.status === 'rejected'
        ? `Launcher catalog could not load: ${errorMessage(launchersResult.reason)}`
        : ''
      automaticResumeEnabled = true
      automaticResumeLauncherFailure = launcherLoadFailure
      queueInterruptedAgentsForActiveProject()
    }
  }

  function queueInterruptedAgentsForActiveProject() {
    if (!automaticResumeEnabled) return
    const projectPath = normalizedWorkspacePath(workspaceFiles.workspacePath)
    if (!projectPath) return

    automaticResumeQueue = automaticResumeQueue.filter((item) => {
      if (item.projectPath === projectPath) return true
      queuedAutomaticResumeIds.delete(item.activity.id)
      return false
    })

    for (const activity of activities.visibleActivities) {
      if (!isCurrentProjectInterruptedAgent(activity, projectPath) || activityRuntime.movingActivityIds?.has(activity.id)) continue
      if (
        attemptedAutomaticResumeIds.has(activity.id)
        || queuedAutomaticResumeIds.has(activity.id)
      ) continue
      const presetId = activity.source?.presetId || activity.source?.launcherId
      const preset = !automaticResumeLauncherFailure && presetId
        ? launchers.byId(presetId)
        : null
      const unavailable = automaticResumeLauncherFailure
        || automaticResumeUnavailableReason(activity, preset)
      if (unavailable) {
        attemptedAutomaticResumeIds.add(activity.id)
        activityRuntime.markAutomaticResumeFailure(activity.id, unavailable)
        continue
      }
      queuedAutomaticResumeIds.add(activity.id)
      automaticResumeQueue.push({ activity, preset, projectPath })
    }
    drainAutomaticResumeQueue()
  }

  function drainAutomaticResumeQueue() {
    while (automaticResumeEnabled && automaticResumeWorkers < 2 && automaticResumeQueue.length) {
      const item = automaticResumeQueue.shift()
      queuedAutomaticResumeIds.delete(item.activity.id)
      if (normalizedWorkspacePath(workspaceFiles.workspacePath) !== item.projectPath) continue

      const current = activities.byId(item.activity.id)
      if (!current || !isCurrentProjectInterruptedAgent(current, item.projectPath)) continue
      if (attemptedAutomaticResumeIds.has(current.id) || activityRuntime.movingActivityIds?.has(current.id)) continue
      attemptedAutomaticResumeIds.add(current.id)
      automaticResumeWorkers += 1
      Promise.resolve(activityRuntime.resumePreset(item.preset, current, {
        automatic: true,
        open: false,
      })).catch(() => {
        // The runtime keeps the interrupted row and records the exact cause.
      }).finally(() => {
        automaticResumeWorkers -= 1
        drainAutomaticResumeQueue()
      })
    }
  }

  function isCurrentProjectInterruptedAgent(activity, projectPath) {
    if (
      activity.kind !== 'agent'
      || activity.status !== 'interrupted'
      || activity.source?.appId
      || activity.host?.type !== 'pty'
    ) return false
    return activityWorkspacePath(activity, id => launchers.byId(id)) === projectPath
  }

  function ensureCoreActivities(workspacePath = workspaceFiles.workspacePath) {
    const timestamp = new Date(0).toISOString()
    for (const core of coreActivities) {
      const existing = activities.byId(core.id)
      activities.upsert({
        id: core.id,
        kind: core.kind,
        title: core.title,
        workspacePath: workspacePath || '',
        status: 'ready',
        createdAt: existing?.createdAt || timestamp,
        updatedAt: existing?.updatedAt || timestamp,
        retention: 'durable',
        source: { type: 'core' },
        host: { type: 'renderer' },
        launch: {},
      })
    }
  }

  function restoreWorkbench() {
    const saved = settings.workbenchLayout
    if (saved && typeof saved === 'object') {
      workbench.restoreLayout(saved)
      workbench.restoreTabs(saved.openTabIds || [])
    }
  }

  function persistWorkbench(layout = workbench.layoutSnapshot()) {
    if (!initialized.value) return
    settings.set('workbenchLayout', {
      ...layout,
      activeActivityId: workbench.activeActivityId || '',
      openTabIds: [...workbench.openTabIds],
    })
  }

  function syncResponsiveLayout({ force = false, preferEditor = null } = {}) {
    viewportWidth.value = window.innerWidth
    const nextZone = responsiveZoneFor(window.innerWidth)
    if (!force && nextZone === responsiveZone.value) return
    const zones = ['focus', 'compact', 'wide']
    const shrinking = zones.indexOf(nextZone) < zones.indexOf(responsiveZone.value)
    const editorWasOpen = workbench.paneLayout.editor.state === 'expanded'
    const mainWasOpen = workbench.paneLayout.activity.state === 'expanded'
    const keepEditor = preferEditor ?? (
      editorWasOpen && (!mainWasOpen || responsiveEditorPreference())
    )
    workbench.setSinglePaneMode(nextZone === 'focus')
    // Width growth must not undo an explicit panel choice.
    if (force || shrinking) {
      applyResponsiveZone(workbench, nextZone, { preferEditor: keepEditor })
    }
    responsiveZone.value = nextZone
  }

  function responsiveEditorPreference() {
    const owner = getFocusOwner?.() || 'none'
    if (owner === 'editor') return true
    if (owner === 'activity' || owner === 'sidebar') return false
    return Boolean(editorFiles.currentFile)
  }

  function focusNarrowPane(pane) {
    if (responsiveZone.value !== 'focus') return
    // Focus changes must preserve the user's manual sidebar choice.
    workbench.setPaneState(pane, 'expanded')
  }

  async function chooseWorkspace(project = null) {
    if (!window.__TAURI_INTERNALS__) {
      diagnostic.value = 'Folder selection is available in the Mimir desktop app.'
      return
    }
    try {
      const { open } = await import('@tauri-apps/plugin-dialog')
      const selection = await open({
        directory: true,
        multiple: false,
        title: 'Open workspace',
      })
      const path = Array.isArray(selection) ? selection[0] : selection
      if (path) return openWorkspace(typeof path === 'string' ? path : path.path, { project })
    } catch (cause) {
      diagnostic.value = `Workspace could not be opened: ${errorMessage(cause)}`
    }
  }

  async function createWorkspace(project = null) {
    if (!window.__TAURI_INTERNALS__) {
      diagnostic.value = 'Workspace creation is available in the Mimir desktop app.'
      return false
    }
    try {
      const [{ invoke }, { save }] = await Promise.all([
        import('@tauri-apps/api/core'),
        import('@tauri-apps/plugin-dialog'),
      ])
      const selection = await save({
        title: 'Create workspace',
        defaultPath: project?.title?.replace(/[/\\:]/g, '-') || newProjectDefaultPath(workspaceFiles.workspacePath),
      })
      const path = typeof selection === 'string' ? selection : selection?.path
      if (!path) return false
      if (await invoke('path_exists', { path })) {
        diagnostic.value = 'The workspace folder already exists. Use Open workspace instead.'
        return false
      }
      return openWorkspace(path, { create: true, project })
    } catch (cause) {
      diagnostic.value = `Workspace could not be created: ${errorMessage(cause)}`
      return false
    }
  }

  // Home and the switcher share one operation. A download is not a workspace
  // switch: keep the current Graph live until there is a folder to open.
  async function getProjectFiles(project, remoteUrl) {
    if (disposed || gettingProjectFiles.value) return false
    const url = githubRepository(remoteUrl)
    if (!project?.id || !url || !projectRepositoryUrls(project).includes(url)) return false
    if (graphTransitionDepth) {
      diagnostic.value = 'Wait for the project to open. Then try again.'
      return false
    }
    const generation = openGeneration
    const startingProject = graph.homeProjectId || graph.workspaceProjectId
    const current = () => !disposed && generation === openGeneration
      && startingProject === (graph.homeProjectId || graph.workspaceProjectId)
    const repository = url.slice('https://github.com/'.length)
    gettingProjectFiles.value = repository
    try {
      // The registry can include checkouts that are not in recent folders.
      const local = (await projectFoldersByOrigin(project.id))[url]
      if (!current()) return false
      if (local) return await openWorkspace(local, { project, expectedRepository: url })

      const { save } = await import('@tauri-apps/plugin-dialog')
      if (!current()) return false
      const selection = await save({
        title: `Choose a new folder for ${repository}`,
        defaultPath: repository.split('/').pop(),
      })
      const path = typeof selection === 'string' ? selection : selection?.path
      if (!path || !current()) return false
      await verifyProjectTarget(project, url)
      if (!current()) return false
      await cloneProjectRepository(url, path)
      if (!current()) {
        if (!disposed) diagnostic.value = `Files downloaded to ${path}. Use Open folder to open them.`
        return false
      }
      return await openWorkspace(path, { project, expectedRepository: url, freshClone: true })
    } catch (cause) {
      if (!disposed) diagnostic.value = `Could not get files from ${repository}: ${errorMessage(cause)}`
      return false
    } finally {
      gettingProjectFiles.value = ''
    }
  }

  async function openWorkspace(path, {
    persist = true,
    activate = true,
    create = false,
    project = null,
    expectedRepository = '',
    freshClone = false,
    restoreActivity = true,
    fallbackToHome = activate,
    generation = ++openGeneration,
  } = {}) {
    if (disposed) return false
    const isCurrent = () => !disposed && generation === openGeneration
    const previousPath = workspaceFiles.workspacePath
    const leavingProjectId = graph.homeProjectId || graph.workspaceProjectId
    const mountIntent = { attempted: false, root: null, status: null }
    let workspaceOpened = false
    let restoredActivityId = ''
    let activityAfterSelect = workbench.activeActivityId
    let fallbackHomeAttempted = false
    let fallbackHomePromise = null
    const hasNoActiveTab = () => {
      const currentTab = workbench.activeActivityId !== activityAfterSelect
        ? workbench.activeActivityId
        : restoredActivityId
      return !currentTab
    }
    graphTransitionDepth += 1
    try {
      const configuration = await ensureWorkspaceConfiguration(path, { create, project, expectedRepository, mountIntent, isCurrent })
      if (!isCurrent()) return false
      if (configuration === false) {
        await restoreGraphMount(mountIntent, previousPath)
        return false
      }
      if (create && configuration === null && window.__TAURI_INTERNALS__) {
        const { invoke } = await import('@tauri-apps/api/core')
        await invoke('create_dir', { path, exclusive: true })
        if (!isCurrent()) return false
        await setProjectGitMode(path, 'local', { initialize: true })
        if (!isCurrent()) return false
      }
      if (freshClone && mountIntent.checkoutMode && mountIntent.checkoutMode !== 'manual') {
        await setProjectGitMode(path, mountIntent.checkoutMode, { expectedOrigin: expectedRepository })
        if (!isCurrent()) return false
      }
      await prepareEditorWorkspaceSwitch()
      if (!isCurrent()) return false
      rememberActiveActivity(workspaceFiles.workspacePath, leavingProjectId)
      const targetProjectId = String(project?.id || configuration?.project || '').trim()
      const mountedStatus = mountIntent.root === String(path || '').trim() ? mountIntent.status : null
      const selectRoot = () => {
        if (workspaceOpened || !isCurrent() || normalizedWorkspacePath(workspaceFiles.workspacePath) !== normalizedWorkspacePath(path)) return
        workspaceOpened = true
        if (typeof window !== 'undefined' && window.__TAURI_INTERNALS__) {
          const firstOpen = !create && path !== settings.mimirWorkspaceFolder && !settings.recentWorkspaceFolders?.includes(path)
          void Promise.resolve(managedProjectStatus(path, { firstOpen })).catch(cause => {
            if (isCurrent()) diagnostic.value = `Git settings could not load: ${errorMessage(cause)}`
          })
        }
        ensureCoreActivities(path)
        if (persist) settings.set('mimirWorkspaceFolder', path)
        if (settings.folderlessProjectId) settings.set('folderlessProjectId', '')
        rememberWorkspace(path)
        markWorkspaceAvailable(path)
        editorFiles.setWorkspaceScope?.(path, settings.recentWorkspaceFolders)
        diagnostic.value = ''
        const workspaceView = rememberedWorkspaceView(path)
        if (restoreActivity) {
          restoredActivityId = restoreWorkspaceActivity(workspaceView)
          activityAfterSelect = workbench.activeActivityId
          if (activate) {
            if (restoredActivityId === 'files') openCoreActivity('files')
            else {
              focusNarrowPane('activity')
              workbench.setPaneState('activity', 'expanded')
            }
          }
          if (fallbackToHome && !restoredActivityId && targetProjectId) {
            fallbackHomeAttempted = true
            fallbackHomePromise = activateProjectHome(targetProjectId, {
              isCurrent,
              shouldActivate: () => isCurrent() && hasNoActiveTab(),
            })
          }
        } else {
          restoreWorkspaceDetails(workspaceView, '')
        }
      }
      const [, graphWarning] = await Promise.all([
        workspaceFiles.openWorkspace(path, selectRoot).then(selectRoot),
        mountBusinessGraph(path, { mountedStatus, isCurrent }),
      ])
      const fallbackHomeOpened = fallbackHomePromise ? await fallbackHomePromise : false
      if (!workspaceOpened || !isCurrent()) return false
      if (graphWarning) diagnostic.value = graphWarning
      if (
        fallbackHomeOpened
        && targetProjectId
        && (workbench.activeActivityId === 'app:business-graph' || workbench.activeActivityId === activityAfterSelect)
      ) {
        // Re-apply after graph.start() so an async BusinessGraphApp chunk still opens Home.
        graph.homeProjectId = targetProjectId
        graph.setSection('home')
      }
      if (restoreActivity && fallbackToHome && !fallbackHomeAttempted && !graphWarning && hasNoActiveTab()) {
        const fallbackProjectId = targetProjectId || workspaceHomeProjectId()
        if (fallbackProjectId) {
          await activateProjectHome(fallbackProjectId, {
            isCurrent,
            shouldActivate: () => isCurrent() && hasNoActiveTab(),
          })
        }
      }
      queueInterruptedAgentsForActiveProject()
      if (window.__TAURI_INTERNALS__) {
        void prepareWorkspaceBackground(path, generation)
      }
      return true
    } catch (cause) {
      if (!isCurrent()) return false
      if (!workspaceOpened) await restoreGraphMount(mountIntent, previousPath)
      if (!isCurrent()) return false
      const action = create ? 'be created' : 'open'
      diagnostic.value = expectedRepository
        ? `Could not open ${path}: ${errorMessage(cause)}`
        : `Workspace could not ${action}: ${errorMessage(cause)}`
      return false
    } finally {
      graphTransitionDepth -= 1
    }
  }

  async function prepareWorkspaceBackground(path, generation) {
    const stillCurrent = () => (
      !disposed
      && generation === openGeneration
      && normalizedWorkspacePath(workspaceFiles.workspacePath) === normalizedWorkspacePath(path)
    )
    const [scratchpadWarning, instructionsWarning] = await Promise.all([
      Promise.resolve()
        .then(() => useScratchpadStore().prepare(path))
        .then(() => '')
        .catch(cause => `Scratchpad: ${errorMessage(cause)}`),
      prepareAgentInstructions(path, stillCurrent),
    ])
    if (!stillCurrent()) return
    const extraWarnings = [instructionsWarning, scratchpadWarning].filter(Boolean)
    if (extraWarnings.length) {
      diagnostic.value = [diagnostic.value, ...extraWarnings].filter(Boolean).join('\n')
    }
  }

  async function prepareAgentInstructions(path, stillCurrent = () => (
    !disposed && normalizedWorkspacePath(workspaceFiles.workspacePath) === normalizedWorkspacePath(path)
  )) {
    if (!window.__TAURI_INTERNALS__) return ''
    try {
      const result = await ensureWorkspaceAgentInstructions(path, settings.agentsTemplate)
      if (!stillCurrent()) return ''
      if (!result?.created) {
        const update = result?.created === false
          ? await readFile(`${path.replace(/\/$/, '')}/AGENTS.md`).then(scratchpadInstructionUpdate).catch(() => null) : null
        if (!stillCurrent()) return ''
        return update ? 'AGENTS.md uses the previous shared Scratchpad. Open it to review the project Scratchpad update.' : ''
      }
      await workspaceFiles.refresh()
      if (!stillCurrent()) return ''
      return workspaceFiles.error ? `AGENTS.md was created, but Files could not refresh: ${workspaceFiles.error}` : ''
    } catch (cause) {
      return `AGENTS.md could not be created: ${errorMessage(cause)}`
    }
  }

  function workspaceViewKey(path, projectId = '') {
    const workspace = normalizedWorkspacePath(path)
    if (workspace) return workspace
    const project = String(projectId || '').trim()
    return project ? `project:${project}` : ''
  }

  function rememberActiveActivity(path, projectId = '') {
    const key = workspaceViewKey(path, projectId)
    const activityId = String(workbench.activeActivityId || '').trim()
    if (!key) return
    const file = editorFiles.currentFile
    workspaceViewByPath.set(key, {
      activityId,
      chatTarget: activityId === 'chats' ? String(chat?.activeTarget || '').trim() : '',
      editorEntry: file?.path
        ? { path: file.path }
        : file?.draftId
          ? { draftId: file.draftId }
          : null,
    })
  }

  function rememberedWorkspaceView(path, projectId = '') {
    const key = workspaceViewKey(path, projectId)
    return key ? (workspaceViewByPath.get(key) || null) : null
  }

  function restorableActivityId(workspaceView) {
    const activityId = workspaceView?.activityId
    if (!activityId) return ''
    try {
      if (activityId === 'chats' && chat && !chat.config?.enabled) return ''
      if (
        initialized.value
        && Array.isArray(workbench.openTabIds)
        && !workbench.openTabIds.includes(activityId)
      ) {
        return ''
      }
      const activity = activities.byId(activityId)
      if (
        activity
        && !activity.archivedAt
        && !activity.closeRequestedAt
        && isActivityVisible(activity)
      ) {
        return activityId
      }
    } catch {
      // Session memory is optional. A bad candidate must not block a workspace switch.
    }
    return ''
  }

  function restoreWorkspaceActivity(workspaceView) {
    const activityId = restorableActivityId(workspaceView)
    if (!activityId) {
      workbench.selectWorkspaceActivity('')
      restoreWorkspaceDetails(workspaceView, '')
      return ''
    }
    try {
      workbench.selectWorkspaceActivity(activityId)
      restoreWorkspaceDetails(workspaceView, activityId)
      return activityId
    } catch {
      try { workbench.selectWorkspaceActivity('') } catch { /* Fall back to Home when available. */ }
      restoreWorkspaceDetails(workspaceView, '')
      return ''
    }
  }

  function workspaceHomeProjectId() {
    const id = String(graph.workspaceProjectId || '').trim()
    if (!id) return ''
    if (
      graph.workspaceProject?.id === id
      || graph.navigationProjects.some(item => item.id === id)
    ) {
      return id
    }
    return ''
  }

  async function activateProjectHome(projectId, {
    required = false,
    isCurrent = () => !disposed,
    shouldActivate = isCurrent,
  } = {}) {
    const id = String(projectId || '').trim()
    if (!id || !shouldActivate()) return false
    const opened = await openProjectHome({
      required,
      shouldActivate,
      beforeActivate: () => {
        graph.homeProjectId = id
        graph.setSection('home')
      },
    })
    if (!isCurrent()) return false
    if (opened && graph.workspaceProjectId !== id) graph.homeProjectId = id
    return Boolean(opened)
  }

  function restoreWorkspaceDetails(workspaceView, activityId) {
    try {
      if (workspaceView?.editorEntry) {
        editorFiles.activateSessionEntry?.(workspaceView.editorEntry)
      }
    } catch {
      // A closed or malformed editor tab does not affect workspace navigation.
    }
    if (
      activityId !== 'chats'
      || !workspaceView?.chatTarget
      || !chat?.config?.enabled
      || !chat.targets?.some(target => target.id === workspaceView.chatTarget)
    ) {
      return
    }
    try {
      void Promise.resolve(chat.selectTarget(workspaceView.chatTarget)).catch(() => {})
    } catch {
      // Chat restore is best-effort and must never block the Activity surface.
    }
  }

  async function mountBusinessGraph(projectRoot = workspaceFiles.workspacePath, { mountedStatus = null, isCurrent = () => !disposed } = {}) {
    if (!isCurrent()) return ''
    try {
      const ready = await graph.start(projectRoot, { mountedStatus })
      if (!isCurrent() || ready === false) return ''
      await editorFiles.refreshGraphDocuments?.()
      return ''
    } catch (cause) {
      const message = `Business graph could not open: ${errorMessage(cause)}`
      if (isCurrent()) diagnostic.value = message
      return message
    }
  }

  async function restoreGraphMount(intent, previousPath) {
    if (!intent.attempted || disposed) return
    await mountBusinessGraph(previousPath)
  }

  async function verifyProjectTarget(target, expectedRepository) {
    const node = await getGraphNode(target.id)
    const sourcePath = target.sourcePath || target.provenance?.sourcePath
    if (node?.kind !== 'project' || node.id !== target.id || (sourcePath && node.provenance?.sourcePath !== sourcePath)) {
      throw new Error('This Project is unavailable in the selected folder.')
    }
    if (expectedRepository && !projectRepositoryUrls(node).includes(expectedRepository)) {
      throw new Error('This repository is no longer linked to the project.')
    }
    return node
  }

  async function ensureWorkspaceConfiguration(path, { create = false, project: target = null, expectedRepository, mountIntent, isCurrent = () => !disposed } = {}) {
    const workspace = String(path || '').trim()
    if (!workspace || !window.__TAURI_INTERNALS__) return null
    let teamRoot = ''
    try {
      const team = await teamRepositoryStatus()
      if (team?.managed) teamRoot = team.root
    } catch { /* Team setup is optional */ }
    if (!isCurrent()) return false

    let existing = null
    if (!create) existing = await loadWorkspaceConfig(workspace)

    if (!isCurrent()) return false
    const origin = create ? '' : githubRepository(await projectOrigin(workspace))
    if (!isCurrent()) return false
    if (expectedRepository && origin !== expectedRepository) {
      throw new Error('The folder does not contain the selected GitHub repository.')
    }
    if (!teamRoot && !target && !existing?.project && !origin) return null
    const graphRoot = create ? null : workspace
    // Setup reads the native index before the workspace is committed. Keep
    // renderer listeners paused, then adopt this mount after setup succeeds.
    graph.stop()
    mountIntent.attempted = true
    mountIntent.root = graphRoot
    mountIntent.status = await openBusinessGraph(graphRoot)
    if (!isCurrent()) return false

    if (target?.id) {
      const node = await verifyProjectTarget(target, expectedRepository)
      if (expectedRepository) mountIntent.checkoutMode = checkoutMode(node, expectedRepository)
      if (!isCurrent()) return false
      if (existing?.project && existing.project !== target.id) {
        throw new Error('This folder belongs to a different Project. Choose another folder.')
      }
    }
    const linked = existing?.project ? await getGraphNode(existing.project) : null
    if (!isCurrent()) return false
    if (!origin && linked?.kind === 'project') return existing
    const projects = await workspaceProjectCatalog(teamRoot ? ['team:main', 'private:local'] : ['private:local'])
    if (!isCurrent()) return false
    const matches = projectsForOrigin(projects, origin)
    if (!teamRoot && !target && !existing?.project && !matches.length) return null
    const conflict = matches.length > 0 && !matches.some(item => item.id === (target?.id || existing?.project))
    if (target && conflict) throw new Error('The GitHub repository belongs to another Project. Choose its folder instead.')
    if (existing?.project && linked?.kind === 'project' && !conflict) return existing
    if (existing && !existing.project && !target && !matches.length) return existing
    const selected = target?.id || (!existing?.project && matches.length === 1 ? matches[0].id : '')
    const scope = target?.provenance?.scopeId || target?.scopeId || projects.find(item => item.id === selected)?.scopeId
    const draft = selected
      ? { project: selected, graphScope: existing?.graphScope || (scope === 'private:local' ? 'workspace' : 'team') }
      : await requestWorkspaceSetup({
          path: workspace,
          projects,
          initialConfig: existing,
          error: conflict && existing?.project
            ? 'The saved Project and GitHub repository differ. Choose the Project for this folder.'
            : existing?.project ? 'The linked Project is unavailable. Select another Project or None.'
            : matches.length > 1 ? 'Several Projects use this repository. Choose one.' : '',
        })
    if (!isCurrent() || !draft) return false

    if (create) {
      await invoke('create_dir', { path: workspace, exclusive: true })
      if (!isCurrent()) return false
      // Publication is a separate action on Project Home.
      await setProjectGitMode(workspace, 'local', { initialize: true })
      if (!isCurrent()) return false
    }
    let project = String(draft.project || '').trim()
    const newProjectTitle = String(draft.newProjectTitle || '').trim()
    if (newProjectTitle) {
      const created = await createGraphNode({
        kind: 'project',
        title: newProjectTitle,
        scopeId: teamRoot ? 'team:main' : 'private:local',
      })
      if (!isCurrent()) return false
      project = created.id
    }
    return saveWorkspaceConfig(workspace, {
      id: existing?.id,
      project,
      graphScope: draft.graphScope,
    })
  }

  async function selectProject(project, { openHome = true } = {}) {
    if (!project?.id || disposed) return false
    const generation = ++openGeneration
    const current = () => !disposed && generation === openGeneration
    const switchingFolder = graphTransitionDepth > 0
    graphTransitionDepth += 1
    try {
      const previous = workspaceFiles.workspacePath
      const leavingProjectId = graph.homeProjectId || graph.workspaceProjectId
      const scopeId = project.scopeId || project.provenance?.scopeId
      const currentFolder = previous && (graph.workspaceProjectId === project.id || scopeId?.startsWith('project:'))
      let needsHome = openHome
      let canFallbackToHome = () => current() && !workbench.activeActivityId
      if (currentFolder && switchingFolder) {
        if (!await openWorkspace(previous, {
          activate: !openHome,
          project,
          restoreActivity: !openHome,
          fallbackToHome: !openHome,
          generation,
        })) return false
      } else if (!currentFolder) {
        const folders = (await projectWorkspacePaths(project.id)) || []
        if (!current()) return false
        const recent = settings.recentWorkspaceFolders || []
        const available = new Set(folders.map(folder => folder.path))
        const path = recent.find(path => available.has(path)) || folders[0]?.path
        if (path) {
          if (!await openWorkspace(path, {
            activate: !openHome,
            project,
            restoreActivity: !openHome,
            fallbackToHome: !openHome,
            generation,
          })) return false
        } else {
          let restoredActivityId = ''
          let activityAfterSelect = workbench.activeActivityId
          const hasNoActiveTab = () => {
            const currentTab = workbench.activeActivityId !== activityAfterSelect
              ? workbench.activeActivityId
              : restoredActivityId
            return !currentTab
          }
          if (previous || switchingFolder || graph.projectRoot) {
            await prepareEditorWorkspaceSwitch()
            if (!current()) return false
            rememberActiveActivity(previous, leavingProjectId)
            await workspaceFiles.openWorkspace('')
            if (!current()) return false
            settings.set('mimirWorkspaceFolder', '')
            ensureCoreActivities('')
            editorFiles.setWorkspaceScope?.('', recent)
            if (openHome) {
              workbench.selectWorkspaceActivity('')
            } else {
              const workspaceView = rememberedWorkspaceView('', project.id)
              restoredActivityId = restoreWorkspaceActivity(workspaceView)
              if (restoredActivityId) {
                if (restoredActivityId === 'files') openCoreActivity('files')
                else {
                  focusNarrowPane('activity')
                  workbench.setPaneState('activity', 'expanded')
                }
              }
            }
            activityAfterSelect = workbench.activeActivityId
            const warning = await mountBusinessGraph('', { isCurrent: current })
            if (!current()) return false
            if (warning) throw new Error(warning)
            canFallbackToHome = () => current() && hasNoActiveTab()
            needsHome = openHome || hasNoActiveTab()
          } else if (leavingProjectId !== project.id) {
            rememberActiveActivity('', leavingProjectId)
            if (!openHome) {
              const workspaceView = rememberedWorkspaceView('', project.id)
              restoredActivityId = restoreWorkspaceActivity(workspaceView)
              if (restoredActivityId) {
                if (restoredActivityId === 'files') openCoreActivity('files')
                else {
                  focusNarrowPane('activity')
                  workbench.setPaneState('activity', 'expanded')
                }
              }
            }
            activityAfterSelect = workbench.activeActivityId
            canFallbackToHome = () => current() && hasNoActiveTab()
            needsHome = openHome || hasNoActiveTab()
          } else {
            needsHome = openHome || !workbench.activeActivityId
          }
        }
      } else {
        needsHome = openHome || !workbench.activeActivityId
      }
      if (!current()) return false
      settings.set('folderlessProjectId', workspaceFiles.workspacePath ? '' : project.id)
      if (needsHome) {
        await activateProjectHome(project.id, {
          required: openHome,
          isCurrent: current,
          shouldActivate: openHome ? current : canFallbackToHome,
        })
      } else if (!workspaceFiles.workspacePath || graph.workspaceProjectId !== project.id) {
        graph.homeProjectId = project.id
      }
      return true
    } catch (cause) {
      if (current()) diagnostic.value = errorMessage(cause)
      return false
    } finally {
      graphTransitionDepth -= 1
    }
  }

  function registerRecentWorkspaceConfigs() {
    const paths = Array.isArray(settings.recentWorkspaceFolders)
      ? settings.recentWorkspaceFolders
      : []
    void Promise.allSettled(paths.map(path => loadWorkspaceConfig(path)))
  }

  let configuringWorkspace = false
  async function configureWorkspace() {
    const workspace = workspaceFiles.workspacePath
    if (!workspace || configuringWorkspace || disposed) return
    configuringWorkspace = true
    try {
      const existing = await loadWorkspaceConfig(workspace)
      const projects = await workspaceProjectCatalog()
      if (disposed || workspaceFiles.workspacePath !== workspace) return
      const draft = await requestWorkspaceSetup({ path: workspace, projects, initialConfig: existing })
      if (!draft || disposed || workspaceFiles.workspacePath !== workspace) return
      let project = String(draft.project || '').trim()
      const title = String(draft.newProjectTitle || '').trim()
      if (title) {
        const created = await createGraphNode({
          kind: 'project', title, scopeId: graph.defaultWriteScope('project'),
        })
        project = created.id
      }
      const saved = await saveWorkspaceConfig(workspace, { id: existing?.id, project, graphScope: draft.graphScope })
      if (disposed || workspaceFiles.workspacePath !== workspace) return
      graph.setWorkspaceConfiguration(saved)
      await graph.refresh({ quiet: true })
    } catch (cause) {
      diagnostic.value = `Workspace setup failed: ${errorMessage(cause)}`
    } finally {
      configuringWorkspace = false
    }
  }

  function rememberWorkspace(path) {
    const normalized = String(path || '').trim()
    if (!normalized) return
    const previous = Array.isArray(settings.recentWorkspaceFolders)
      ? settings.recentWorkspaceFolders
      : []
    settings.set(
      'recentWorkspaceFolders',
      [normalized, ...previous.filter(candidate => candidate !== normalized)],
    )
  }

  function workspaceStatusCandidates() {
    const paths = []
    const seen = new Set()
    const add = (path) => {
      const normalized = normalizedWorkspacePath(path)
      if (!normalized || seen.has(normalized)) return
      seen.add(normalized)
      paths.push(String(path).trim())
    }
    add(workspaceFiles.workspacePath)
    add(settings.mimirWorkspaceFolder)
    for (const path of Array.isArray(settings.recentWorkspaceFolders)
      ? settings.recentWorkspaceFolders
      : []) add(path)
    for (const activity of Array.isArray(activities.visibleActivities)
      ? activities.visibleActivities
      : []) {
      add(activityWorkspacePath(activity, id => launchers.byId?.(id)))
    }
    return paths
  }

  function reconcileWorkspaces({ force = false } = {}) {
    if (typeof window === 'undefined' || !window.__TAURI_INTERNALS__) {
      return Promise.resolve(false)
    }
    const paths = workspaceStatusCandidates()
    const signature = paths.map(normalizedWorkspacePath).sort().join('\n')
    const fresh = signature === workspaceStatusSignature
      && Date.now() - workspaceStatusCheckedAt < WORKSPACE_STATUS_TTL_MS
    if (!force && fresh) return Promise.resolve(true)
    if (workspaceStatusPromise) return workspaceStatusPromise

    workspaceStatusPromise = workspacePathStatuses(paths)
      .then((statuses) => {
        const candidates = new Set(paths.map(normalizedWorkspacePath))
        const nextUnavailable = new Set(
          [...unavailableWorkspacePaths.value].filter(path => candidates.has(path)),
        )
        for (const status of Array.isArray(statuses) ? statuses : []) {
          const path = normalizedWorkspacePath(status?.path)
          if (!path) continue
          if (status.available === false) nextUnavailable.add(path)
          else if (status.available === true) nextUnavailable.delete(path)
        }
        unavailableWorkspacePaths.value = nextUnavailable
        workspaceStatusSignature = signature
        workspaceStatusCheckedAt = Date.now()
        return true
      })
      .catch(() => false)
      .finally(() => {
        workspaceStatusPromise = null
      })
    return workspaceStatusPromise
  }

  function markWorkspaceAvailable(path) {
    const normalized = normalizedWorkspacePath(path)
    if (!normalized || !unavailableWorkspacePaths.value.has(normalized)) return
    const next = new Set(unavailableWorkspacePaths.value)
    next.delete(normalized)
    unavailableWorkspacePaths.value = next
    workspaceStatusCheckedAt = 0
  }

  function dispose() {
    disposed = true
    openGeneration += 1
    stopGraphSourceWatch()
    graph.stop()
    automaticResumeEnabled = false
    automaticResumeQueue = []
    queuedAutomaticResumeIds.clear()
  }

  return {
    chooseWorkspace,
    configureWorkspace,
    createWorkspace,
    dispose,
    ensureCoreActivities,
    focusNarrowPane,
    getProjectFiles,
    gettingProjectFiles,
    initialized,
    mountBusinessGraph,
    openWorkspace,
    selectProject,
    persistWorkbench,
    reconcileWorkspaces,
    responsiveZone,
    start,
    syncResponsiveLayout,
    unavailableWorkspacePaths,
    viewportWidth,
  }
}

function automaticResumeUnavailableReason(activity, preset) {
  if (!preset) return 'The launcher preset is unavailable.'
  if (!activity.host?.resumeStrategy || activity.host.resumeStrategy === 'none') {
    return 'The launcher does not support exact session resume.'
  }
  if (!String(activity.session?.cliSessionId || '').trim()) {
    return 'The exact provider session id is unavailable.'
  }
  return ''
}

function newProjectDefaultPath(currentPath) {
  const value = String(currentPath || '').replace(/[\\/]+$/, '')
  const separatorIndex = Math.max(value.lastIndexOf('/'), value.lastIndexOf('\\'))
  if (separatorIndex < 0) return 'Untitled project'
  return `${value.slice(0, separatorIndex + 1)}Untitled project`
}

function errorMessage(error) {
  return error instanceof Error ? error.message : String(error || 'Unknown failure')
}
