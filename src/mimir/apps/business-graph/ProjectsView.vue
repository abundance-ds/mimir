<template>
  <section class="projects-view" data-projects-view @keydown="onKeydown">
    <div class="projects-toolbar pane-subbar" data-projects-toolbar>
      <div class="projects-toggle" role="group" aria-label="Projects view">
        <button v-for="view in ['board', 'list']" :key="view" type="button"
          :data-graph-control="`projects-view-${view}`" :aria-pressed="graph.view === view"
          @click="graph.setView(view)">{{ view === 'board' ? 'Board' : 'List' }}</button>
      </div>
      <GraphSelect v-model="graph.projectFilters.category" :options="categoryFilters" variant="quiet"
        data-graph-control="projects-category-filter" aria-label="Filter projects by category"
        :class="{ 'projects-filter-active': graph.projectFilters.category !== '*' }" />
      <GraphSelect v-model="graph.projectFilters.type" :options="typeFilters" variant="quiet"
        data-graph-control="projects-type-filter" aria-label="Filter projects by type"
        :class="{ 'projects-filter-active': graph.projectFilters.type !== '*' }" />
      <GraphSelect :model-value="graph.projectFilters.status" :options="statusFilters" variant="quiet"
        data-graph-control="projects-status-filter" aria-label="Filter projects by status"
        :class="{ 'projects-filter-active': graph.projectFilters.status !== '*' }"
        @update:model-value="setStatusFilter" />
      <GraphSelect v-model="graph.projectFilters.client" :options="clientFilters" variant="quiet" searchable
        data-graph-control="projects-client-filter" aria-label="Filter projects by client" search-placeholder="Find a client"
        :class="{ 'projects-filter-active': graph.projectFilters.client }" />
      <GraphCheckbox :model-value="graph.projectFilters.showClosed" data-graph-control="projects-show-closed"
        @update:model-value="setShowClosed">Show closed</GraphCheckbox>
      <button v-if="hasFilters" type="button"
        data-graph-control="projects-clear-filters" @click="clearFilters">Clear filters</button>
    </div>
    <p v-if="error" class="projects-message projects-error" role="alert">{{ error }}</p>
    <p class="sr-only" role="status">{{ feedback }}</p>
    <div v-if="graph.view === 'board'" ref="board" class="projects-board" data-projects-board>
      <section v-for="column in columns" :key="column.id" :data-board-column="column.id || '__none__'"
        class="projects-column" :class="{ 'projects-drop-target': dropTarget?.columnId === (column.id || '__none__') }"
        :aria-label="column.label">
        <header class="projects-column-heading"><h2>{{ column.label }}</h2>
          <button type="button" :data-graph-control="`projects-add-${column.id || 'none'}`"
            :aria-label="`New project: ${column.label}`" @click="$emit('create', column.id)"><IconPlus :size="14" /></button>
        </header>
        <div class="projects-column-body" data-board-column-body>
          <ProjectEntry v-for="project in column.items" :key="project.id" :project="project" board
            :clients="clients(project)" :busy="pending.has(project.id)"
            :class="{ 'projects-dragged': draggedId === project.id }"
            @pointerdown="onPointerDown($event, project.id)" @click.capture="guardDragClick"
            @open="$emit('open', $event)" @work="openWork" @status="saveStatus(project, $event)" />
          <p v-if="!column.items.length" class="projects-column-empty">No projects</p>
        </div>
      </section>
    </div>
    <div v-else ref="list" class="projects-list" data-projects-list>
      <div class="projects-list-content">
        <div class="projects-list-heading"><span>Project</span><span>Category / type</span><span>Client</span><span>Status</span><span>Summary</span><span /></div>
        <ProjectEntry v-for="project in rows" :key="project.id" :project="project"
          :clients="clients(project)" :busy="pending.has(project.id)"
          @open="$emit('open', $event)" @work="openWork" @status="saveStatus(project, $event)" />
      </div>
      <div v-if="!rows.length" class="projects-empty">
        <p>No projects match this view.</p><p>Clear search or filters, show closed projects, or create a project.</p>
        <button type="button" data-graph-control="projects-empty-create" @click="$emit('create', '')">New project</button>
      </div>
    </div>
  </section>
</template>

