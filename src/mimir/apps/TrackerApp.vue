<template>
  <section
    ref="root"
    data-tracker-app
    :data-tracker-mode="tracker.mode"
    class="tracker-app flex h-full min-h-0 flex-col overflow-hidden bg-surface text-ink"
    tabindex="-1"
  >
    <Teleport :to="actionsHost" :disabled="!actionsHost">
      <div v-if="tracker.enabled" :class="actionsHost ? 'contents' : 'pane-bar'">
        <button
          type="button"
          data-tracker-pause
          class="no-drag h-7 border border-rule px-2 text-[9px] font-semibold text-ink-2 hover:bg-chrome-mid hover:text-ink"
          @click="toggleArmed"
        >
          {{ tracker.armed ? 'Pause' : 'Resume' }}
        </button>
        <button
          v-if="tracker.mode !== 'break'"
          type="button"
          data-tracker-start-break
          class="no-drag -ml-px h-7 border border-rule px-2 text-[9px] font-semibold text-ink-2 hover:bg-chrome-mid hover:text-ink"
          @click="startBreak(20)"
        >
          Break 20m
        </button>
        <button
          v-else
          type="button"
          data-tracker-end-break
          class="no-drag -ml-px h-7 border border-accent/40 bg-accent-soft px-2 text-[9px] font-semibold text-accent hover:bg-chrome-mid hover:text-ink"
          @click="endBreak"
        >
          End break · {{ duration(tracker.status.breakRemainingSeconds || 0) }}
        </button>
        <button
          type="button"
          title="Refresh tracker data"
          aria-label="Refresh tracker data"
          :disabled="loading"
          class="no-drag grid size-7 place-items-center text-ink-3 hover:bg-chrome-mid hover:text-ink disabled:opacity-40"
          @click="refreshAll"
        >
          <IconRefresh :size="13" :class="{ 'motion-safe:animate-spin': loading }" />
        </button>
      </div>
    </Teleport>

    <div data-tracker-rangebar class="pane-bar">
      <nav class="flex" aria-label="Tracker range">
        <button
          v-for="tab in tabs"
          :key="tab.id"
          type="button"
          :data-tracker-tab="tab.id"
          :aria-current="selectedTab === tab.id ? 'page' : undefined"
          class="px-3 font-mono text-[10px] font-semibold text-ink-3 hover:bg-chrome-mid hover:text-ink"
          :class="{ 'bg-surface text-accent': selectedTab === tab.id }"
          @click="selectTab(tab.id)"
        >
          {{ tab.label }}
        </button>
      </nav>

      <div v-if="selectedTab !== 'classifications'" class="ml-auto flex items-center">
        <button
          v-if="selectedTab !== 'all'"
          type="button"
          aria-label="Previous range"
          class="grid size-6 place-items-center text-ink-3 hover:bg-chrome-mid hover:text-ink"
          @click="moveRange(-1)"
        >
          <IconChevronLeft :size="13" />
        </button>
        <button
          type="button"
          data-tracker-range-label
          class="h-6 truncate px-2 text-center font-mono text-[9px] text-ink-2 hover:bg-chrome-mid"
          @click="goToday"
        >
          {{ rangeTitle }}
        </button>
        <button
          v-if="selectedTab !== 'all'"
          type="button"
          aria-label="Next range"
          class="grid size-6 place-items-center text-ink-3 hover:bg-chrome-mid hover:text-ink"
          @click="moveRange(1)"
        >
          <IconChevronRight :size="13" />
        </button>
      </div>
    </div>

    <div
      v-if="tracker.error || error"
      data-tracker-error
      class="flex shrink-0 items-start gap-2 border-b border-rem/25 bg-rem/5 px-3 py-2 text-[9px] text-rem"
      role="alert"
    >
      <IconAlertTriangle :size="12" class="mt-px shrink-0" />
      <span class="min-w-0 flex-1">{{ error || tracker.error }}</span>
      <button type="button" class="font-semibold" @click="dismissError">Dismiss</button>
    </div>

    <div
      v-if="tracker.enabled && tracker.mode === 'needs-access'"
      data-tracker-access-banner
      class="flex shrink-0 items-start gap-3 border-b border-rem/25 bg-rem/5 px-3 py-2"
    >
      <IconLockAccess :size="14" class="mt-px shrink-0 text-rem" />
      <div class="min-w-0 flex-1">
        <p class="text-[9px] font-semibold text-ink">Tracker is armed but waiting for Accessibility</p>
        <p class="mt-0.5 text-[9px] text-ink-3">Grant Mimir access in macOS settings, then return here. Collection begins without a restart.</p>
      </div>
      <button
        type="button"
        class="h-6 shrink-0 border border-rem/35 px-2 text-[9px] font-semibold text-rem hover:bg-rem/10"
        @click="requestAccess"
      >
        Open settings
      </button>
    </div>

    <div v-if="!tracker.enabled" class="flex items-center gap-3 border-b border-rule px-3 py-2 text-[10px] text-ink-3">
      Recording is off. Saved history remains available.
      <button type="button" data-tracker-enable-empty class="text-accent hover:underline" @click="enable">Record activity</button>
    </div>
    <div v-if="correction" class="flex flex-wrap items-center gap-3 border-b border-rule-light px-3 py-2 text-[10px]" role="status" data-tracker-correction-result>
      <span>Updated {{ correction.affected }} matching activities.</span>
      <button type="button" class="text-accent hover:underline" :disabled="correcting" @click="undoCorrection">Undo</button>
      <button type="button" class="text-accent hover:underline" @click="scopeOpen = !scopeOpen">Change scope</button>
      <template v-if="scopeOpen">
        <button v-for="scope in correctionScopes" :key="scope.value" type="button" class="border border-rule px-2 py-1 hover:bg-chrome-mid disabled:opacity-40" :disabled="correcting || scope.value === correction.scope" @click="changeCorrectionScope(scope.value)">{{ scope.label }}</button>
      </template>
    </div>

    <section v-if="selectedTab==='classifications' && projectRules.length" class="max-h-48 overflow-auto border-b border-rule px-4 py-3">
      <h2 class="mb-1 text-sm font-semibold">Project rules</h2>
      <div v-for="rule in projectRules" :key="rule.token" class="flex items-center gap-3 border-t border-rule-light py-2 text-xs">
        <span class="min-w-0 flex-1 truncate" :title="rule.label">{{ rule.label }}</span><span>{{ rule.project }}</span>
        <button class="text-accent" type="button" @click="undoRule(rule.token)">Undo rule</button>
      </div>
    </section>
    <TrackerClassifications
      v-show="selectedTab === 'classifications'"
      :rules="rules"
      :save-rule="saveClassification"
      @saved="loadClassifications"
    />

    <main
      v-show="selectedTab !== 'classifications'"
      class="min-h-0 flex-1 overflow-y-auto"
      data-tracker-report
    >
      <TrackerProjectSummary :session-open="!!session" :report="report" :project-key="projectKey" :timezone="tracker.status.config.timezone"
        @project="selectProject" @session="selectSession" @day="openDay" />
      <div v-if="projectUndo" class="px-4 py-2 text-xs" role="status">Project updated. <button type="button" class="text-accent" @click="undoProject">Undo</button></div>
      <TrackerTimeline
        v-if="selectedTab === 'day' && projectKey === null"
        :blocks="timelineBlocks"
        :start-ms="range.startMs"
        :end-ms="range.endMs"
        :now-ms="now"
        @select="selectBlock"
      />

      <aside
        ref="inspector" tabindex="-1"
        v-if="selectedBlock"
        data-tracker-block-inspector
        class="tracker-inspector relative grid border-b border-rule bg-accent-soft/40 px-3 py-2"
      >
        <div class="min-w-0 pr-7">
          <p class="truncate text-[9px] font-semibold text-ink">
            {{ selectedBlock.appName || selectedBlock.activity }}
            <span class="font-normal text-ink-3">· {{ selectedBlock.subcategory || selectedBlock.domain || selectedBlock.offReason || 'No detail' }}</span>
          </p>
          <p class="mt-0.5 truncate font-mono text-[9px] text-ink-4">
            {{ dateTime(selectedBlock.startMs) }} → {{ dateTime(selectedBlock.endMs) }} ·
            {{ duration(selectedBlock.durationSeconds) }}
          </p>
        </div>
        <div v-if="!['AFK', 'OFF', 'Break'].includes(selectedBlock.activity)" class="mt-2 max-w-[150px]" :inert="correcting">
          <TrackerCategorySelect :model-value="selectedBlock.activity === 'UNKNOWN' ? 'Pending' : selectedBlock.activity" :options="['Work', 'Leisure', 'Other']" aria-label="Correct activity category" @update:model-value="correctActivity({ block: selectedBlock, activity: $event })" />
        </div>
        <div v-if="!['AFK','OFF','Break'].includes(selectedBlock.activity) && projectOptions.length" class="flex max-w-sm flex-wrap items-center gap-2 text-xs" :inert="correcting">
          <span>Project</span><div class="w-44"><TrackerCategorySelect :model-value="selectedBlock.projectKey || ''" :labels="projectLabels" :options="Object.keys(projectLabels)" aria-label="Assign activity to project" @update:model-value="assignProject([selectedBlock.id],$event,recurring)" /></div>
          <label v-if="selectedBlock.canMatchProject"><input v-model="recurring" type="checkbox"> Apply to matching past and future activities</label>
        </div>
        <button
          type="button"
          aria-label="Close block detail"
          class="tracker-inspector-close absolute right-2 top-2 grid size-6 place-items-center text-ink-3 hover:bg-chrome-mid"
          @click="selectedBlock = null"
        >
          <IconX :size="12" />
        </button>
      </aside>

      <section v-if="session" class="flex flex-wrap items-center gap-3 border-t border-rule px-4 py-2 text-xs">
        <strong>{{ dateTime(session.startMs) }} · {{ duration(session.seconds) }}</strong>
        <div class="w-44" :inert="correcting">
          <TrackerCategorySelect :options="Object.keys(projectLabels)" :labels="projectLabels" :model-value="projectKey" aria-label="Assign session to project" @update:model-value="assignProject(session.blockIds,$event)" />
        </div>
        <button type="button" class="text-accent" @click="selectProject(projectKey)">Close session</button>
      </section>
      <details :open="journalOpen || selectedTab === 'day'" class="border-t border-rule" @toggle="journalOpen=$event.target.open">
        <summary class="cursor-pointer px-4 py-3 text-xs font-semibold">Activity journal</summary>
        <TrackerLog
          :page="page"
          :search="search"
          :project-labels="projectLabels"
          :correcting="correcting"
          @correct="correctActivity"
          @select="selectBlock"
          @search="setSearch"
          @page="setOffset"
        />
      </details>
      <details v-if="projectKey === null" class="border-t border-rule">
        <summary class="cursor-pointer px-4 py-3 text-xs">Activity statistics</summary>
        <TrackerOverview :report="report" />
      </details>
      <details class="border-t border-rule">
        <summary class="cursor-pointer px-4 py-3 text-xs">Classification status</summary>
        <div class="flex flex-wrap items-center gap-3 border-b border-rule-light px-3 py-2 text-[10px] text-ink-3" role="status" data-tracker-classification-progress>
      <span>{{ classificationStatus }}</span>
      <span v-if="tracker.status.config.classificationEnabled && tracker.classificationProgress.pending" class="text-ink-4">Today runs tomorrow. Classify now includes today.</span>
      <button type="button" class="ml-auto text-accent hover:underline disabled:opacity-40" :disabled="!tracker.status.config.classificationEnabled || tracker.classificationProgress.running" @click="classifyNow">Classify now</button>
    </div>
      </details>
    </main>
  </section>
