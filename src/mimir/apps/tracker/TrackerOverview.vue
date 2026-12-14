<template>
  <section data-tracker-overview>
    <header class="mb-1.5 flex h-7 items-center justify-between gap-3">
      <h3 class="text-[14px] font-semibold">Activity</h3>
      <span class="text-[12px] text-ink-2">{{ duration(active) }} active</span>
    </header>
    <dl class="border-t border-rule-light pt-1.5">
      <div v-for="row in categories" :key="row.name" class="flex items-baseline gap-2 py-1">
        <dt>{{ row.name }}</dt>
        <dd v-if="row.share != null" class="text-[11px] text-ink-3">{{ row.share }}%</dd>
        <dd class="ml-auto font-medium">{{ duration(row.seconds) }}</dd>
      </div>
    </dl>
    <details v-for="list in lists" :key="list.label">
      <summary>{{ list.label }}</summary>
      <dl>
        <div v-for="item in list.items" :key="item.key" class="flex justify-between gap-3 py-1.5">
          <dt class="min-w-0 wrap-anywhere">{{ item.label }}</dt>
          <dd class="shrink-0">{{ duration(item.seconds) }}</dd>
        </div>
      </dl>
    </details>
  </section>
</template>

<script setup>
import { computed } from 'vue'
import { activeTime } from './trackerPatterns.js'
import { duration } from './trackerDuration.js'

const props = defineProps({ report: { type: Object, required: true } })
const active = computed(() => activeTime(props.report.totals))
const labels = { Work: 'Work', Leisure: 'Leisure', Other: 'Other', UNKNOWN: 'Pending', Break: 'Break', AFK: 'Away', OFF: 'Not recorded' }
const categories = computed(() => Object.entries(labels).flatMap(([key, name]) => {
  const seconds = props.report.totals[key]
  if (!seconds) return []
  const share = ['Break', 'AFK', 'OFF'].includes(key) ? null : Math.round(100 * seconds / active.value)
  return [{ name, seconds, share }]
}))
const lists = computed(() => [
  { label: 'Applications', items: props.report.topApps },
  { label: 'Activity types', items: props.report.subcategories },
].filter(list => list.items?.length))
</script>

<style scoped>
section { font-size: 13px; font-variant-numeric: tabular-nums; }
details { border-top: 1px solid var(--color-rule-light); }
details:first-of-type { margin-top: 10px; }
details dl { color: var(--color-ink-2); padding-bottom: 10px; }
summary { padding: 10px 0; cursor: pointer; font-weight: 500; }
summary:hover { color: var(--color-accent); }
summary:focus-visible { outline: 1px solid var(--color-accent); }
</style>
