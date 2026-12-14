<template>
  <Teleport to="body">
    <Transition name="quick-open">
      <div
        v-if="open"
        ref="dialog"
        data-quick-open
        class="fixed inset-0 z-[240] flex justify-center bg-black/20 px-4 pt-6"
        :class="{ 'quick-open-with-shortcuts': chordsEnabled && !settings.quickOpenShortcutsMinimized }"
        role="dialog"
        aria-modal="true"
        aria-labelledby="quick-open-title"
        @keydown.capture="preserveComposition"
        @keydown="onDialogKeydown"
        @mimir-go-to-shortcut="onNativeShortcut"
      >
        <h2 id="quick-open-title" class="sr-only">{{ dialogTitle }}</h2>
        <button
          type="button"
          data-quick-open-backdrop
          tabindex="-1"
          aria-label="Close Go to"
          class="absolute inset-0"
          @click="requestClose"
        />
        <div
          data-quick-open-panel
          class="relative flex max-h-[min(520px,calc(100vh-48px))] w-full max-w-[760px] flex-col self-start overflow-hidden border border-rule bg-surface"
        >
          <div class="flex h-11 shrink-0 items-center gap-2 border-b border-rule px-3">
            <button
              v-if="inNewActivityView"
              type="button"
              data-quick-open-back
              title="Back to Go to"
              aria-label="Back to Go to"
              class="grid size-7 shrink-0 place-items-center text-ink-3 hover:bg-chrome-mid hover:text-ink focus-visible:outline-none focus-visible:ring-1 focus-visible:ring-accent"
              @click="leaveNewActivityView"
            >
              <IconArrowLeft :size="15" :stroke-width="1.8" />
            </button>
            <IconSearch v-else :size="16" :stroke-width="1.7" class="text-ink-3" />
            <span
              v-if="scope !== 'all' && !inNewActivityView"
              data-quick-open-scope
              class="shrink-0 bg-chrome-high px-1.5 py-1 font-mono text-[9px] uppercase tracking-[0.08em] text-ink-2"
            >
              {{ scopeLabel }}
            </span>
            <input
              ref="input"
              v-model="query"
              data-quick-open-input
              type="search"
              :placeholder="inputPlaceholder"
              autocomplete="off"
              autocorrect="off"
              autocapitalize="off"
              writingsuggestions="false"
              spellcheck="false"
              role="combobox"
              aria-autocomplete="list"
              aria-controls="quick-open-results"
              :aria-expanded="results.length > 0"
              :aria-activedescendant="selectedResult?.optionId"
              class="h-full min-w-0 flex-1 bg-transparent font-mono text-[12px] text-ink outline-none placeholder:text-ink-4"
              @input="onInput"
              @keydown.down.prevent="moveSelection(1)"
              @keydown.up.prevent="moveSelection(-1)"
              @keydown.home.prevent="selectEdge('start')"
              @keydown.end.prevent="selectEdge('end')"
              @keydown.enter.prevent="confirm"
              @keydown.backspace="onInputBackspace"
            />
            <kbd class="font-mono text-[9px] text-ink-3">{{ inNewActivityView ? 'ESC BACK' : 'ESC' }}</kbd>
          </div>

          <div
            id="quick-open-results"
            class="min-h-0 overflow-y-auto py-1"
            role="listbox"
            :aria-label="resultsLabel"
          >
            <template v-for="(result, index) in results" :key="result.key">
              <div
                v-if="startsGroup(index)"
                :data-quick-open-group="result.group"
                class="flex items-center justify-between px-3 pb-1 pt-2 font-mono text-[9px] uppercase tracking-[0.12em] text-ink-4"
                role="presentation"
              >
                <span>{{ result.group }}</span>
                <span v-if="prefixForGroup(result.group)" class="normal-case tracking-normal">
                  {{ prefixForGroup(result.group) }}
                </span>
              </div>
              <button
                type="button"
                data-quick-open-row
                :data-quick-open-type="result.type"
                :data-quick-open-key="result.key"
                :id="result.optionId"
                role="option"
                :aria-selected="index === selectedIndex"
                :tabindex="index === selectedIndex ? 0 : -1"
                class="group flex w-full gap-2.5 px-3 text-left hover:bg-chrome-mid"
                :class="[
                  result.type === 'history'
                    ? 'min-h-[72px] items-start py-2.5'
                    : 'min-h-10 items-center py-1.5',
                  { 'bg-accent-soft': index === selectedIndex },
                ]"
                @focus="setSelection(index)"
                @mouseenter="setSelection(index)"
                @keydown.down.prevent="moveSelection(1, true)"
                @keydown.up.prevent="moveSelection(-1, true)"
                @keydown.home.prevent="selectEdge('start', true)"
                @keydown.end.prevent="selectEdge('end', true)"
                @keydown.enter.prevent="activate(result)"
                @click="activate(result)"
              >
                <span
                  v-if="result.type !== 'project'"
                  class="grid size-7 shrink-0 place-items-center text-ink-3"
                  :class="{ 'mt-0.5': result.type === 'history' }"
                >
                  <component
                    :is="iconFor(result.icon)"
                    :size="15"
                    :stroke-width="1.7"
                    :monochrome="true"
                    aria-hidden="true"
                  />
                </span>
                <span class="min-w-0 flex-1">
                  <span class="flex min-w-0 items-baseline gap-2">
                    <span class="min-w-0 truncate text-[11px] font-medium text-ink"
                      :class="result.type === 'project' ? 'flex-3' : 'flex-1'">
                      {{ result.title }}
                    </span>
                    <span
                      v-if="result.project"
                      data-quick-open-project
                      class="max-w-[30%] shrink-0 truncate bg-chrome-high px-1.5 font-mono text-[9px] text-ink-2"
                    >
                      {{ result.project }}
                    </span>
                    <span v-if="result.type === 'project'" dir="rtl" :title="result.path"
                      class="min-w-0 max-w-max flex-2 truncate font-mono text-[10px] text-ink-3">
                      <bdi dir="ltr">{{ result.meta }}</bdi>
                    </span>
                    <span v-else class="max-w-[48%] shrink-0 truncate font-mono text-[9px] text-ink-3">{{ result.meta }}</span>
                  </span>
                  <span
                    v-if="result.detail"
                    data-quick-open-detail
                    class="mt-0.5 block truncate font-mono text-[9px] text-ink-3"
                  >
                    {{ result.detail }}
                  </span>
                  <span
                    v-if="result.snippet"
                    data-quick-open-snippet
                    class="block font-mono text-[9px] text-ink-3"
                    :class="result.type === 'history'
                      ? 'mt-1 line-clamp-2 whitespace-normal leading-[1.35]'
                      : 'mt-0.5 truncate'"
                  >
                    {{ result.snippet }}
                  </span>
                </span>
                <span
                  class="shrink-0 font-mono text-[8px] uppercase tracking-[0.06em] text-ink-4 group-hover:text-ink-2"
                  :class="{ 'mt-1': result.type === 'history' }"
                >
                  {{ result.verb }}
                </span>
                <ProjectScopeIcon v-if="result.type === 'project'" :scope="result.projectScope" class="text-ink-4" />
              </button>
            </template>

            <div v-if="scope === 'graph' && graphHasMore" role="status" class="px-3 py-2 text-[11px] text-ink-3">100 matches shown. Refine your search to narrow the results.</div>
            <div
              v-if="searchError"
              data-quick-open-error
              class="grid h-20 place-items-center px-6 text-center text-[11px] text-rem"
              role="alert"
            >
              {{ searchError }}
            </div>
            <div
              v-else-if="results.length && (searching || indexingFiles)"
              data-quick-open-status
              class="border-t border-rule-light px-3 py-1.5 font-mono text-[10px] text-ink-3"
              role="status"
            >
              {{ indexingFiles ? 'Indexing workspace files…' : 'Searching…' }}
            </div>
            <div
              v-else-if="searching || indexingFiles"
              data-quick-open-status
              class="grid h-20 place-items-center text-[11px] text-ink-3"
              role="status"
            >
              {{ indexingFiles && !searching ? 'Indexing workspace files…' : 'Searching…' }}
            </div>
            <div
              v-else-if="!results.length"
              class="grid h-24 place-items-center text-[11px] text-ink-3"
            >
              {{ emptyMessage }}
            </div>
          </div>

          <div class="flex h-7 shrink-0 items-center gap-3 border-t border-rule bg-chrome-high px-3 font-mono text-[9px] text-ink-3">
            <button v-if="!inNewActivityView" type="button" data-quick-open-new-tab class="px-1 text-ink hover:bg-chrome-mid focus-visible:outline focus-visible:outline-1 focus-visible:outline-accent" @click="enterNewActivityView">New tab</button>
            <span>↑↓ select</span>
            <span>↵ {{ selectedResult?.verb || 'open' }}</span>
            <span class="ml-auto">
              {{ inNewActivityView ? 'Esc back · choose a source' : 'a: activities · p: projects · f: files · g: graph · n: new · h: history' }}
            </span>
          </div>
        </div>
        <aside v-if="chordsEnabled && !settings.quickOpenShortcutsMinimized" data-quick-open-shortcuts
          aria-label="Go to shortcuts" class="quick-open-shortcuts absolute bottom-4 right-4 flex max-h-[calc(100dvh_-_32px)] w-[240px] max-w-[calc(100%_-_32px)] flex-col overflow-hidden rounded border border-rule bg-surface text-ink shadow-sm">
          <div class="flex shrink-0 items-center justify-between pl-3 pr-1 py-1">
            <span class="text-[11px] font-medium">Go to shortcuts</span>
            <button type="button" data-quick-open-shortcuts-minimize class="pane-icon-button" aria-label="Minimize shortcut panel" title="Minimize shortcut panel" @click="setShortcutsMinimized(true)"><IconMinus :size="14" /></button>
          </div>
          <div class="shrink-0 px-3 pb-1 font-mono text-[10px] text-ink-3">{{ chordPrefix }} →</div>
          <div class="min-h-0 overflow-y-auto">
            <button v-for="binding in availableChords" :key="binding.id" type="button" :data-quick-open-chord="binding.id"
              :aria-label="`${binding.label} (${shortcutSequenceKeys(binding).join(' ')})`"
              class="flex min-h-7 w-full items-center justify-between gap-3 px-3 text-left text-[11px] hover:bg-chrome-mid focus-visible:outline focus-visible:outline-1 focus-visible:-outline-offset-1 focus-visible:outline-accent"
              @click="activateChord(binding)">
              <span>{{ binding.label }}</span><kbd class="shrink-0 font-mono text-[10px] text-ink-3">{{ shortcutKeys(binding).join(' ') }}</kbd>
            </button>
          </div>
          <div class="mt-1 shrink-0 border-t border-rule px-3 py-2 text-[10px] text-ink-3">Active while Go to is open</div>
        </aside>
        <button v-else-if="chordsEnabled" type="button" data-quick-open-shortcuts-restore
          class="absolute bottom-4 right-4 grid size-8 place-items-center rounded border border-rule bg-surface text-ink-3 hover:bg-chrome-mid hover:text-ink focus-visible:outline focus-visible:outline-1 focus-visible:outline-accent"
          aria-label="Show shortcut panel" title="Show Go to shortcuts" :aria-expanded="false" @click="setShortcutsMinimized(false)"><IconKeyboard :size="16" /></button>
      </div>
    </Transition>
  </Teleport>
