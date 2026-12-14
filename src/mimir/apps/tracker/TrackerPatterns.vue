<template>
  <section aria-label="Work patterns" data-tracker-patterns>
    <div v-if="projectKey !== null" class="mt-3 flex flex-wrap items-center gap-x-2 gap-y-1 text-[13px]">
      <button type="button" data-tracker-clear-project class="flex items-center gap-1 text-accent hover:underline" @click="$emit('clear')">
        <IconChevronLeft :size="14" /> All projects
      </button>
      <strong class="min-w-0 wrap-anywhere">{{ pattern.project?.name || 'Work without a project' }}</strong>
    </div>

    <div class="headline" data-tracker-headline>
      <template v-if="pattern.seconds">
        <p class="flex flex-wrap items-baseline gap-x-2">
          <strong class="average">{{ duration(day ? pattern.seconds : pattern.average) }}</strong>
          <span class="text-[15px] text-ink-2">{{ day ? 'of work' : 'per workday' }}</span>
        </p>
        <p v-if="!day" class="mt-1 text-ink-2">
          {{ workdays(pattern.count) }} · {{ duration(pattern.seconds) }} total
        </p>
        <p v-else-if="projectKey === null" class="mt-1 text-ink-2">
          {{ duration(activeTime(report.totals)) }} active<span v-if="report.totals.Leisure"> · {{ duration(report.totals.Leisure) }} leisure</span>
        </p>
      </template>
      <template v-else>
        <p v-if="projectKey === null && activeTime(report.totals)" class="mb-1 text-[15px] text-ink-2">
          <strong class="average text-ink">{{ duration(activeTime(report.totals)) }}</strong> active
        </p>
        <p class="text-ink-2">{{ emptyTitle }}</p>
      </template>
    </div>
    <p v-if="projectKey === null && report.totals.UNKNOWN" class="mt-2 text-[12px] text-ink-3">
      {{ duration(report.totals.UNKNOWN) }} pending classification
    </p>
    <dl v-if="pattern.project?.key && pattern.seconds" class="other-totals">
      <div><dt>In Mimir</dt><dd>{{ duration(pattern.project.directSeconds) }}</dd></div>
      <div><dt>Inferred</dt><dd>{{ duration(pattern.project.inferredSeconds) }}</dd></div>
      <div v-if="pattern.project.manualSeconds"><dt>Assigned by you</dt><dd>{{ duration(pattern.project.manualSeconds) }}</dd></div>
    </dl>

    <div v-if="day && dayRanges.length" class="day-clock" data-tracker-clock="day">
      <h3 class="text-[12px] font-semibold">{{ clockTitle }}</h3>
      <div class="strip" role="img" :aria-label="clockDescription(dayRanges, clockTitle)">
        <div v-for="hour in [0, 6, 12, 18, 24]" :key="hour" class="tick" :style="{ left: position(hour * 3600) }">
          <span>{{ hourLabel(hour) }}</span>
        </div>
        <i v-for="([start, end], index) in dayRanges" :key="index" class="segment"
          :style="{ left: position(start), width: position(end - start) }" />
      </div>
    </div>

    <div v-if="!day && (pattern.count || activityOnly)" class="chart" data-tracker-chart>
      <header class="chart-head">
        <h3 class="font-semibold">{{ chartTitle }}</h3>
        <span v-if="!showWeekdays && !clock && highlight" class="text-ink-2">{{ describe(highlight) }}</span>
        <div v-if="canShowWeekdays" class="view-switch" role="radiogroup" aria-label="Work chart">
          <label>
            <input v-model="averages" type="radio" :name="viewGroup" :value="false" data-tracker-view="timeline">
            <span>Timeline</span>
          </label>
          <label>
            <input v-model="averages" type="radio" :name="viewGroup" :value="true" data-tracker-view="weekdays">
            <span>Weekday averages</span>
          </label>
        </div>
      </header>
      <TrackerClockRows v-if="showWeekdays" :averages="weekdays" />
      <TrackerClockRows
        v-else-if="clock" :period="period" :title="clockTitle" :days="dailyRows"
        @day="$emit('open', 'day', $event)"
      />
      <div v-else class="plot" :class="period" @mouseleave="hovered = null">
        <div v-for="n in [0, 1, 2, 3]" :key="n" aria-hidden="true" class="guide" :style="{ bottom: height(step * n) }">
          <span>{{ n ? duration(step * n) : '0' }}</span>
        </div>
        <button
          v-for="(bar, i) of bars" :key="bar.key" type="button" class="column"
          :data-tracker-bar="bar.key" :aria-label="describe(bar)" :disabled="!bar.active"
          :tabindex="bar.key === tabStop ? 0 : -1"
          @mouseenter="hovered = bar.key" @focus="focused = bar.key" @blur="focused = null"
          @keydown.left.prevent="moveFocus($event, -1)" @keydown.right.prevent="moveFocus($event, 1)"
          @click="$emit('open', bar.unit, bar.start)"
        >
          <i v-if="bar.value" class="bar" :style="{ height: height(bar.value) }" />
          <span v-else-if="bar.active" class="zero">–</span>
          <span class="label" :class="{ minor: minorTick(i) }">{{ bar.label }}</span>
        </button>
      </div>
    </div>
  </section>
