<template>
  <section data-tracker-journal>
    <h3 class="pb-3 text-[14px] font-semibold">{{ day ? 'Day journal' : 'Sessions' }}</h3>
    <p v-if="!rows.length" class="py-2 text-ink-3">No sessions in this period.</p>
    <template v-for="(row, index) in rows" :key="row.startMs">
      <button
        v-if="!day && row.date !== rows[index - 1]?.date" type="button" class="date"
        @click="$emit('day', row.startMs)"
      >
        {{ row.date }} <IconChevronRight :size="13" />
      </button>
      <button
        type="button" class="session" :class="{ quiet: row.quiet, compact: !day }"
        :aria-expanded="session?.startMs === row.startMs"
        @click="$emit('select', session?.startMs === row.startMs ? null : row)"
      >
        <span class="time">{{ clock.format(row.startMs) }} – {{ clock.format(row.endMs) }}</span>
        <span v-if="day" class="min-w-0">
          <span class="block truncate font-medium">{{ row.name }}</span>
          <span v-if="row.appsLabel" class="block truncate text-[12px] text-ink-3">{{ row.appsLabel }}</span>
        </span>
        <span class="text-right font-medium">{{ duration(row.seconds) }}</span>
        <IconChevronDown v-if="session?.startMs === row.startMs" :size="14" />
        <IconChevronRight v-else :size="14" class="text-ink-3" />
      </button>
      <slot v-if="session?.startMs === row.startMs" />
    </template>
    <button v-if="!day && sessions.length > limit" class="date" type="button" @click="limit += 30">
      Show earlier sessions
    </button>
  </section>
</template>

<script setup>
import { computed, ref, watch } from 'vue'
import { IconChevronDown, IconChevronRight } from '@tabler/icons-vue'
import { duration } from './trackerDuration.js'

const props = defineProps({
  day: Boolean,
  sessions: { type: Array, required: true },
  session: Object,
  projectLabels: { type: Object, required: true },
  projectKey: { type: String, default: null },
  startMs: Number,
})
defineEmits(['select', 'day'])
const limit = ref(30)
watch(() => [props.projectKey, props.startMs], () => { limit.value = 30 })
const date = new Intl.DateTimeFormat(undefined, { dateStyle: 'full' })
const clock = new Intl.DateTimeFormat(undefined, { hour: '2-digit', minute: '2-digit' })
const labels = { AFK: 'Away', OFF: 'Not recorded', UNKNOWN: 'Pending' }
const rows = computed(() => {
  const list = props.day ? props.sessions : props.sessions.slice(-limit.value).reverse()
  return list.map(row => {
    const apps = [...(row.apps || [])]
    const activity = row.activity || 'Work'
    const name = activity === 'Work' && row.projectKey
      ? props.projectLabels[row.projectKey] || 'Work'
      : labels[activity] || activity
    return {
      ...row, activity, name,
      quiet: ['Break', 'AFK', 'OFF'].includes(activity),
      date: date.format(row.startMs),
      appsLabel: apps.slice(0, 3).join(', ') + (apps.length > 3 ? ` + ${apps.length - 3}` : ''),
    }
  })
})
</script>

<style scoped>
section { font-size: 13px; font-variant-numeric: tabular-nums; }
.date { display: flex; align-items: center; gap: 6px; padding-block: 12px; font-weight: 600; }
.date:hover { color: var(--color-accent); }
.session {
  display: grid;
  width: 100%;
  grid-template-columns: 134px minmax(0, 1fr) auto 14px;
  align-items: center;
  text-align: left;
  min-height: 46px;
  padding-block: 10px;
  gap: 4px 12px;
  border-top: 1px solid var(--color-rule-light);
}
.session.compact { grid-template-columns: minmax(0, 1fr) auto 14px; min-height: 36px; }
.compact .time { color: var(--color-ink-2); font-size: 13px; }
.session:hover { background: var(--color-chrome-mid); }
.session[aria-expanded=true] { background: var(--color-accent-soft); }
.time, .quiet { color: var(--color-ink-3); font-size: 12px; }
button:focus-visible { outline: 1px solid var(--color-accent); outline-offset: -1px; }
@container tracker (max-width: 470px) {
  .session { grid-template-columns: minmax(0, 1fr) auto 14px; }
  .session:not(.compact) .time { grid-column: 1 / -1; }
}
</style>