</template>

<script setup>
import { computed, nextTick, onBeforeUnmount, ref, watch } from 'vue'
import {
  IconApps,
  IconArrowLeft,
  IconClockPlay,
  IconTimeline,
  IconFile,
  IconFileStack,
  IconFolderOpen,
  IconFolderPlus,
  IconFocus2,
  IconHash,
  IconKeyboard,
  IconMathPi,
  IconMinus,
  IconPlus,
  IconRobot,
  IconSearch,
  IconSparkles,
  IconTerminal2,
  IconTopologyStar3,
  IconUser,
} from '@tabler/icons-vue'
import { useWorkspaceFilesStore } from '../../stores/workspaceFiles.js'
import { useSettingsStore } from '../../stores/settings.js'
import { SHORTCUTS, matchShortcut, shortcutForEvent, shortcutKeys, shortcutSequenceKeys } from '../../shared/shortcuts.js'
import { searchGraph } from '../../services/businessGraph.js'
import { searchActivityHistory } from '../../services/activities.js'
import IconProviderAnthropic from '../../shared/icons/IconProviderAnthropic.vue'
import IconProviderOpenAI from '../../shared/icons/IconProviderOpenAI.vue'
import ProjectScopeIcon from './ProjectScopeIcon.vue'
import {
  buildQuickOpenResults,
  parseQuickOpenQuery,
} from '../quickOpenResults.js'

