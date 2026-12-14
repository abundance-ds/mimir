<template>
  <div class="clock-rows">
    <section v-if="averages.length" data-tracker-weekdays aria-label="Weekday averages">
      <div class="key heat-key">
        <span data-tracker-hour-detail>{{ hourDetail }}</span>
        <span class="scale" aria-label="Average work per hour, from zero to 60 minutes">
          0 <i v-for="n in 5" :key="n" class="heat" :data-level="n - 1" /> 60 min
        </span>
      </div>
      <div class="line axis" aria-hidden="true">
        <span>Weekday</span>
        <div class="ticks"><span v-for="hour in ticks" :key="hour">{{ hourLabel(hour) }}</span></div>
        <div class="profile hour-labels"><span v-for="n in 24" :key="n">{{ String(n - 1).padStart(2, '0') }}</span></div>
        <span>Average</span>
      </div>
      <ul @mouseleave="hoveredHour = null" @keydown="moveHour">
        <li v-for="(row, weekday) in averages" :key="weekday" class="line average-row">
          <span class="name">{{ row.short }} <small v-if="row.count">{{ row.count }}{{ row.count === 1 ? ' day' : ' days' }}</small></span>
          <span class="profile" :aria-hidden="!row.count">
            <button
              v-for="(seconds, hour) in row.hours" :key="hour" type="button" class="heat"
              :data-level="row.count ? level(seconds) : 'empty'" :data-hour="hour" :data-weekday="weekday"
              :tabindex="(focusedHour ?? firstHour) === weekday * 24 + hour ? 0 : -1"
              :aria-label="hourText(row, hour)" :disabled="!row.count"
              @mouseenter="hoveredHour = weekday * 24 + hour"
              @focus="focusedHour = weekday * 24 + hour; hoveredHour = null" @blur="focusedHour = null"
              @click="$event.currentTarget.focus()"
            />
          </span>
          <span class="value">
            <template v-if="row.count"><span class="sr-only">Average per workday: </span>{{ duration(row.value) }}</template>
            <template v-else><span class="sr-only">No work recorded</span><span aria-hidden="true">—</span></template>
          </span>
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
            <i v-for="(seconds, hour) in averages[row.weekday].hours" :key="hour" class="heat" :data-level="level(seconds)" />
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
// Use a fixed scale across scopes, not a fraction of the busiest hour.
// A repeated clock hour can exceed 60 minutes; cap only the shade.
function level(seconds) {
  return Math.min(4, Math.ceil(seconds / 900))
}
const hoveredHour = ref(null)
const focusedHour = ref(null)
const firstHour = computed(() => props.averages.flatMap(row => row.hours).findIndex(seconds => seconds > 0))
const hourDetail = computed(() => {
  const index = hoveredHour.value ?? focusedHour.value
  if (index == null) return 'Average work per hour'
  return hourText(props.averages[Math.floor(index / 24)], index % 24)
})
function hourText(row, hour) {
  if (!row.count) return `${row.short} · No work recorded`
  const seconds = row.hours[hour]
  const minutes = seconds > 0 && seconds < 60 ? '<1' : Math.round(seconds / 60)
  return `${row.short} ${hourLabel(hour)}–${hourLabel(hour + 1)} · ${minutes} min`
}
function moveHour(event) {
  const { hour, weekday } = event.target.dataset
  if (hour == null || event.altKey || event.ctrlKey || event.metaKey) return
  let x = Number(hour)
  let y = Number(weekday)
  if (event.key === 'ArrowLeft') x--
  else if (event.key === 'ArrowRight') x++
  else if (event.key === 'Home') x = 0
  else if (event.key === 'End') x = 23
  else if (event.key === 'ArrowUp' || event.key === 'ArrowDown') {
    const step = event.key === 'ArrowUp' ? -1 : 1
    do { y += step } while (props.averages[y]?.count === 0)
  } else return
  event.preventDefault()
  event.currentTarget.querySelector(`[data-weekday="${y}"][data-hour="${x}"]`)?.focus()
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
.profile { display: grid; grid-template-columns: repeat(24, minmax(0, 1fr)); gap: 2px; height: 22px; }
.hour-labels { display: none; text-align: center; align-items: center; }
@container tracker (min-width: 790px) {
  [data-tracker-weekdays] .ticks { display: none; }
  .hour-labels { display: grid; }
}
.heat { min-width: 0; background: color-mix(in srgb, var(--color-add) var(--strength), var(--color-surface)); }
.heat[data-level="empty"] { background: transparent; border: 1px solid var(--color-rule-light); }
.heat[data-level="0"] { background: color-mix(in srgb, var(--color-ink) 7%, var(--color-surface)); }
.heat[data-level="1"] { --strength: 28%; }
.heat[data-level="2"] { --strength: 52%; }
.heat[data-level="3"] { --strength: 76%; }
.heat[data-level="4"] { --strength: 100%; }
button.heat:enabled:hover, button.heat:focus-visible { outline: 1px solid var(--color-ink); outline-offset: -1px; }
.overlay .profile { position: absolute; inset: 0 0 auto; height: 10px; gap: 1px; }
.overlay .heat[data-level="0"] { background: transparent; }
.segment { position: absolute; top: 3px; bottom: 3px; min-width: 1px; background: var(--color-accent); }
.overlay .segment { top: auto; height: 6px; bottom: 0; }
.track > * { z-index: 1; }
.key { margin: 12px 0 4px; color: var(--color-ink-3); font-size: 11px; }
.heat-key, .scale { display: flex; align-items: center; }
.heat-key { justify-content: space-between; gap: 8px; }
.scale { gap: 2px; white-space: nowrap; }
.scale i { width: 11px; height: 11px; }
.scale i:first-child { margin-left: 3px; }
.scale i:last-child { margin-right: 3px; }
.legend { display: flex; flex-wrap: wrap; gap: 12px; margin-top: 20px; }
.legend span { display: flex; gap: 5px; align-items: center; }
.actual-key, .average-key { width: 14px; height: 6px; background: var(--color-accent); }
.average-key { height: 10px; background: var(--color-add); }
@container tracker (max-width: 485px) {
  .line { grid-template-columns: 58px minmax(0, 1fr) 54px; gap: 7px; font-size: 11px; }
  .axis { font-size: 10px; }
  .profile { gap: 1px; }
  .scale i { width: 8px; height: 10px; }
  .name { flex-direction: column; gap: 0; }
  .name small { font-size: 10px; }
}
</style>
