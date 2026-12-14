import { ref, computed, watch } from 'vue'
import { defineStore } from 'pinia'
import { emit, listen } from '@tauri-apps/api/event'
import { DEFAULT_WORKBENCH_ZOOM, applyWorkbenchZoom, clampWorkbenchZoom } from '../shared/workbenchZoom.js'
import { applySmartQuotes } from '../services/textInput.js'
import { AGENTS_STARTER, normalizeAgentsTemplate } from '../shared/agentInstructions.js'

const isTauri = () => typeof window !== 'undefined' && !!window.__TAURI_INTERNALS__
const STORAGE_KEY = 'mimir:editor:settings:v1'

const DARK_THEMES = ['slate', 'slate-contrast', 'monokai', 'dracula', 'zenith', 'synthwave']

export const DEFAULT_AI_GHOST_MODEL = 'claude-haiku-5-5'
export const DEFAULT_AI_INLINE_MODEL = 'claude-sonnet-5-5'

const DEFAULTS = {
  agentsTemplate: AGENTS_STARTER,
  workbenchZoom: DEFAULT_WORKBENCH_ZOOM,
  editorFontFamily: 'mono',
  editorFontSize: 16,
  editorTheme: 'parchment',
  editorWordWrap: true,
  editorLineNumbers: false,
  editorLineWidth: 'normal',
  editorAutoSave: true,
  editorSpellCheck: false,
  smartQuotes: false,
  editorToolbarMode: 'top',
  editorLivePreview: true,
  aiGhostSuggestions: true,
  aiGhostModel: DEFAULT_AI_GHOST_MODEL,
  aiInlineRewrite: true,
  aiInlineModel: DEFAULT_AI_INLINE_MODEL,
  mimirTerminalFontSize: 12,
  recentAppIds: [],
  activityNavigator: {
    mode: 'manual',
    order: [],
  },
  sidebarToolOrder: [],
  sidebarNewActivityOrder: [],
  sidebarChatsCollapsed: false,
  sidebarFilesCollapsed: false,
  sidebarFilesHeight: 240,
  showMainTabs: true,
  quickOpenShortcutsMinimized: false,
  chatNotifications: false,
  workbenchFileFavorites: {},
  workbenchFileSort: {},
  commentGateSkip: false,
  mimirWorkspaceFolder: '',
  folderlessProjectId: '',
  businessGraphViewState: {
    section: 'work',
    sectionViews: {
      all: 'list',
      work: 'board',
    },
    graph: { kind: '' },
    work: {
      project: '',
      groupBy: 'status',
      sortBy: 'priority',
      priority: '',
      assignee: '',
      collapsedStatuses: [],
      showClosedIssues: false,
      showEmptyProjects: false,
    },
  },
  businessGraphSelfPersonId: '',
  businessGraphOrganisationId: '',
  identitySetupComplete: false,
  recentWorkspaceFolders: [],
  workbenchLayout: {
    sidebar: { state: 'expanded', width: 280 },
    activity: { state: 'expanded', width: 560 },
    editor: { state: 'expanded', width: 520 },
    activeActivityId: '',
    openTabIds: [],
  },
}