const SEARCH_DEBOUNCE_MS = 130
const OPTIMISTIC_FILE_LIMIT = 200

const props = defineProps({
  open: { type: Boolean, default: false },
  initialView: { type: String, default: 'root' },
  preferredTargetId: { type: String, default: '' },
  tools: { type: Array, default: () => [] },
  chats: { type: Array, default: () => [] },
  canCreateProject: Boolean,
  projects: { type: Array, default: () => [] },
  currentProjectPath: { type: String, default: '' },
  newActivity: { type: Array, default: () => [] },
  activities: { type: Array, default: () => [] },
  documents: { type: Array, default: () => [] },
  recentFiles: { type: Array, default: () => [] },
  recentTabKeys: { type: Array, default: () => [] },
  currentTabKey: { type: String, default: '' },
  history: { type: Array, default: () => [] },
})
const emit = defineEmits(['close', 'activate'])
const files = useWorkspaceFilesStore()
const settings = useSettingsStore()
const chordsEnabled = computed(() => props.open && props.initialView === 'root')
const chords = SHORTCUTS.filter(binding => binding.scope === 'quick-open')
const chordPrefix = shortcutKeys(SHORTCUTS.find(binding => binding.id === 'quick-open')).join(' ')
const availableChords = computed(() => {
  if (!chordsEnabled.value) return []
  const launchers = props.newActivity.filter(row => row.id.startsWith('preset:') && row.available !== false && row.enabled !== false)
  const agents = launchers.filter(row => row.kind === 'agent')
  const terminal = launchers.find(row => row.kind === 'terminal' && row.id === 'preset:terminal')
    || launchers.find(row => row.kind === 'terminal')
  return chords.flatMap(binding => {
    if (binding.launcherKind) {
      const launcher = binding.launcherKind === 'agent' ? agents[binding.launcherIndex] : terminal
      return launcher ? [{ ...binding, label: `New ${launcher.title}`, targetId: launcher.id }] : []
    }
    return !binding.targetId || props.tools.some(tool => tool.id === binding.targetId && tool.available !== false) ? [binding] : []
  })
})
const query = ref('')
const input = ref(null)
const dialog = ref(null)
const selectedIndex = ref(0)
const searching = ref(false)
const searchError = ref('')
const historySnippets = ref(new Map())
const graphEntries = ref([])
const graphHasMore = ref(false)
const view = ref('root')
const inNewActivityView = computed(() => view.value === 'new-activity')
const parsedQuery = computed(() => parseQuickOpenQuery(query.value))
const scope = computed(() => (
  inNewActivityView.value ? 'new-activity' : parsedQuery.value.scope
))
const dialogTitle = computed(() => (
  inNewActivityView.value ? 'Go to: New activity'
    : scope.value === 'projects' ? 'Switch project'
      : props.initialView === 'tabs' ? 'New tab' : 'Go to'
))
const inputPlaceholder = computed(() => (
  inNewActivityView.value
    ? 'Find an activity source…'
    : scope.value === 'graph' ? 'Search Graph titles and content…'
    : 'Go to activities, tools, projects, files, chats, or history…'
))
const resultsLabel = computed(() => (
  inNewActivityView.value
    ? 'New activity sources'
    : scope.value === 'projects' ? 'Projects and project actions'
      : scope.value === 'graph' ? 'Graph entries'
      : 'New activities, tools, projects, files, chats, and history'
))
const emptyMessage = computed(() => {
  if (inNewActivityView.value) return 'No matching activity sources.'
  if (scope.value === 'graph') return parsedQuery.value.term ? 'No matching Graph entries.' : 'Type to search Graph titles and content.'
  if (scope.value === 'projects') return 'No matching projects.'
  if (scope.value === 'history' && !parsedQuery.value.term) {
    return 'No closed sessions in this project. Type to search all projects.'
  }
  return files.workspacePath
    ? 'No matching activities, tools, projects, files, chats, or history.'
    : 'No matching activities, tools, projects, chats, or history.'
})
const scopeLabel = computed(() => ({
  activities: 'Activities',
  projects: 'Projects',
  files: 'Files',
  graph: 'Graph',
  history: 'History',
  'new-activity': 'New activity',
  tools: 'Tools',
  chats: 'Chats',
}[scope.value] || 'All'))
const indexingFiles = computed(() => Boolean(
  files.loading
  && files.workspacePath
  && (scope.value === 'all' || scope.value === 'files'),
))