</template>

<script setup>
import { computed, ref, useId, watch } from 'vue'
import { IconChevronLeft } from '@tabler/icons-vue'
import { duration } from './trackerDuration.js'
import TrackerClockRows from './TrackerClockRows.vue'
import { activeTime, chartBars, clockDescription, clockPosition as position, hourLabel, weekdayAverages, workPattern } from './trackerPatterns.js'

const props = defineProps({
  report: { type: Object, required: true },
  period: { type: String, required: true },
  range: { type: Object, required: true },
  projectKey: { type: String, default: null },
})
defineEmits(['open', 'clear'])
const day = computed(() => props.period === 'day')
const pattern = computed(() => workPattern(props.report, props.projectKey))
const emptyTitle = computed(() => {
  if (props.projectKey !== null) return 'No work recorded for this project'
  return activeTime(props.report.totals) ? 'No work recorded' : 'No activity recorded'
})
// On a first day of recording, activity can still be awaiting classification.
// Keep those dates accessible without treating pending time as work.
const activityOnly = computed(() => props.projectKey === null && !pattern.value.count && activeTime(props.report.totals) > 0)
const viewGroup = useId()
const averages = defineModel('averages', { type: Boolean, default: false })
const canShowWeekdays = computed(() => ['month', 'year', 'all'].includes(props.period) && pattern.value.count > 0)
const showWeekdays = computed(() => canShowWeekdays.value && averages.value)
const clock = computed(() => props.period === 'week' || props.period === 'month')
const dayRanges = computed(() => props.report.days[0]?.clockRanges || [])
const clockTitle = computed(() => activityOnly.value ? 'Active hours' : 'Work hours')
const chartTitle = computed(() => {
  if (showWeekdays.value || clock.value) return clockTitle.value
  if (activityOnly.value) return 'Average per active day'
  return props.period === 'year' ? 'Monthly averages' : 'Yearly averages'
})
const hovered = ref(null)
const focused = ref(null)
watch([() => props.period, () => props.projectKey, showWeekdays], () => {
  hovered.value = focused.value = null
})
const weekdays = computed(() => weekdayAverages(pattern.value.days, props.report.heatmap))
const bars = computed(() => {
  const days = pattern.value.days
  return chartBars(activityOnly.value ? days.map(row => ({ ...row, seconds: row.active })) : days, props.period, props.range)
})
const dailyRows = computed(() => {
  // Retain every gap, but don't push the project list below a month of future dates.
  const now = Date.now()
  if (props.period !== 'month' || now < props.range.startMs || now >= props.range.endMs) return bars.value
  return bars.value.filter(row => row.start <= now)
})
const step = computed(() => {
  const peak = Math.max(...bars.value.map(bar => bar.value))
  const targetMinutes = peak / 60 / 3
  const rounded = [5, 10, 15, 30, 60, 120, 180, 240, 360, 480].find(n => n >= targetMinutes)
  return (rounded || Math.ceil(targetMinutes)) * 60
})
const last = computed(() => bars.value.findLast(bar => bar.active))
const tabStop = computed(() => focused.value || last.value?.key)
const highlight = computed(() => bars.value.find(bar => bar.key === (hovered.value ?? focused.value)) || last.value)

