<template>
  <div :data-graph-node="project.id" :data-board-card="board ? project.id : undefined"
    :data-project-entry="project.id" class="project-entry" :class="board ? 'project-card' : 'project-row'"
    role="group" :aria-label="project.title" :aria-busy="busy" tabindex="0"
    @click="$emit('open', project)" @keydown.enter.self.prevent="$emit('open', project)"
    @keydown.space.self.prevent="$emit('open', project)">
    <span class="project-title">{{ project.title }}</span>
    <span class="project-client" :title="clientLabel">{{ clientLabel || 'No client' }}</span>
    <GraphSelect class="project-status" :model-value="status" :options="projectStatusOptions(status)"
      variant="quiet" :aria-label="`Status: ${project.title}, ${projectStatusLabel(project)}`"
      :data-graph-control="`project-entry-status-${project.id}`" :disabled="busy"
      @click.stop @update:model-value="$emit('status', $event)" />
    <span class="project-summary" :title="project.summary">{{ project.summary || '—' }}</span>
    <button type="button" :data-graph-control="`project-entry-work-${project.id}`" class="project-work"
      :aria-label="`Open work for ${project.title}`" @click.stop="$emit('work', project)">Work</button>
  </div>
</template>

<script setup>
import { computed } from 'vue'
import { projectStatus, projectStatusLabel, projectStatusOptions } from '../../../shared/graphProjectStatus.js'
import GraphSelect from './GraphSelect.vue'

const props = defineProps({
  project: { type: Object, required: true },
  clients: { type: Array, default: () => [] },
  board: { type: Boolean, default: false },
  busy: { type: Boolean, default: false },
})
defineEmits(['open', 'status', 'work'])
const status = computed(() => projectStatus(props.project))
const clientLabel = computed(() => props.clients.map(client => client.title).join(', '))
</script>

<style scoped>
.project-entry { display: grid; align-items: center; gap: 10px; color: var(--color-ink); }
.project-entry:hover { background: var(--color-chrome-mid); }
.project-entry:focus-visible, .project-entry button:focus-visible { outline: 2px solid var(--color-accent); outline-offset: -2px; }
.project-title { min-width: 0; text-align: left; font-size: 12px; font-weight: 600; }
.project-title:hover, .project-work:hover { color: var(--color-accent); }
.project-client, .project-summary { min-width: 0; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; color: var(--color-ink-3); font-size: 11px; }
.project-status { min-width: 0; }
.project-work { font-size: 11px; color: var(--color-ink-3); padding: 4px; }
.project-row { grid-template-columns: minmax(160px, 1.3fr) minmax(100px, .8fr) 118px minmax(180px, 1.5fr) 44px; min-height: 34px; padding: 0 12px; border-bottom: 1px solid var(--color-rule-light); }
.project-row .project-title { overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
.project-card { grid-template-columns: minmax(0, 1fr) auto; grid-template-rows: 36px 18px 34px 24px; gap: 5px 8px; padding: 10px; border: 1px solid var(--color-rule-light); background: var(--color-chrome-high); cursor: grab; }
.project-card .project-title { grid-column: 1 / -1; align-self: start; display: -webkit-box; -webkit-line-clamp: 2; -webkit-box-orient: vertical; overflow: hidden; font-size: 13px; line-height: 18px; }
.project-card .project-client { grid-column: 1 / -1; }
.project-card .project-summary { grid-column: 1 / -1; grid-row: 3; align-self: start; display: -webkit-box; -webkit-line-clamp: 2; -webkit-box-orient: vertical; white-space: normal; line-height: 17px; }
.project-card .project-status { grid-column: 1; grid-row: 4; }
.project-card .project-work { grid-column: 2; grid-row: 4; }
</style>
