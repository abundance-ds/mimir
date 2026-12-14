<template>
  <div class="clock-rows">
    <section v-if="averages.length" data-tracker-weekdays aria-label="Weekday averages">
      <p class="key">Bar height shows average minutes worked in each hour.</p>
      <div class="line axis" aria-hidden="true">
        <span>Weekday</span>
        <div class="ticks"><span v-for="hour in ticks" :key="hour">{{ hourLabel(hour) }}</span></div>
        <span>Average</span>
      </div>
      <ul>
        <li v-for="(row, weekday) in averages" :key="weekday" class="line average-row" :aria-label="summary(row)">
          <span class="name">{{ row.short }} <small v-if="row.count">{{ row.count }}{{ row.count === 1 ? ' day' : ' days' }}</small></span>
          <span class="track">
            <span class="profile" aria-hidden="true">
              <i v-for="(seconds, hour) in row.hours" :key="hour" :style="level(seconds)"
                :title="`${hourLabel(hour)}–${hourLabel(hour + 1)} · ${duration(seconds)} on average`" />
            </span>
          </span>
          <span class="value">{{ row.count ? duration(row.value) : '—' }}</span>
        </li>
      </ul>
    </section>

    <section v-if="days.length" :data-tracker-clock="period" :aria-label="title">
      <p v-if="averages.length" class="key legend">
        <span><i class="actual-key" />Recorded work</span>
        <span><i class="average-key" />Weekday average</span>
      </p>
      <div class="line axis" aria-hidden="true">
        <span>Day</span>
        <div class="ticks"><span v-for="hour in ticks" :key="hour" class="guide">{{ hourLabel(hour) }}</span></div>
        <span>Total</span>
      </div>
      <button
        v-for="row in days" :key="row.key" type="button" class="line day-row"
        :class="{ monday: row.weekday === 0, overlay: averages.length && row.value }"
        :data-tracker-bar="row.key" :disabled="!row.active" :aria-label="`${row.title} · ${total(row)}`"
        :aria-description="row.clockRanges?.length ? clockDescription(row.clockRanges, title) : undefined"
        :tabindex="row.key === tabStop ? 0 : -1"
        @focus="focused = row.key" @blur="focused = null"
        @keydown.up.prevent="moveFocus($event, -1)" @keydown.down.prevent="moveFocus($event, 1)"
        @click="$emit('day', row.start)"
      >
        <span>{{ row.label }}</span>
        <span class="track" aria-hidden="true">
          <span v-if="averages.length && row.value" class="profile">
            <i v-for="(seconds, hour) in averages[row.weekday].hours" :key="hour" :style="level(seconds)" />
          </span>
          <i v-for="([start, end], index) in row.clockRanges" :key="index" class="segment"
            :style="{ left: clockPosition(start), width: clockPosition(end - start) }" />
        </span>
        <span class="value">{{ total(row) }}</span>
      </button>
    </section>
  </div>
</template>

<script setup>
import { computed, ref } from 'vue'
import { clockDescription, clockPosition, hourLabel } from './trackerPatterns.js'
import { duration } from './trackerDuration.js'

const props = defineProps({
  period: { type: String, required: true },
  title: { type: String, required: true },
  days: { type: Array, required: true },
  averages: { type: Array, required: true },
})
defineEmits(['day'])
const ticks = [0, 6, 12, 18, 24]
const focused = ref(null)
const tabStop = computed(() => focused.value || props.days.findLast(row => row.active)?.key)

function total(row) {
  if (row.value) return duration(row.value)
  if (row.pending) return 'Pending'
  return row.active ? '0h' : '—'
}
function level(seconds) {
  // The repeated hour at the end of daylight saving can exceed 60 minutes.
  return { height: `${Math.min(100, seconds / 36)}%` }
}
function summary(row) {
  if (!row.count) return `${row.label}: no work recorded`
  const hours = row.hours.flatMap((seconds, hour) => seconds ? [`${hourLabel(hour)}: ${duration(seconds)}`] : [])
  return `${row.label}: ${duration(row.value)} average over ${row.count} workdays. ${hours.join(', ')}`
}
function moveFocus(event, direction) {
  const nodes = [...event.currentTarget.parentElement.querySelectorAll('button:enabled')]
  nodes[nodes.indexOf(event.currentTarget) + direction]?.focus()
}
</script>

<style scoped>
.clock-rows { margin-top: 8px; font-size: 12px; font-variant-numeric: tabular-nums; }
.line {
  width: 100%;
  display: grid;
  grid-template-columns: 90px minmax(0, 1fr) 64px;
  align-items: center;
  gap: 12px;
  text-align: left;
  min-height: 26px;
}
.line > :last-child { text-align: right; }
.axis {
  position: sticky;
  top: 0;
  z-index: 1;
  background: var(--color-surface);
  color: var(--color-ink-3);
  border-bottom: 1px solid var(--color-rule);
  height: 30px;
  font-size: 11px;
  margin-bottom: 4px;
}
.ticks { position: relative; display: grid; grid-template-columns: repeat(4, 1fr); align-items: center; }
.ticks span { justify-self: start; transform: translateX(-50%); }
.ticks span:first-child { transform: none; }
.ticks span:last-child { position: absolute; right: 0; transform: none; }
.name { display: flex; align-items: baseline; gap: 6px; }
.name small { font-size: 11px; color: var(--color-ink-3); }
.value { font-weight: 500; }
.average-row, [data-tracker-clock=week] .day-row { min-height: 32px; }
.day-row:disabled { color: var(--color-ink-3); }
.day-row:enabled:hover { background: var(--color-chrome-mid); }
.day-row:focus-visible { outline: 1px solid var(--color-accent); outline-offset: -1px; }
[data-tracker-clock=month] .day-row + .monday { border-top: 1px solid var(--color-rule-light); margin-top: 5px; padding-top: 5px; }
.track {
  height: 18px;
  isolation: isolate;
  position: relative;
  background: var(--color-chrome-high);
  border-inline: 1px solid var(--color-rule-light);
}
.track::before, .track::after { content: ''; position: absolute; inset-block: 0; pointer-events: none; }
.track::before { left: 25%; right: 25%; border-inline: 1px solid var(--color-rule); }
.track::after { left: 50%; border-left: 1px solid var(--color-rule); }
.profile { position: absolute; inset: 0; display: flex; align-items: end; }
.profile i { width: calc(100% / 24); background: var(--color-ink-3); }
.average-row .track { height: 22px; }
.overlay .profile { opacity: 0.5; }
.segment { position: absolute; top: 3px; bottom: 3px; min-width: 1px; background: var(--color-accent); }
.overlay .segment { top: auto; height: 6px; bottom: 0; }
.track > * { z-index: 1; }
.key { margin: 12px 0 4px; color: var(--color-ink-3); font-size: 11px; }
.legend { display: flex; flex-wrap: wrap; gap: 12px; margin-top: 20px; }
.legend span { display: flex; gap: 5px; align-items: center; }
.actual-key, .average-key { width: 14px; height: 6px; background: var(--color-accent); }
.average-key { height: 12px; background: var(--color-ink-3); opacity: 0.5; }
@container tracker (max-width: 485px) {
  .line { grid-template-columns: 58px minmax(0, 1fr) 54px; gap: 7px; font-size: 11px; }
  .axis { font-size: 10px; }
  .name { flex-direction: column; gap: 0; }
  .name small { font-size: 10px; }
}
</style>
