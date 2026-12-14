<template>
  <section
    ref="root"
    data-tracker-app
    :data-tracker-mode="tracker.mode"
    class="tracker-app flex h-full min-h-0 flex-col overflow-hidden bg-chrome-high text-ink"
    tabindex="-1"
  >
    <Teleport :to="actionsHost" :disabled="!actionsHost">
      <div v-if="tracker.enabled" :class="actionsHost ? 'contents' : 'pane-bar'">
        <button
          type="button"
          data-tracker-pause
          class="no-drag h-7 border border-rule px-2 text-[11px] font-semibold text-ink-2 hover:bg-chrome-mid hover:text-ink"
          @click="toggleArmed"
        >
          {{ tracker.armed ? 'Pause' : 'Resume' }}
        </button>
        <button
          v-if="tracker.mode !== 'break'"
          type="button"
          data-tracker-start-break
          class="no-drag -ml-px h-7 border border-rule px-2 text-[11px] font-semibold text-ink-2 hover:bg-chrome-mid hover:text-ink"
          @click="startBreak(20)"
        >
          Break 20m
        </button>
        <button
          v-else
          type="button"
          data-tracker-end-break
          class="no-drag -ml-px h-7 border border-accent/40 bg-accent-soft px-2 text-[11px] font-semibold text-accent hover:bg-chrome-mid hover:text-ink"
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
      <nav class="ranges" aria-label="Tracker range">
        <button
          v-for="tab in tabs" :key="tab.id" type="button" :data-tracker-tab="tab.id"
          :aria-current="selectedTab === tab.id ? 'page' : undefined"
          @click="selectedTab = tab.id"
        >
          {{ tab.label }}
        </button>
      </nav>
    </div>

    <div
      v-if="tracker.error || error"
      data-tracker-error
      class="flex shrink-0 items-start gap-2 border-b border-rem/25 bg-rem/5 px-3 py-2 text-[11px] text-rem"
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
        <p class="text-[11px] font-semibold text-ink">Tracker needs Accessibility access</p>
        <p class="mt-0.5 text-[11px] text-ink-3">Grant Mimir access in macOS settings, then return here. Collection begins without a restart.</p>
      </div>
      <button
        type="button"
        class="h-6 shrink-0 border border-rem/35 px-2 text-[11px] font-semibold text-rem hover:bg-rem/10"
        @click="requestAccess"
      >
        Open settings
      </button>
    </div>

    <div v-if="!tracker.enabled" class="flex items-center gap-3 border-b border-rule px-3 py-2 text-[11px] text-ink-3">
      Recording is off. Saved history remains available.
      <button type="button" data-tracker-enable-empty class="text-accent hover:underline" @click="enable">Record activity</button>
    </div>
    <div v-if="correction" class="flex flex-wrap items-center gap-3 border-b border-rule-light px-3 py-2 text-[11px]" role="status" data-tracker-correction-result>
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

    <div v-if="projectUndo" class="border-b border-rule-light px-4 py-2 text-[12px]" role="status">
      Project updated. <button type="button" class="text-accent hover:underline" @click="undoProject">Undo</button>
    </div>
    <main
      v-show="selectedTab !== 'classifications'" ref="reportPane" data-tracker-report
      class="min-h-0 flex-1 overflow-y-auto bg-surface" :aria-busy="loading"
    >
      <div class="report">
        <header class="period">
          <h2 data-tracker-range-label aria-live="polite">{{ rangeTitle }}</h2>
          <div v-if="selectedTab !== 'all'" class="flex items-center gap-1">
            <button type="button" aria-label="Previous range" class="pane-icon-button" @click="moveRange(-1)">
              <IconChevronLeft :size="17" />
            </button>
            <button type="button" aria-label="Next range" class="pane-icon-button" :disabled="currentPeriod" @click="moveRange(1)">
              <IconChevronRight :size="17" />
            </button>
            <button v-if="!currentPeriod" type="button" class="ml-1 text-[12px] text-accent hover:underline" @click="anchor = new Date()">
              {{ selectedTab === 'day' ? 'Today' : 'This ' + selectedTab }}
            </button>
          </div>
        </header>

        <template v-if="report">
          <TrackerPatterns
            v-model:averages="showAverages"
            :report="report" :previous="previous" :project-key="projectKey" :range="range" :period="selectedTab"
            @clear="projectKey = null" @open="openPeriod"
          />

          <TrackerJournal
            v-if="isDay || projectKey !== null" class="section-gap"
            :day="isDay" :sessions="sessions" :session="session" :start-ms="range.startMs"
            :project-key="projectKey" :project-labels="projectLabels"
            @select="selectSession" @day="openPeriod('day', $event)"
          >
            <div class="session-details">
              <div v-if="session.activity === 'Work' && projectOptions.length" class="flex flex-wrap items-center gap-2 text-[12px]" :inert="correcting">
                <span>Session project</span>
                <div class="w-52">
                  <TrackerCategorySelect
                    :options="Object.keys(projectLabels)" :labels="projectLabels"
                    :model-value="session.projectKey ?? projectKey ?? ''" aria-label="Assign session to project"
                    @update:model-value="assignProject(session.blockIds, $event)"
                  />
                </div>
              </div>
              <TrackerLog v-bind="logProps" v-on="logEvents" />
            </div>
          </TrackerJournal>

          <div v-if="projectKey === null" class="breakdown section-gap">
            <TrackerProjectSummary :report="report" :day="isDay" @project="projectKey = $event" />
            <TrackerOverview :report="report" />
          </div>

          <details v-if="!session" class="section-gap extra" :open="journalOpen" @toggle="toggleLog">
            <summary>Activity details</summary>
            <template v-if="journalOpen">
              <TrackerTimeline
                v-if="isDay && projectKey === null"
                :blocks="timelineBlocks" :start-ms="range.startMs" :end-ms="range.endMs"
                :now-ms="now" @select="selectBlock"
              />
              <TrackerLog v-bind="logProps" v-on="logEvents" />
            </template>
          </details>
          <details class="extra">
            <summary>Classification status</summary>
            <div class="flex flex-wrap items-center gap-3 pb-3 text-[12px]" role="status" data-tracker-classification-progress>
              <span>{{ classificationStatus }}</span>
              <span v-if="tracker.status.config.classificationEnabled && tracker.classificationProgress.pending" class="text-ink-3">
                Automatic classification starts the next day.
              </span>
              <button type="button" class="ml-auto text-accent hover:underline disabled:opacity-40"
                :disabled="!tracker.status.config.classificationEnabled || tracker.classificationProgress.running" @click="classifyNow">
                Classify now
              </button>
            </div>
          </details>
        </template>
        <p v-else-if="loading" role="status" class="py-6 text-[13px] text-ink-3">Loading activity…</p>
      </div>
    </main>
  </section>