function optimisticFileEntries(term = '') {
  const indexed = Array.isArray(files.files) ? files.files : []
  const priorFiltered = term && Array.isArray(files.filteredFiles) ? files.filteredFiles : []
  const hasExtraSources = Boolean(
    props.recentFiles.length
    || priorFiltered.length
    || files.loading
    || files.isIndexPartial,
  )
  if (!hasExtraSources && indexed.length <= OPTIMISTIC_FILE_LIMIT) return indexed
  const entries = []
  const seen = new Set()
  const add = (entry) => {
    const key = normalizeQuickPath(entry?.path)
    if (!key || seen.has(key)) return
    seen.add(key)
    entries.push(entry)
  }
  for (const entry of priorFiltered) {
    add(entry)
  }
  const root = normalizeQuickPath(files.workspacePath)
  for (const rawPath of props.recentFiles) {
    const normalized = normalizeQuickPath(rawPath)
    if (!normalized || (root && !normalized.startsWith(`${root}/`))) continue
    const relativePath = root ? normalized.slice(root.length + 1) : normalized
    const name = relativePath.split('/').at(-1) || normalized
    add({ path: rawPath, name, relativePath })
  }
  const indexedLimit = Math.min(indexed.length, OPTIMISTIC_FILE_LIMIT)
  for (let index = 0; index < indexedLimit; index += 1) {
    add(indexed[index])
  }
  if (files.loading || entries.length < OPTIMISTIC_FILE_LIMIT) {
    for (const children of Object.values(files.treeChildren || {})) {
      for (const child of Array.isArray(children) ? children : []) {
        if (entries.length >= OPTIMISTIC_FILE_LIMIT) break
        if (!child?.isDirectory && child?.path) add(child)
      }
      if (entries.length >= OPTIMISTIC_FILE_LIMIT) break
    }
  }
  return entries
}