</template>

<script setup>
import { Teleport, nextTick, computed, onMounted, onUnmounted, ref, watch } from 'vue'
import {
  IconAlertTriangle,
  IconChevronLeft,
  IconChevronRight,
  IconTimeline,
  IconLockAccess,
  IconRefresh,
  IconX,
} from '@tabler/icons-vue'
import { useTrackerStore } from '../../stores/tracker.js'
import TrackerClassifications from './tracker/TrackerClassifications.vue'
import TrackerLog from './tracker/TrackerLog.vue'
import TrackerCategorySelect from './tracker/TrackerCategorySelect.vue'
import { editTrackerProject, undoTrackerProject, trackerProjectRules } from '../../services/tracker.js'
import { duration } from './tracker/trackerDuration.js'
import TrackerProjectSummary from './tracker/TrackerProjectSummary.vue'
import TrackerOverview from './tracker/TrackerOverview.vue'
import TrackerTimeline from './tracker/TrackerTimeline.vue'
import { moveRangeAnchor, reportRange } from './tracker/trackerDateRange.js'
import { usePaneChrome } from '../composables/usePaneChrome.js'

const props = defineProps({
  active: { type: Boolean, default: false },
})

const tracker = useTrackerStore()
const root = ref(null)
const selectedTab = ref('week')
const projectKey = ref(null)
const session = ref(null)
const projectUndo = ref('')
const projectRules = ref([])
const recurring = ref(false)
const journalOpen = ref(false)
const projectOptions = computed(() => (report.value.projects || []).filter((p) => p.key))
const projectLabels = computed(() =>
  Object.fromEntries([...projectOptions.value.map((p) => [p.key, p.name]), ['', 'Without a project']]),
)
function selectProject(key) {
  projectKey.value = key
  resetJournal()
  void refreshData()
}
function resetJournal() {
  session.value = null
  selectedBlock.value = null
  search.value = ''
  offset.value = 0
  journalOpen.value = false
}
function selectSession(value) {
  resetJournal()
  session.value = value
  journalOpen.value = true
  void refreshData()
}
async function selectBlock(block) {
  selectedBlock.value = block
  recurring.value = false
  await nextTick()
  inspector.value?.focus()
}
async function assignProject(ids, key, match = false) {
  if (correcting.value) return
  correcting.value = true
  try {
    projectUndo.value = await editTrackerProject(ids, key, match)
    selectedBlock.value = null
    session.value = null
    await refreshData()
  } catch (cause) {
    error.value = message(cause)
  } finally {
    correcting.value = false
  }
}
async function undoProject() {
  try {
    await undoTrackerProject(projectUndo.value)
    projectUndo.value = ''
    await refreshData()
  } catch (cause) {
    error.value = message(cause)
  }
}