</template>

<script setup>
import { Teleport, computed, onMounted, onUnmounted, ref, shallowRef, watch } from 'vue'
import {
  IconAlertTriangle,
  IconChevronLeft,
  IconChevronRight,
  IconLockAccess,
  IconRefresh,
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
import TrackerPatterns from './tracker/TrackerPatterns.vue'
import TrackerJournal from './tracker/TrackerJournal.vue'
import { daySessions } from './tracker/trackerJournal.js'
import { moveRangeAnchor, rangeLabel, reportRange } from './tracker/trackerDateRange.js'
import { usePaneChrome } from '../composables/usePaneChrome.js'

const props = defineProps({
  active: { type: Boolean, default: false },
})

const tracker = useTrackerStore()
const root = ref(null)
const reportPane = ref(null)
const selectedTab = ref('month')
const isDay = computed(() => selectedTab.value === 'day')
const projectKey = ref(null)
const session = ref(null)
const projectUndo = ref('')
const projectRules = ref([])
const journalOpen = ref(false)
const projectOptions = computed(() => (report.value?.projects || []).filter((p) => p.key))
const projectLabels = computed(() =>
  Object.fromEntries([...projectOptions.value.map((p) => [p.key, p.name]), ['', 'Without a project']]),
)
function resetJournal() {
  window.clearTimeout(searchTimer)
  pageGeneration++
  page.value = undefined
  session.value = null
  selectedBlock.value = null
  search.value = ''
  offset.value = 0
  journalOpen.value = false
}
function selectSession(value) {
  resetJournal()
  session.value = value
  if (value) void loadPage()
}
function toggleLog(event) {
  if (session.value || journalOpen.value === event.target.open) return
  resetJournal()
  journalOpen.value = event.target.open
  if (journalOpen.value) void loadPage()
}
function selectBlock(block) {
  selectedBlock.value = block
}
async function assignProject(ids, key, match = false) {
  if (correcting.value) return
  correcting.value = true
  try {
    projectUndo.value = await editTrackerProject(ids, key, match)
    selectedBlock.value = null
    if (session.value) resetJournal()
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
const search = ref('')
const offset = ref(0)
const report = shallowRef(null)
const previous = shallowRef(null)
const showAverages = ref(false)
const page = shallowRef()
const timelineBlocks = shallowRef([])
const sessions = computed(() => isDay.value
  ? daySessions(timelineBlocks.value, range.value)
  : report.value?.sessions || [])
const logProps = computed(() => ({
  page: page.value, search: search.value, projectLabels: projectLabels.value,
  correcting: correcting.value, selectedBlock: selectedBlock.value,
}))
const logEvents = { select: selectBlock, correct: correctActivity, search: setSearch, page: setOffset, assign: assignProject }
let pageGeneration = 0
const rules = ref([])
let refreshGeneration = 0
let searchTimer = null
let tickTimer = null

const tabs = [
  { id: 'day', label: 'Day' },
  { id: 'week', label: 'Week' },
  { id: 'month', label: 'Month' },
  { id: 'year', label: 'Year' },
  { id: 'all', label: 'All time' },
  { id: 'classifications', label: 'Rules' },
]
const range = computed(() => reportRange(selectedTab.value, anchor.value))
const currentPeriod = computed(() => range.value.startMs <= now.value && range.value.endMs > now.value)
const rangeTitle = computed(() => rangeLabel(selectedTab.value, range.value))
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
  if (!tracker.enabled) return 'Recording off'
  if (tracker.mode === 'break') return `Break · ${duration(tracker.status.breakRemainingSeconds || 0)} remaining`
  if (tracker.mode === 'needs-access') return 'Needs Accessibility · no window evidence yet'
  if (tracker.mode === 'paused') return 'Recording paused'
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
    : 'Waiting for activity'
})
const { actionsHost } = usePaneChrome({
  active: () => props.active,
  meta: statusLine,
})

watch(
  [
    () => range.value.startMs,
    () => range.value.endMs,
    selectedTab,
    projectKey,
  ],
  ([start, end, tab], [oldStart, oldEnd, oldTab]) => {
    resetJournal()
    refreshGeneration++
    if (reportPane.value) reportPane.value.scrollTop = 0
    const changedPeriod = start !== oldStart || end !== oldEnd || tab !== oldTab
    if (changedPeriod) previous.value = null
    report.value = null
    if (!ready.value || !props.active) return
    if (tab === 'classifications') void loadClassifications()
    else void refreshData({ compare: changedPeriod || !previous.value })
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
    if (props.active && tracker.enabled && ['day', 'week', 'month'].includes(selectedTab.value) && currentPeriod.value) {
      void refreshData({ quiet: true, compare: false })
    }
  }, 30_000)
})