const results = computed(() => {
  if (!props.open) return []
  const { scope: activeScope, term } = parsedQuery.value
  const needsFiles = !inNewActivityView.value && (activeScope === 'all' || activeScope === 'files')
  let fileEntries = []
  let filesPreFiltered = false
  if (needsFiles) {
    if (term && Array.isArray(files.filteredFiles) && files.filteredQuery === term) {
      fileEntries = files.filteredFiles
      filesPreFiltered = true
    } else {
      fileEntries = optimisticFileEntries(term)
    }
  }
  return buildQuickOpenResults({
    query: query.value,
    tools: props.tools,
    chats: props.chats,
    projects: props.projects,
    canCreateProject: props.canCreateProject,
    currentProjectPath: props.currentProjectPath,
    newActivity: props.newActivity,
    activities: props.activities,
    documents: props.documents,
    recentTabKeys: props.recentTabKeys,
    currentTabKey: props.currentTabKey,
    history: props.history,
    files: fileEntries,
    filesPreFiltered,
    graphEntries: graphEntries.value,
    historySnippets: historySnippets.value,
    newActivityView: inNewActivityView.value,
    tabPicker: props.initialView === 'tabs',
  })
})
const selectedResult = computed(() => results.value[selectedIndex.value] || null)
let queryTimer = null
let searchGeneration = 0
let previousFocus = null