const anchor = ref(new Date())
const now = ref(Date.now())
const loading = ref(false)
const error = ref('')
const ready = ref(false)
const selectedBlock = ref(null)
const inspector = ref(null)
const search = ref('')
const offset = ref(0)
const report = ref(emptyReport())
const page = ref({ blocks: [], total: 0, offset: 0, limit: 100 })
const timelineBlocks = ref([])
const rules = ref([])
let refreshGeneration = 0
let searchTimer = null
let tickTimer = null

const tabs = [
  { id: 'day', label: 'Day' },
  { id: 'week', label: 'Week' },
  { id: 'month', label: 'Month' },
  { id: 'all', label: 'All' },
  { id: 'classifications', label: 'Rules' },
]
const range = computed(() => reportRange(selectedTab.value, anchor.value))
const rangeTitle = computed(() => formatRangeTitle(selectedTab.value, range.value))
const correction = ref(null)
const correctionInput = ref(null)
const correcting = ref(false)
const scopeOpen = ref(false)
const classificationStatus = computed(() => {
  const progress = tracker.classificationProgress
  if (!tracker.status.config.classificationEnabled) return 'AI categorisation is off'
  if (progress.message) return progress.message
  if (progress.pending) return `${progress.running ? 'Updating history' : 'Pending'} · ${progress.pending} activities across ${progress.pendingDays} days`
  return 'History is up to date · completed days are classified automatically'
})
const correctionScopes = computed(() => [
  { value: 'occurrence', label: 'Only this occurrence' },
  ...(correctionInput.value?.block.windowTitle ? [{ value: 'title', label: 'Matching title' }] : []),
  ...(correctionInput.value?.block.domain ? [{ value: 'website', label: 'Entire website' }] : []),
  { value: 'app', label: 'Entire app' },
].filter(scope => !correction.value?.availableScopes || correction.value.availableScopes.includes(scope.value)))
async function correctActivity(input, scope = null, replaces = null) {
  if (correcting.value) return
  correcting.value = true
  error.value = ''
  try {
    const receipt = await tracker.correctActivity({ blockId: input.block.id, activity: input.activity, scope, replaces })
    correction.value = receipt
    correctionInput.value = input
    scopeOpen.value = false
    if (selectedBlock.value?.id === input.block.id) selectedBlock.value = { ...selectedBlock.value, activity: input.activity }
    await refreshData({ quiet: true })
    await tracker.refreshClassificationProgress()
  } catch (cause) { error.value = message(cause) }
  finally { correcting.value = false }
}
async function changeCorrectionScope(scope) {
  await correctActivity(correctionInput.value, scope, correction.value.token)
}
async function undoCorrection() {
  if (correcting.value) return
  correcting.value = true
  try {
    await tracker.undoCorrection(correction.value.token)
    correction.value = null
    selectedBlock.value = null
    await refreshData({ quiet: true })
    await tracker.refreshClassificationProgress()
  } catch (cause) { error.value = message(cause) }
  finally { correcting.value = false }
}
async function classifyNow() {
  try {
    await tracker.classifyNow()
    await tracker.refreshClassificationProgress()
  } catch (cause) { error.value = message(cause) }
}

