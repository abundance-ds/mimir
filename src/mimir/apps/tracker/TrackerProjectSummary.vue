<template>
  <section aria-label="Work by project" data-tracker-projects :class="{ day }">
    <div class="project-grid text-[11px] text-ink-3">
      <h3 class="text-[14px] font-semibold text-ink">Work by project</h3>
      <template v-if="!day">
        <span>Days</span>
        <span>Daily avg.</span>
      </template>
      <span>Total</span>
    </div>
    <button
      v-for="row in rows" :key="row.key" type="button" class="project-row project-grid"
      @click="$emit('project', row.key)"
    >
      <span class="wrap-anywhere font-medium">{{ row.name }}</span>
      <template v-if="!day">
        <span class="text-ink-3">{{ row.days || '—' }}</span>
        <span class="text-ink-2">{{ row.days ? duration(row.seconds / row.days) : '—' }}</span>
      </template>
      <strong class="font-semibold">{{ duration(row.seconds) }}</strong>
      <IconChevronRight :size="14" class="text-ink-3" />
    </button>
    <p v-if="!rows.length" class="py-4 text-[12px] text-ink-3">No project time recorded.</p>
  </section>
</template>

<script setup>
import { computed } from 'vue'
import { IconChevronRight } from '@tabler/icons-vue'
import { duration } from './trackerDuration.js'

const props = defineProps({ report: { type: Object, required: true }, day: Boolean })
defineEmits(['project'])
const rows = computed(() => (props.report.projects || [])
  .filter(project => project.seconds > 0)
  .map(project => ({
    ...project,
    days: Object.keys(project.dailySeconds || {}).length,
  })))
</script>

<style scoped>
.project-grid {
  width: 100%;
  display: grid;
  align-items: center;
  grid-template-columns: minmax(0, 1fr) 32px 64px 80px 14px;
  text-align: right;
  font-variant-numeric: tabular-nums;
  gap: clamp(8px, 2cqw, 18px);
}
.project-grid > :first-child { text-align: left; }
.day .project-grid { grid-template-columns: minmax(0, 1fr) 72px 14px; }
.project-grid:first-child { height: 28px; margin-bottom: 5px; }
.project-row { min-height: 44px; padding-block: 6px; border-top: 1px solid var(--color-rule-light); font-size: 13px; }
.project-row:hover { background: var(--color-chrome-mid); }
.project-row:focus-visible { outline: 1px solid var(--color-accent); outline-offset: -1px; }
@container tracker (max-width: 460px) {
  .project-grid { grid-template-columns: minmax(0, 1fr) 28px 56px 74px 12px; gap: 6px; }
  .project-row { font-size: 12px; }
}
</style>