watch(
  () => props.open,
  async (open, wasOpen) => {
    if (!open) {
      cancelPendingSearch()
      if (wasOpen) {
        await nextTick()
        if (previousFocus?.isConnected) previousFocus.focus()
        previousFocus = null
      }
      return
    }
    previousFocus = document.activeElement
    cancelPendingSearch()
    query.value = props.initialView === 'projects' ? 'p: ' : ''
    searchError.value = ''
    historySnippets.value = new Map()
    view.value = props.initialView === 'new-activity' ? 'new-activity' : 'root'
    selectedIndex.value = preferredResultIndex()
    // Open and focus on the first frame without waiting for file search.
    if (props.initialView !== 'projects') void files.setQuery('')
    await nextTick()
    if (!props.open) return
    input.value?.focus()
    input.value?.setSelectionRange(query.value.length, query.value.length)
  },
  { immediate: true },
)

watch(
  () => results.value.map(result => result.key).join('|'),
  () => {
    selectedIndex.value = Math.min(
      selectedIndex.value,
      Math.max(results.value.length - 1, 0),
    )
  },
)

watch(() => props.currentProjectPath, () => {
  if (props.open && scope.value === 'graph') onInput()
})

function onInput() {
  cancelPendingSearch()
  selectedIndex.value = 0
  void scrollSelectionIntoView()
  historySnippets.value = new Map()
  if (inNewActivityView.value) {
    searching.value = false
    searchError.value = ''
    return
  }
  const { scope: nextScope, term } = parsedQuery.value
  const generation = ++searchGeneration
  const searchFiles = nextScope === 'all' || nextScope === 'files'
  const searchHistory = (Boolean(term) || nextScope === 'history')
    && (nextScope === 'all' || nextScope === 'history')
  const searchGraphEntries = nextScope === 'graph' && Boolean(term)
  searching.value = Boolean(term) && (searchFiles || searchHistory || searchGraphEntries)
  searchError.value = ''
  queryTimer = setTimeout(async () => {
    queryTimer = null
    const errors = []
    const jobs = []
    if (searchFiles) {
      jobs.push(
        files.setQuery(term).catch((cause) => errors.push(errorMessage(cause))),
      )
    } else {
      jobs.push(files.setQuery(''))
    }
    if (searchHistory) {
      jobs.push(
        searchActivityHistory(term, 30)
          .then((hits) => {
            if (generation !== searchGeneration) return
            historySnippets.value = new Map(
              (Array.isArray(hits) ? hits : [])
                .map(hit => [hit.activityId, String(hit.snippet || '')]),
            )
          })
          .catch((cause) => errors.push(errorMessage(cause))),
      )
    }
    if (searchGraphEntries) {
      jobs.push(searchGraph(term, { limit: 100 })
        .then(hits => {
          if (generation !== searchGeneration) return
          graphEntries.value = hits.slice(0, 100).map(hit => hit.node || hit)
          graphHasMore.value = hits.length >= 100
        })
        .catch(cause => errors.push(errorMessage(cause))))
    }
    await Promise.all(jobs)
    if (generation !== searchGeneration) return
    searchError.value = errors[0] || ''
    searching.value = false
  }, SEARCH_DEBOUNCE_MS)
}