<script setup>
import { computed, ref } from 'vue'
import { IconPlus } from '@tabler/icons-vue'
import { useBusinessGraphStore } from '../../../stores/businessGraph.js'
import { projectClients } from '../../../stores/businessGraphProjects.js'
import {
  PROJECT_CATEGORIES, PROJECT_STATUSES, PROJECT_TYPES,
  projectStatus, projectStatusGroup, projectStatusPatch,
} from '../../../shared/graphProjectFields.js'
import { graphErrorMessage } from './graphErrors.js'
import { useBoardDrag } from './useBoardDrag.js'
import GraphSelect from './GraphSelect.vue'
import GraphCheckbox from './GraphCheckbox.vue'
import ProjectEntry from './ProjectEntry.vue'

defineEmits(['open', 'create'])
const graph = useBusinessGraphStore()
const board = ref(null), list = ref(null), pending = ref(new Set()), error = ref(''), feedback = ref('')
const rows = computed(() => graph.visibleNodes)
const clients = project => projectClients(project, graph.projectCompanies)
const categoryFilters = [{ id: '*', label: 'All categories' }, { id: '', label: 'No category' }, ...PROJECT_CATEGORIES.slice(1)]
const typeFilters = [{ id: '*', label: 'All types' }, { id: '', label: 'No type' }, ...PROJECT_TYPES.slice(1)]
const statusFilters = [{ id: '*', label: 'All statuses' }, ...PROJECT_STATUSES]
const clientFilters = computed(() => {
  const clientsById = new Map(graph.projects.flatMap(clients).map(client => [client.id, client]))
  const selected = graph.projectFilters.client
  if (selected && selected !== '__none__' && !clientsById.has(selected)) clientsById.set(selected, { id: selected, title: 'Unavailable client' })
  return [{ id: '', label: 'All clients' }, ...[...clientsById.values()]
    .sort((a, b) => a.title.localeCompare(b.title)).map(client => ({ id: client.id, label: client.title })),
  { id: '__none__', label: 'No client' }]
})
const columns = computed(() => PROJECT_STATUSES.filter(status =>
  (graph.projectFilters.showClosed || !['done', 'cancelled'].includes(status.id))
  && (graph.projectFilters.status === '*' || graph.projectFilters.status === status.id))
  .map(status => ({ ...status, items: rows.value.filter(project => projectStatusGroup(project) === status.id) })))

function setStatusFilter(status) {
  graph.projectFilters.status = status
  if (['done', 'cancelled'].includes(status)) graph.projectFilters.showClosed = true
}
function setShowClosed(value) {
  graph.projectFilters.showClosed = value
  if (!value && ['done', 'cancelled'].includes(graph.projectFilters.status)) graph.projectFilters.status = '*'
}
const hasFilters = computed(() => {
  const { category, type, status, client } = graph.projectFilters
  return category !== '*' || type !== '*' || status !== '*' || Boolean(client)
})
function clearFilters() {
  Object.assign(graph.projectFilters, { category: '*', type: '*', status: '*', client: '' })
}
function openWork(project) { graph.requestedProjectWork = project }

async function saveStatus(project, value) {
  if (pending.value.has(project.id) || value === projectStatus(project)) return
  const workspace = graph.projectRoot
  pending.value.add(project.id)
  error.value = ''
  try {
    if (!project.sourceRevision || !project.sourcePath) throw new Error('Refresh the graph before changing this project.')
    await graph.update({ id: project.id, expectedRevision: project.sourceRevision,
      expectedSourcePath: project.sourcePath, ...projectStatusPatch(value) })
    if (workspace === graph.projectRoot) feedback.value = `${project.title}: ${PROJECT_STATUSES.find(status => status.id === value)?.label || 'None'}`
  } catch (cause) {
    if (workspace === graph.projectRoot) error.value = `Could not change ${project.title}. ${graphErrorMessage(cause)}`
  } finally { pending.value.delete(project.id) }
}