onUnmounted(() => {
  disposed = true
  pageGeneration++
  refreshGeneration++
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

async function refreshData({ quiet = false, compare = true } = {}) {
  const generation = ++refreshGeneration
  if (!quiet) loading.value = true
  error.value = ''
  const timezone = tracker.status.config.timezone
  try {
    const [nextReport, blocks] = await Promise.all([
      tracker.report({ ...range.value, timezone, projectKey: projectKey.value }),
      isDay.value ? loadTimeline(range.value, projectKey.value) : [],
    ])
    if (generation !== refreshGeneration) return
    report.value = nextReport
    timelineBlocks.value = blocks
    if (session.value) {
      const current = sessions.value.find(row => row.startMs === session.value.startMs)
      if (!current || current.blockIds.join() !== session.value.blockIds.join()) resetJournal()
      else session.value = { ...session.value, ...current }
    }
    if (journalOpen.value || session.value) void loadPage()
    loading.value = false

    // The comparison is secondary. Never delay the current chart or re-scan
    // last month on a timer, a session click, or a search in the activity log.
    if (compare && ['week', 'month', 'year'].includes(selectedTab.value)) {
      const prior = reportRange(selectedTab.value, range.value.startMs - 1)
      const result = await tracker.report({ ...prior, timezone })
      if (generation === refreshGeneration) previous.value = result
    }
  } catch (cause) {
    if (generation === refreshGeneration) error.value = message(cause)
  } finally {
    if (generation === refreshGeneration) loading.value = false
  }
}

async function loadPage() {
  const generation = ++pageGeneration
  try {
    const next = await tracker.query({
      startMs: session.value?.startMs ?? range.value.startMs,
      endMs: session.value?.endMs ?? range.value.endMs,
      projectKey: projectKey.value,
      categories: [],
      search: search.value.trim() || null,
      offset: offset.value,
      limit: 100,
    })
    if (generation !== pageGeneration) return
    page.value = next
    if (selectedBlock.value) {
      selectedBlock.value = [...next.blocks, ...timelineBlocks.value]
        .find(block => block.id === selectedBlock.value.id) || null
    }
  } catch (cause) {
    if (generation === pageGeneration) error.value = message(cause)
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

function moveRange(direction) {
  anchor.value = moveRangeAnchor(anchor.value, selectedTab.value, direction)
}

function openPeriod(tab, start) {
  const bounds = reportRange(tab, start)
  anchor.value = new Date(bounds.startMs <= now.value && now.value < bounds.endMs ? now.value : start)
  selectedTab.value = tab
}

function setSearch(value) {
  search.value = value
  offset.value = 0
  window.clearTimeout(searchTimer)
  searchTimer = window.setTimeout(loadPage, 180)
}

function setOffset(value) {
  offset.value = Math.max(0, Number(value || 0))
  void loadPage()
}

async function saveClassification(update) {
  await tracker.updateClassification(update)
  await loadClassifications()
  if (selectedTab.value !== 'classifications') await refreshData({ quiet: true })
}

async function loadTimeline(value, projectKey) {
  const blocks = []
  let nextOffset = 0
  let total = 0
  do {
    const next = await tracker.query({
      startMs: value.startMs,
      endMs: value.endMs,
      projectKey,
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

function message(cause) {
  return cause instanceof Error ? cause.message : String(cause || 'Tracker data could not load.')
}
</script>

<style scoped>
.tracker-app { container: tracker / inline-size; }

.ranges { display: flex; align-self: stretch; width: 100%; }
.ranges button { padding-inline: clamp(6px, 2cqw, 14px); color: var(--color-ink-3); }
.ranges button:last-child { margin-left: auto; }
.ranges button:hover { background: var(--color-chrome-mid); color: var(--color-ink); }
.ranges button[aria-current] { color: var(--color-ink); font-weight: 600; background: var(--color-accent-soft); border-bottom: 2px solid var(--color-accent); }
.report { max-width: 1020px; margin-inline: auto; padding: clamp(16px, 5cqw, 44px); }
.period { display: flex; align-items: center; flex-wrap: wrap; gap: 6px 12px; }
.period h2 { font-size: clamp(18px, 3cqw, 22px); font-weight: 600; letter-spacing: -0.02em; }
.section-gap { margin-top: clamp(24px, 5cqw, 38px); }
.session-details { padding: 14px 0 16px; }
.breakdown { display: grid; align-items: start; gap: 28px; }
.extra { border-top: 1px solid var(--color-rule-light); }
.extra summary { padding: 14px 0; cursor: pointer; font-size: 13px; font-weight: 500; color: var(--color-ink-2); }
.extra summary:hover { color: var(--color-accent); }
@container tracker (min-width: 790px) {
  .breakdown { grid-template-columns: minmax(0, 1.65fr) minmax(0, 1fr); gap: 6cqw; }
}

button:focus-visible {
  outline: 1px solid var(--color-accent);
  outline-offset: -1px;
}
</style>