function confirm() {
  if (selectedResult.value) activate(selectedResult.value)
}

function preferredResultIndex() {
  if (!inNewActivityView.value || !props.preferredTargetId) return 0
  const index = results.value.findIndex(
    result => result.targetId === props.preferredTargetId,
  )
  return index < 0 ? 0 : index
}

function activate(result) {
  if (result.type === 'new-activity-enter') {
    enterNewActivityView()
    return
  }
  // Selection owns the destination focus. Only cancellation returns to the opener.
  previousFocus = null
  emit('activate', result)
  requestClose()
}

function requestClose() {
  emit('close')
}

async function enterNewActivityView() {
  cancelPendingSearch()
  view.value = 'new-activity'
  query.value = ''
  selectedIndex.value = 0
  searchError.value = ''
  historySnippets.value = new Map()
  await nextTick()
  input.value?.focus()
}

async function leaveNewActivityView() {
  cancelPendingSearch()
  view.value = 'root'
  query.value = ''
  selectedIndex.value = 0
  searchError.value = ''
  historySnippets.value = new Map()
  void files.setQuery('')
  await nextTick()
  input.value?.focus()
}

function onInputBackspace(event) {
  if (inNewActivityView.value && !query.value) {
    event.preventDefault()
    void leaveNewActivityView()
  }
}

function setSelection(index) {
  selectedIndex.value = Math.min(Math.max(index, 0), Math.max(results.value.length - 1, 0))
}

function moveSelection(delta, focusRow = false) {
  const total = results.value.length
  if (!total) {
    selectedIndex.value = 0
    return
  }
  selectedIndex.value = (selectedIndex.value + delta + total) % total
  if (focusRow) focusSelectedRow()
  else void scrollSelectionIntoView()
}

function selectEdge(edge, focusRow = false) {
  selectedIndex.value = edge === 'end' ? Math.max(results.value.length - 1, 0) : 0
  if (focusRow) focusSelectedRow()
  else void scrollSelectionIntoView()
}

async function focusSelectedRow() {
  await nextTick()
  dialog.value?.querySelector(`#${selectedResult.value?.optionId}`)?.focus()
}

async function scrollSelectionIntoView() {
  await nextTick()
  dialog.value?.querySelector(`#${selectedResult.value?.optionId}`)
    ?.scrollIntoView?.({ block: 'nearest' })
}

function startsGroup(index) {
  return index === 0 || results.value[index - 1]?.group !== results.value[index]?.group
}

function prefixForGroup(group) {
  return {
    'New activity': 'n:',
    Activities: 'a:',
    Tools: 't:',
    Projects: 'p:',
    Files: 'f:',
    Graph: 'g:',
    Chats: 'c:',
    History: 'h:',
  }[group] || ''
}

function preserveComposition(event) {
  // Candidate selection belongs to the input method. Keep native defaults and
  // stop the input/row handlers before their prevent modifiers consume the key.
  if (event.isComposing || event.keyCode === 229) event.stopPropagation()
}

async function setShortcutsMinimized(value) {
  settings.set('quickOpenShortcutsMinimized', value)
  await nextTick()
  input.value?.focus()
}

async function activateChord(binding) {
  binding = availableChords.value.find(item => item.id === binding.id)
  if (!binding) return
  if (binding.resultType) {
    activate({ type: binding.resultType })
    return
  }
  if (binding.targetId) {
    activate({ type: binding.launcherKind ? 'new-activity' : 'tool', targetId: binding.targetId })
    return
  }
  view.value = 'root'
  query.value = binding.queryPrefix
  onInput()
  await nextTick()
  input.value?.focus()
  input.value?.setSelectionRange(query.value.length, query.value.length)
}

function onNativeShortcut(event) {
  if (!chordsEnabled.value) return
  const binding = matchShortcut({ key: event.detail?.key, primary: true }, ['quick-open'])
  if (!binding) return
  event.preventDefault()
  void activateChord(binding)
}