export const useSettingsStore = defineStore('settings', () => {
  const settings = {}
  for (const [key, defaultVal] of Object.entries(DEFAULTS)) {
    settings[key] = ref(cloneSetting(defaultVal))
  }
  const settingsReady = ref(false)
  let loadPromise = null
  let saveQueue = Promise.resolve(true)
  let saveTimer = null
  let syncLeases = 0
  let syncUnlisten = null
  let syncInstallPromise = null

  // ── Load ──
  function load({ force = false } = {}) {
    if (loadPromise) return loadPromise
    loadPromise = (async () => {
      let saved = {}
      try {
        if (isTauri()) {
          const { loadSettings } = await import('../services/dataDir.js')
          const allSettings = await loadSettings()
          saved = allSettings.editor || {}
        } else {
          const raw = localStorage.getItem(STORAGE_KEY)
          if (raw) saved = JSON.parse(raw)
        }
      } catch { /* use defaults */ }

      for (const key of Object.keys(DEFAULTS)) {
        if (saved[key] !== undefined) {
          settings[key].value = normalizeSetting(key, cloneSetting(saved[key]))
        }
      }
      settingsReady.value = true
    })().finally(() => {
      loadPromise = null
    })
    return loadPromise
  }

  // ── Save ──
  function snapshotSettings() {
    const snapshot = {}
    for (const key of Object.keys(DEFAULTS)) {
      snapshot[key] = cloneSetting(settings[key].value)
    }
    return snapshot
  }

  async function persistSnapshot(snapshot) {
    try {
      if (isTauri()) {
        const { saveEditorSettings } = await import('../services/dataDir.js')
        await saveEditorSettings(snapshot)
        try {
          const { invoke } = await import('@tauri-apps/api/core')
          await invoke('settings_changed')
        } catch { /* ignore */ }
      } else {
        localStorage.setItem(STORAGE_KEY, JSON.stringify(snapshot))
      }
      return true
    } catch (err) {
      console.warn('[useSettings] save failed:', err)
      return false
    }
  }

  function enqueueSave(snapshot) {
    const operation = saveQueue.then(
      () => persistSnapshot(snapshot),
      () => persistSnapshot(snapshot),
    )
    saveQueue = operation.catch(() => false)
    return operation
  }

  function save() {
    if (saveTimer) {
      clearTimeout(saveTimer)
      saveTimer = null
    }
    return enqueueSave(snapshotSettings())
  }

  function flush() {
    return saveTimer ? save() : saveQueue
  }

  // ── Set: the only way to change a setting and persist it ──
  function set(key, value) {
    if (!(key in settings)) return
    settings[key].value = normalizeSetting(key, cloneSetting(value))
    if (!settingsReady.value) return
    clearTimeout(saveTimer)
    saveTimer = setTimeout(() => {
      saveTimer = null
      void enqueueSave(snapshotSettings())
    }, 300)
  }

  // ── Theme ──
  function applyTheme(theme) {
    const t = theme || 'parchment'
    document.documentElement.setAttribute('data-theme', t)
    if (isTauri()) {
      Promise.resolve(emit('mimir://theme-changed', { theme: t })).catch(() => {})
    }
    try { localStorage.setItem('mimir:theme', t) } catch {}
  }

  watch(settings.editorTheme, (val) => applyTheme(val))
  watch(settings.workbenchZoom, (val) => {
    void applyWorkbenchZoom(val)
  })
  // Wait for hydration: opening another window must not apply its temporary
  // default over the app-wide preference. Forced reloads use this same path.
  watch([settingsReady, settings.smartQuotes], ([ready, enabled]) => {
    if (ready) {
      void applySmartQuotes(enabled).catch(error => {
        console.warn('[useSettings] could not apply smart quotes:', error)
      })
    }
  })

  // ── Cross-window sync (Tauri only) ──
  function ensureSyncListener() {
    if (!isTauri() || syncUnlisten) return Promise.resolve()
    if (syncInstallPromise) return syncInstallPromise
    syncInstallPromise = Promise.resolve(
      listen('mimir://settings-changed', async () => {
        // Preserve this window's latest local edit before accepting another
        // window's complete snapshot.
        await flush()
        await load({ force: true })
        applyTheme(settings.editorTheme.value)
        void applyWorkbenchZoom(settings.workbenchZoom.value)
      }),
    )
      .then((unlisten) => {
        if (syncLeases > 0) syncUnlisten = unlisten
        else unlisten?.()
      })
      .catch(() => {})
      .finally(() => {
        syncInstallPromise = null
      })
    return syncInstallPromise
  }

  function startSync() {
    syncLeases++
    void ensureSyncListener()
    let released = false
    return () => {
      if (released) return
      released = true
      syncLeases = Math.max(0, syncLeases - 1)
      if (syncLeases === 0 && syncUnlisten) {
        syncUnlisten()
        syncUnlisten = null
      }
    }
  }

  // Kick off initial load
  load().then(() => {
    applyTheme(settings.editorTheme.value)
    void applyWorkbenchZoom(settings.workbenchZoom.value)
  })

  const isDarkTheme = computed(() => DARK_THEMES.includes(settings.editorTheme.value))

  return {
    ...settings,
    settingsReady,
    isDarkTheme,
    load,
    save,
    flush,
    set,
    applyTheme,
    startSync,
  }
})

function cloneSetting(value) {
  if (value && typeof value === 'object') return JSON.parse(JSON.stringify(value))
  return value
}

const NORMALIZERS = {
  agentsTemplate: normalizeAgentsTemplate,
  smartQuotes: value => value === true,
  workbenchZoom: clampWorkbenchZoom,
  sidebarFilesHeight: value => Number.isFinite(value) ? Math.max(112, Math.round(value)) : 240,
}

function normalizeSetting(key, value) {
  const normalize = NORMALIZERS[key]
  return normalize ? normalize(value) : value
}