const { draggedId, dropTarget, suppressClick, onPointerDown } = useBoardDrag({
  boardRef: board,
  canDrag: id => !pending.value.has(id),
  onDrop: (id, target) => {
    const project = rows.value.find(item => item.id === id)
    if (project) void saveStatus(project, target.columnId === '__none__' ? '' : target.columnId)
  },
})
function guardDragClick(event) {
  if (!suppressClick.value) return
  event.preventDefault()
  event.stopPropagation()
}
function elements() { return [...((board.value || list.value)?.querySelectorAll('[data-project-entry]') || [])] }
function onKeydown(event) {
  if (event.isComposing || event.metaKey || event.ctrlKey || event.altKey || !event.target?.hasAttribute('data-project-entry')) return
  const items = elements(), index = items.indexOf(event.target)
  let target
  if (event.key === 'Home') target = items[0]
  else if (event.key === 'End') target = items.at(-1)
  else if (event.key === 'ArrowDown') target = items[index + 1]
  else if (event.key === 'ArrowUp') target = items[index - 1]
  else return
  event.preventDefault()
  event.stopPropagation()
  target?.focus()
}
defineExpose({
  focusEdge(edge) { const items = elements(); const item = edge === 'last' ? items.at(-1) : items[0]; item?.focus(); return Boolean(item) },
  focusNode(id) { const item = elements().find(item => item.dataset.projectEntry === id); item?.focus(); return Boolean(item) },
})
</script>

<style scoped>
.projects-view { display: flex; min-height: 0; min-width: 0; flex: 1; flex-direction: column; }
.projects-toolbar { display: flex; align-items: center; gap: 6px; overflow-x: auto; scrollbar-width: thin; }
.projects-toolbar > * { flex-shrink: 0; }
.projects-toolbar > :deep(.graph-select-trigger) { width: 124px; min-height: 22px; height: 22px; font-size: 11px; }
.projects-toolbar > :deep(.graph-checkbox-control) { min-height: 22px; font-size: 10px; gap: 5px; }
.projects-filter-active { background: var(--color-accent-soft); }
.projects-toggle { display: flex; align-items: center; }
.projects-toolbar button { padding: 3px 6px; color: var(--color-ink-3); font-size: 11px; white-space: nowrap; }
.projects-toggle [aria-pressed='true'] { color: var(--color-ink); font-weight: 700; }
.projects-toolbar button:hover { background: var(--color-chrome-mid); }
.projects-view button:focus-visible { outline: 2px solid var(--color-accent); outline-offset: -2px; }
.projects-board { display: flex; flex: 1; min-height: 0; overflow-x: auto; gap: 8px; padding: 12px; background: var(--color-chrome); }
.projects-column { display: flex; min-height: 0; flex: 0 0 246px; flex-direction: column; border: 1px solid var(--color-rule-light); }
.projects-column-heading { display: flex; align-items: center; justify-content: space-between; min-height: 32px; padding: 0 10px; border-bottom: 1px solid var(--color-rule); background: var(--color-chrome-high); }
.projects-column-heading h2 { font-size: 12px; font-weight: 700; }
.projects-column-heading button { display: grid; place-content: center; width: 24px; height: 24px; color: var(--color-ink-3); }
.projects-column-heading button:hover { background: var(--color-chrome-mid); }
.projects-column-body { flex: 1; overflow-y: auto; min-height: 72px; padding: 4px; }
.projects-column-body > :deep(.project-entry) { margin-bottom: 4px; }
.projects-drop-target { outline: 2px solid var(--color-accent); outline-offset: -2px; }
.projects-dragged { opacity: .5; }
.projects-column-empty { padding: 20px 10px; color: var(--color-ink-4); font-size: 11px; }
.projects-list { flex: 1; min-height: 0; overflow: auto; }
.projects-list-content {
  --project-columns: minmax(150px, 1.3fr) minmax(175px, 1fr) minmax(100px, .8fr) 124px minmax(160px, 1.5fr) 44px;
  min-width: 840px;
}
.projects-list-heading { position: sticky; top: 0; z-index: 1; display: grid; grid-template-columns: var(--project-columns); align-items: center; gap: 10px; min-height: 30px; padding: 0 12px; border-bottom: 1px solid var(--color-rule); background: var(--color-chrome-mid); color: var(--color-ink-3); font-size: 11px; }
.projects-empty { padding: 36px 24px; color: var(--color-ink-3); font-size: 12px; line-height: 1.8; }
.projects-empty button { margin-top: 8px; color: var(--color-accent); }
.projects-message { padding: 8px 12px; font-size: 12px; }
.projects-error { color: var(--color-rem); }
</style>