function onDialogKeydown(event) {
  if (!props.open || event.isComposing || event.keyCode === 229) return
  const chord = chordsEnabled.value && shortcutForEvent(event, ['quick-open'])
  if (chord) {
    event.preventDefault()
    event.stopPropagation()
    if (!event.repeat) void activateChord(chord)
    return
  }
  if (event.key === 'Escape') {
    event.preventDefault()
    event.stopPropagation()
    if (inNewActivityView.value) void leaveNewActivityView()
    else requestClose()
    return
  }
  if ((event.metaKey || event.ctrlKey) && event.key.toLowerCase() === 'w') {
    event.preventDefault()
    event.stopPropagation()
    requestClose()
    return
  }
  if (event.key !== 'Tab') return
  const targets = [
    dialog.value?.querySelector('[data-quick-open-back]'),
    input.value,
    dialog.value?.querySelector('[data-quick-open-row][tabindex="0"]'),
    dialog.value?.querySelector('[data-quick-open-new-tab]'),
    ...(dialog.value?.querySelectorAll('[data-quick-open-shortcuts] button, [data-quick-open-shortcuts-restore]') || []),
  ].filter(Boolean)
  if (!targets.length) return
  const current = targets.indexOf(document.activeElement)
  const next = event.shiftKey
    ? (current <= 0 ? targets.at(-1) : targets[current - 1])
    : (current < 0 || current === targets.length - 1 ? targets[0] : targets[current + 1])
  event.preventDefault()
  next.focus()
}

function cancelPendingSearch() {
  searchGeneration += 1
  clearTimeout(queryTimer)
  queryTimer = null
  searching.value = false
  graphEntries.value = []
  graphHasMore.value = false
}

function errorMessage(cause) {
  return cause instanceof Error ? cause.message : String(cause || 'Search failed.')
}

function normalizeQuickPath(value) {
  return String(value || '').replaceAll('\\', '/').replace(/\/+$/, '')
}

const icons = {
  files: IconFileStack,
  file: IconFile,
  agent: IconRobot,
  codex: IconProviderOpenAI,
  claude: IconProviderAnthropic,
  pi: IconMathPi,
  terminal: IconTerminal2,
  apps: IconApps,
  today: IconFocus2,
  graph: IconTopologyStar3,
  tracker: IconTimeline,
  routines: IconClockPlay,
  'project-open': IconFolderOpen,
  'project-create': IconFolderPlus,
  'chat-channel': IconHash,
  'chat-direct': IconUser,
  'new-activity': IconPlus,
  default: IconSparkles,
}

function iconFor(name) {
  return icons[name] || icons.default
}

onBeforeUnmount(() => {
  cancelPendingSearch()
  if (previousFocus?.isConnected) previousFocus.focus()
})
</script>

<style scoped>
/* Keep the current launcher geometry when the helper fits beside or below it.
   In smaller windows, reserve a second row so the two surfaces never overlap. */
@media (max-width: 1303px) {
  .quick-open-with-shortcuts {
    display: grid;
    grid-template-columns: minmax(0, 1fr);
    grid-template-rows: minmax(0, 1fr) auto;
    justify-items: center;
    gap: 12px;
    padding-bottom: 16px;
  }
  .quick-open-with-shortcuts [data-quick-open-panel] {
    min-height: 0;
    max-height: min(520px, 100%);
  }
  .quick-open-shortcuts {
    position: relative;
    right: auto;
    bottom: auto;
    justify-self: end;
    max-height: 45dvh;
  }
}

.quick-open-enter-active,
.quick-open-leave-active {
  transition: opacity 100ms ease;
}

.quick-open-enter-from,
.quick-open-leave-to {
  opacity: 0;
}

@media (prefers-reduced-motion: reduce) {
  .quick-open-enter-active,
  .quick-open-leave-active {
    transition: none;
  }
}
</style>