const statusLine = computed(() => {
  if (!tracker.enabled) return 'Disabled · no collector running'
  if (tracker.mode === 'break') return `Break · ${duration(tracker.status.breakRemainingSeconds || 0)} remaining`
  if (tracker.mode === 'needs-access') return 'Needs Accessibility · no window evidence yet'
  if (tracker.mode === 'paused') return 'Paused · history retained'
  if (tracker.mode === 'unsupported') return 'This collector currently requires macOS'
  if (tracker.mode === 'error') return tracker.status.diagnostic || 'Collector needs attention'
  const current = tracker.status.current
  if (current?.activity === 'UNKNOWN') {
    const subject = current.domain || current.appName || 'new application'
    return tracker.status.config.classificationEnabled
      ? `Classifying · ${subject}`
      : `Needs classification · ${subject}`
  }
  return current
    ? `${current.activity} · ${current.domain || current.appName || current.subcategory || 'system'}`
    : 'Armed · waiting for first observation'
})
const { actionsHost } = usePaneChrome({
  active: () => props.active,
  meta: statusLine,
})

watch(
  [
    () => range.value.startMs,
    () => range.value.endMs,
    () => selectedTab.value,
  ],
  () => {
    if (!ready.value || !props.active) return
    if (selectedTab.value === 'classifications') void loadClassifications()
    else void refreshData()
  },
)
watch(() => tracker.status.revision, () => {
  if (!ready.value || !props.active) return
  if (selectedTab.value === 'classifications') void loadClassifications()
  else if (selectedTab.value === 'day') void refreshData({ quiet: true })
})
watch(() => tracker.classificationProgress.revision, () => {
  if (ready.value && props.active && !['day', 'classifications'].includes(selectedTab.value)) void refreshData({ quiet: true })
})
watch(() => props.active, (active) => {
  if (ready.value && active) void refreshAll()
})

