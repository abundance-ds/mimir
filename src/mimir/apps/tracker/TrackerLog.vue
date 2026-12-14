<template>
  <section data-tracker-log class="text-[12px]">
    <header class="my-2 flex h-7 items-center justify-between gap-2">
      <span class="truncate font-medium">Recorded activities</span>
      <div class="flex h-7 min-w-0 items-center gap-2 border border-rule bg-surface px-2 focus-within:border-accent">
        <IconSearch :size="13" class="shrink-0 text-ink-3" />
        <input
          :value="search" data-tracker-log-search type="search"
          placeholder="App, title or category" aria-label="Search recorded activities"
          class="h-full min-w-0 bg-transparent outline-none"
          autocorrect="off" autocapitalize="off" autocomplete="off" writingsuggestions="false" spellcheck="false"
          @input="$emit('search', $event.target.value)"
        >
      </div>
    </header>
    <aside v-if="selectedBlock" ref="inspector" tabindex="-1" data-tracker-block-inspector class="relative bg-accent-soft p-3 pr-9">
      <button type="button" class="absolute top-2 right-2 p-1" aria-label="Close activity" @click="$emit('select', null)">
        <IconX :size="14" />
      </button>
      <strong>{{ selectedBlock.appName || systemLabel(selectedBlock) }}</strong>
      <p class="wrap-anywhere text-ink-2">{{ evidence(selectedBlock) }}</p>
      <p class="text-ink-3">{{ stamp.format(selectedBlock.startMs) }} – {{ stamp.format(selectedBlock.endMs) }} · {{ duration(selectedBlock.durationSeconds) }}</p>
      <div v-if="editable(selectedBlock)" class="mt-3 flex flex-wrap items-center gap-2" :inert="correcting">
        <div class="w-36"><TrackerCategorySelect
          :model-value="category(selectedBlock)" :options="categories" aria-label="Correct activity category"
          @update:model-value="$emit('correct', { block: selectedBlock, activity: $event })"
        /></div>
        <template v-if="Object.keys(projectLabels).length > 1">
          <span>Project</span>
          <div class="w-48"><TrackerCategorySelect
            :model-value="selectedBlock.projectKey || ''" :labels="projectLabels" :options="Object.keys(projectLabels)"
            aria-label="Assign activity to project" @update:model-value="$emit('assign', [selectedBlock.id], $event, recurring)"
          /></div>
          <label v-if="selectedBlock.canMatchProject"><input v-model="recurring" type="checkbox"> Apply to matching past and future activities</label>
        </template>
      </div>
    </aside>
    <article v-for="block in page.blocks" :key="block.id" :data-tracker-block="block.id" class="activity">
      <button type="button" class="entry" :aria-expanded="selectedBlock?.id === block.id" @click="$emit('select', block)">
        <span class="text-ink-3">
          <span class="block">{{ clock.format(block.startMs) }}</span>
          <span class="block text-ink-2">{{ duration(block.durationSeconds) }}</span>
        </span>
        <span class="min-w-0">
          <span class="block truncate font-medium">{{ block.appName || systemLabel(block) }}</span>
          <span v-if="block.projectKey" class="block truncate text-ink-2">
            {{ projectLabels[block.projectKey] }}<span v-if="block.projectSource === 'inferred'"> · inferred</span>
          </span>
          <span class="block truncate text-ink-3">{{ evidence(block) }}</span>
          <span v-if="block.windowTitle && block.durationSeconds >= 1800" class="block text-ink-3">One saved title · page changes within this interval are not verified</span>
        </span>
      </button>
      <div v-if="editable(block)" :inert="correcting">
        <TrackerCategorySelect
          :model-value="category(block)" :options="categories" :aria-label="`Category for ${block.appName || 'activity'}`"
          @update:model-value="$emit('correct', { block, activity: $event })"
        />
      </div>
      <span v-else class="text-ink-3">{{ systemLabel(block) }}</span>
    </article>
    <p v-if="!page.blocks.length" class="py-4 text-ink-3">No matching activities.</p>
    <footer v-if="page.total > page.limit" class="flex flex-wrap items-center gap-3 border-t border-rule-light py-3">
      <span class="mr-auto text-ink-3">{{ page.offset + 1 }}–{{ Math.min(page.total, page.offset + page.blocks.length) }} of {{ page.total }}</span>
      <button type="button" :disabled="page.offset === 0" @click="$emit('page', Math.max(0, page.offset - page.limit))">Previous</button>
      <button type="button" :disabled="page.offset + page.limit >= page.total" @click="$emit('page', page.offset + page.limit)">Next</button>
    </footer>
  </section>
</template>

<script setup>
import { nextTick, ref, watch } from 'vue'
import { IconSearch, IconX } from '@tabler/icons-vue'
import TrackerCategorySelect from './TrackerCategorySelect.vue'
import { duration } from './trackerDuration.js'

const props = defineProps({
  page: { type: Object, default: () => ({ blocks: [], total: 0, offset: 0, limit: 100 }) },
  projectLabels: { type: Object, default: () => ({}) },
  selectedBlock: Object,
  search: { type: String, default: '' },
  correcting: { type: Boolean, default: false },
})
defineEmits(['select', 'search', 'page', 'correct', 'assign'])
const inspector = ref(null)
const recurring = ref(false)
watch(() => props.selectedBlock?.id, async () => {
  recurring.value = false
  await nextTick()
  inspector.value?.focus()
})
const categories = ['Work', 'Leisure', 'Other']
const clock = new Intl.DateTimeFormat(undefined, { month: 'short', day: 'numeric', hour: '2-digit', minute: '2-digit' })
const stamp = new Intl.DateTimeFormat(undefined, { dateStyle: 'medium', timeStyle: 'medium' })

function editable(block) {
  return !['AFK', 'OFF', 'Break'].includes(block.activity)
}
function category(block) {
  return block.activity === 'UNKNOWN' ? 'Pending' : block.activity
}
function evidence(block) {
  return [block.domain, block.subcategory, block.windowTitle].filter(Boolean).join(' · ')
}
function systemLabel(block) {
  if (block.activity === 'AFK') return 'Away'
  if (block.activity === 'OFF') return ({
    'sampling-gap': 'No samples · duration unverified',
    'foreground-unavailable': 'Foreground unavailable',
  })[block.offReason] || block.offReason || 'Not recorded'
  return block.activity === 'Break' ? 'Break' : 'Unknown application'
}
</script>

<style scoped>
.activity, .entry { display: grid; align-items: center; gap: 12px; }
.activity { border-top: 1px solid var(--color-rule-light); grid-template-columns: minmax(0, 1fr) 108px; padding-block: 8px; }
.entry { grid-template-columns: 110px minmax(0, 1fr); text-align: left; font-variant-numeric: tabular-nums; }
.entry:hover { background: var(--color-chrome-mid); }
button:focus-visible { outline: 1px solid var(--color-accent); outline-offset: -1px; }
footer button:disabled { opacity: 0.45; }
@container tracker (max-width: 530px) {
  .entry { grid-template-columns: minmax(0, 1fr); gap: 4px; }
  .entry > :first-child { display: flex; flex-wrap: wrap; gap: 1px 8px; font-size: 11px; }
  .activity { grid-template-columns: minmax(0, 1fr) 92px; gap: 6px; }
}
</style>