function height(seconds) {
  return `${100 * seconds / (step.value * 3)}%`
}
function minorTick(i) {
  if (props.period === 'year') return i % 2 !== 0
  return props.period === 'all' && i % Math.ceil(bars.value.length / 6) !== 0
}
function moveFocus(event, direction) {
  const nodes = [...event.currentTarget.parentElement.querySelectorAll('button:enabled')]
  nodes[nodes.indexOf(event.currentTarget) + direction]?.focus()
}
function workdays(count) {
  return `${count} ${count === 1 ? 'workday' : 'workdays'}`
}
function describe(bar) {
  if (!bar.active) return `${bar.title} · No activity recorded`
  if (activityOnly.value) return `${bar.title} · ${duration(bar.value)} active`
  if (!bar.count) return bar.pending && props.projectKey === null
    ? `${bar.title} · ${duration(bar.pending)} pending`
    : `${bar.title} · No work recorded`
  const detail = bar.unit === 'day' ? '' : ` average · ${workdays(bar.count)}`
  return `${bar.title} · ${duration(bar.value)}${detail}`
}
</script>

<style scoped>
section { font-size: 13px; font-variant-numeric: tabular-nums; }
.chart-head, .other-totals {
  display: flex;
  align-items: end;
  justify-content: space-between;
  flex-wrap: wrap;
  gap: 8px 18px;
}
.headline { margin-top: 20px; }
.average { font-size: clamp(32px, 6cqw, 46px); letter-spacing: -0.035em; font-weight: 600; line-height: 1.15; }
.other-totals { margin-top: 12px; justify-content: start; color: var(--color-ink-3); font-size: 12px; }
.other-totals div { display: flex; gap: 5px; }
.other-totals dd { color: var(--color-ink); }
.chart { margin-top: 26px; }
.chart-head { align-items: center; font-size: 12px; }
.view-switch { display: flex; border: 1px solid var(--color-rule); }
.view-switch label { position: relative; }
.view-switch label + label { border-left: 1px solid var(--color-rule); }
.view-switch input { position: absolute; inset: 0; width: 100%; height: 100%; opacity: 0; cursor: pointer; }
.view-switch span {
  display: block;
  padding: 4px 10px;
  color: var(--color-ink-2);
  white-space: nowrap;
}
.view-switch input:hover + span { color: var(--color-ink); background: var(--color-chrome-mid); }
.view-switch input:checked + span {
  color: var(--color-ink);
  background: var(--color-accent-soft);
  font-weight: 600;
}
.view-switch input:focus-visible + span { outline: 1px solid var(--color-accent); outline-offset: -1px; }
.plot {
  display: flex;
  position: relative;
  height: clamp(132px, 25cqw, 210px);
  margin: 20px 2px 34px 32px;
  padding: 0;
}
.day-clock { padding-bottom: 24px; }
.segment { position: absolute; background: var(--color-accent); pointer-events: none; }
.day-clock { margin-top: 20px; }
.strip { position: relative; margin-top: 10px; height: 24px; background: var(--color-chrome-high); }
.strip .segment { top: 0; height: 100%; min-width: 1px; }
.tick { position: absolute; height: 100%; border-left: 1px solid var(--color-rule); }
.tick span { position: absolute; top: calc(100% + 5px); transform: translateX(-50%); color: var(--color-ink-3); font-size: 11px; }
.tick:first-child span { transform: none; }
.tick:last-of-type span { transform: translateX(-100%); }
.guide { position: absolute; width: 100%; border-top: 1px solid var(--color-rule-light); pointer-events: none; }
.guide span { position: absolute; right: calc(100% + 8px); transform: translateY(-55%); font-size: 11px; color: var(--color-ink-3); }
.column { position: relative; display: flex; flex: 1; align-items: end; justify-content: center; height: 100%; min-width: 0; }
.column:enabled:hover, .column:focus-visible { background: var(--color-accent-soft); }
.bar { width: 64%; max-width: 44px; min-height: 1px; background: var(--color-accent); }
.label { position: absolute; top: calc(100% + 6px); font-size: 11px; color: var(--color-ink-3); }
.zero { font-size: 11px; color: var(--color-ink-3); }
button:focus-visible { outline: 1px solid var(--color-accent); outline-offset: 2px; }
@container tracker (max-width: 740px) {
  .all .minor { display: none; }
  .chart-head { gap: 6px 12px; }
  .chart-head > span { order: 1; width: 100%; }
}
@container tracker (max-width: 520px) {
  .year .minor { display: none; }
}
@container tracker (max-width: 355px) {
  .chart-head h3 { width: 100%; }
}
</style>