let disposed = false

onMounted(async () => {
  await tracker.initialize().catch(cause => { error.value = message(cause) })
  if (disposed) return
  ready.value = true
  if (selectedTab.value === 'classifications') await loadClassifications()
  else await refreshData()
  if (disposed) return
  tickTimer = window.setInterval(() => {
    now.value = Date.now()
    if (props.active) void tracker.refreshClassificationProgress().catch(cause => { error.value = message(cause) })
    if (props.active && tracker.enabled && ['day','week','month'].includes(selectedTab.value) && now.value >= range.value.startMs && now.value < range.value.endMs) {
      void refreshData({ quiet: true })
    }
  }, 30_000)
})

onUnmounted(() => {
  disposed = true
  window.clearInterval(tickTimer)
  window.clearTimeout(searchTimer)
})

function focusEntry() {
  root.value?.focus()
}

defineExpose({ focusEntry })

async function refreshAll() {
  await tracker.refresh().catch(cause => { error.value = message(cause) })
  if (selectedTab.value === 'classifications') await loadClassifications()
  else await refreshData()
}

async function refreshData({ quiet = false } = {}) {
  const generation = ++refreshGeneration
  if (!quiet) loading.value = true
  error.value = ''
  try {
    const query = {
      startMs: session.value?.startMs ?? range.value.startMs,
      endMs: session.value?.endMs ?? range.value.endMs,
      projectKey: projectKey.value,
      categories: [],
      search: search.value.trim() || null,
      offset: offset.value,
      limit: 100,
    }
    const requests = [
      tracker.report({
        startMs: range.value.startMs,
        endMs: range.value.endMs,
        timezone: tracker.status.config.timezone, projectKey:projectKey.value,
      }),
      tracker.query(query),
    ]
    if (selectedTab.value === 'day' && projectKey.value === null) {
      requests.push(loadTimeline(range.value))
    }
    const [nextReport, nextPage, timelinePage] = await Promise.all(requests)
    if (generation !== refreshGeneration) return
    report.value = nextReport
    page.value = nextPage
    timelineBlocks.value = timelinePage || []
    if (selectedBlock.value) {
      selectedBlock.value = [...nextPage.blocks, ...timelineBlocks.value]
        .find(block => block.id === selectedBlock.value.id) || null
    }
  } catch (cause) {
    if (generation === refreshGeneration) error.value = message(cause)
  } finally {
    if (generation === refreshGeneration) loading.value = false
  }
}

