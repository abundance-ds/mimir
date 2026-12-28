// Production Projects view with disposable records; no native Graph reads or writes.
import { createApp, h, ref } from 'vue'
import { createPinia } from 'pinia'
import { useSettingsStore } from '../src/stores/settings.js'
import '../src/shared/styles/fonts.css'
import '../src/shared/styles/themes.css'
import '../src/shared/styles/app.css'
import { BUSINESS_SECTIONS, useBusinessGraphStore } from '../src/stores/businessGraph.js'
import { useGraphViewState } from '../src/mimir/apps/business-graph/useGraphViewState.js'
import GraphAppHeader from '../src/mimir/apps/business-graph/GraphAppHeader.vue'
import ProjectsView from '../src/mimir/apps/business-graph/ProjectsView.vue'
const params = new URLSearchParams(location.search)
const app = createApp({
  setup() {
    const graph = useBusinessGraphStore(), opened = ref('')
    graph.nodes = [
      { id: 'acme', kind: 'company', title: 'Acme Research' },
      { id: 'north', kind: 'company', title: 'North Institute' },
      ...[
        ['Candidate', 'Evidence review', 'candidate', 'Possible review of the new evidence base.', 'acme'],
        ['Conversation', 'Research partnership', 'in-conversation', 'Discussing the next study with the research team.', 'north', 'initiative', 'research'],
        ['Contracting', 'Outcomes report', 'contracting', 'Scope agreed. Contract terms under review.', 'acme'],
        ['Support', 'Client support', 'active', 'Ongoing support agreement. No current requests.', 'acme'],
        ['Internal', 'Internal tools', 'active', 'Maintain the tools used across our projects.', '', 'initiative', 'internal-operations'],
        ['Hold', 'Evidence report', 'on-hold', 'Resume when funding is available.', 'north'],
        ['Unknown', 'New engagement', '', '', '', '', ''],
        ['Previous', 'Earlier engagement', 'archived', 'Previous status is retained until reviewed.', 'north'],
        ['Finished', 'Study handover', 'done', 'Engagement ended after delivery.', 'acme'],
        ['Cancelled', 'Regional assessment', 'cancelled', 'Client decided not to proceed.', 'north'],
      ].map(([id, title, status, summary, client, projectCategory = 'engagement', projectType = 'consulting']) => ({
        id, title, kind: 'project', status, summary, projectCategory, projectType,
        relations: client ? [{ relation: 'for_company', target: client }] : [],
        scopeId: 'team', sourcePath: `/preview/graph/${id}.md`, sourceRevision: 'preview' })),
    ]
    graph.status = { scopes: [{ id: 'team', kind: 'team', root: '/preview' }] }
    graph.activeScopeIds = ['team']
    useGraphViewState({ graph, settings: { settingsReady: true, businessGraphViewState: {
      section: 'projects', sectionViews: { projects: params.get('view') || 'board' },
    }, set() {} } })
    graph.update = async patch => {
      window.projectPatches.push(patch)
      const project = graph.nodes.find(node => node.id === patch.id)
      project.status = patch.setProperties.projectStatus || ''
      return project
    }
    window.projectPatches = []
    window.projectsPreview = { graph }
    return () => [
      h(GraphAppHeader, { sections: BUSINESS_SECTIONS, section: graph.section, sectionLabel: 'Projects',
        scopes: graph.scopes, activeScopeIds: graph.activeScopeIds, searchValue: graph.searchQuery, searchQuery: graph.searchQuery,
        resultCount: graph.visibleNodes.length, 'onUpdate:searchValue': value => graph.prepareSearch(value),
        onClearSearch: () => graph.clearSearch(), onSetSection: value => { opened.value = `Section: ${value}` },
        onCreate: () => { opened.value = 'Create project' },
      }),
      h(ProjectsView, { onOpen: project => { opened.value = project.title }, onCreate: status => { opened.value = `Create: ${status || 'None'}` } }),
      opened.value ? h('output', { style: 'padding:8px;font-size:12px;color:var(--color-ink)' }, opened.value) : null,
    ]
  },
})
const pinia = createPinia()
app.use(pinia).mount('#app')
const settings = useSettingsStore(pinia)
await settings.load()
settings.set('editorTheme', params.get('theme') || 'parchment')
settings.applyTheme(params.get('theme') || 'parchment')