async function undoRule(token) {
  try {
    await undoTrackerProject(token)
    if (projectUndo.value === token) projectUndo.value=''
    await loadClassifications()
  } catch(cause){ error.value=message(cause) }
}
async function loadClassifications() {
  loading.value = true
  error.value = ''
  try {
    const [categories, projects] = await Promise.all([tracker.classifications(), trackerProjectRules()])
    rules.value = categories || []
    projectRules.value = projects || []
  } catch (cause) {
    error.value = message(cause)
  } finally {
    loading.value = false
  }
}

function selectTab(tab) {
  resetJournal()
  selectedTab.value = tab
  selectedBlock.value = null
  offset.value = 0

}

function moveRange(direction) {
  resetJournal()
  anchor.value = moveRangeAnchor(anchor.value, selectedTab.value, direction)
  offset.value = 0
}

function openDay(day) {
  resetJournal()
  anchor.value = new Date(day + 'T12:00:00')
  selectedTab.value = 'day'
}
function goToday() {
  resetJournal()
  anchor.value = new Date()
  offset.value = 0
}

function setSearch(value) {
  search.value = value
  offset.value = 0
  window.clearTimeout(searchTimer)
  searchTimer = window.setTimeout(() => refreshData(), 180)
}

function setOffset(value) {
  offset.value = Math.max(0, Number(value || 0))
  void refreshData()
}

async function saveClassification(update) {
  await tracker.updateClassification(update)
  await loadClassifications()
  if (selectedTab.value !== 'classifications') await refreshData({ quiet: true })
}

async function loadTimeline(value) {
  const blocks = []
  let nextOffset = 0
  let total = 0
  do {
    const next = await tracker.query({
      startMs: value.startMs,
      endMs: value.endMs,
      categories: [],
      search: null,
      offset: nextOffset,
      limit: 500,
    })
    blocks.push(...next.blocks)
    total = next.total
    if (!next.blocks.length) break
    nextOffset += next.blocks.length
  } while (nextOffset < total)
  return blocks.sort((left, right) => left.startMs - right.startMs || left.id - right.id)
}

async function toggleArmed() {
  await act(() => tracker.setArmed(!tracker.armed))
}

async function startBreak(minutes) {
  await act(() => tracker.startBreak(minutes))
}

async function endBreak() {
  await act(() => tracker.endBreak())
}

async function requestAccess() {
  await act(() => tracker.requestAccessibility())
}

async function enable() {
  await act(() => tracker.setEnabled(true))
}

async function act(operation) {
  error.value = ''
  try {
    await operation()
    await refreshAll()
  } catch (cause) {
    error.value = message(cause)
  }
}

function dismissError() {
  error.value = ''
  tracker.clearError()
}

function formatRangeTitle(tab, value) {
  if (tab === 'all') return 'All recorded time'
  const start = new Date(value.startMs)
  const end = new Date(value.endMs - 1)
  if (tab === 'day') {
    return new Intl.DateTimeFormat(undefined, {
      weekday: 'short',
      month: 'short',
      day: 'numeric',
    }).format(start)
  }
  if (tab === 'month') {
    return new Intl.DateTimeFormat(undefined, { month: 'long', year: 'numeric' }).format(start)
  }
  const formatter = new Intl.DateTimeFormat(undefined, { month: 'short', day: 'numeric' })
  return `${formatter.format(start)}–${formatter.format(end)}`
}

function dateTime(value) {
  return new Intl.DateTimeFormat(undefined, {
    month: 'short',
    day: '2-digit',
    hour: '2-digit',
    minute: '2-digit',
    second: '2-digit',
  }).format(new Date(value))
}


function emptyReport() {
  return {
    totals: {},
    days: [],
    topApps: [],
    subcategories: [],
    heatmap: [],
    totalTrackedSeconds: 0,
    longestWorkStreakSeconds: 0,
    workLeisureRatio: null,
    totalBlocks: 0,
  }
}

function message(cause) {
  return cause instanceof Error ? cause.message : String(cause || 'Tracker data could not load.')
}
</script>

<style scoped>
.tracker-app { container: tracker / inline-size; }

@container tracker (min-width: 520px) {
  .tracker-inspector {
    grid-template-columns: minmax(0, 1fr) auto;
    align-items: center;
  }
  .tracker-inspector > div { padding-right: 0; }
  .tracker-inspector-close { position: static; }
}

button:focus-visible {
  outline: 1px solid var(--color-accent);
  outline-offset: -1px;
}
</style>
