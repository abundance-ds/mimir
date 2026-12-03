import { computed, onScopeDispose, ref, watch } from 'vue'
import { useBusinessGraphStore } from '../../stores/businessGraph.js'
import { loadProjectChats, projectChatLink, saveProjectChat } from '../../services/projectChats.js'

export const projectChatLinksKey = Symbol('projectChatLinks')

export function useProjectChats(chat) {
  const graph = useBusinessGraphStore()
  const projects = ref([])
  const loading = ref(false)
  const error = ref('')
  const cache = new Map()
  let generation = 0
  let loadedTeam = ''
  const teamScopes = computed(() => graph.scopes.filter(scope => scope.kind === 'team').map(scope => scope.id))
  const currentProject = computed(() => projects.value.find(project => project.id === graph.workspaceProjectId) || null)
  const currentChannel = computed(() => projectChatLink(currentProject.value, chat.config.endpoint))
  const channelProjects = computed(() => {
    const result = {}
    for (const project of projects.value) {
      const channel = projectChatLink(project, chat.config.endpoint)
      if (channel) (result[channel] ||= []).push(project.title)
    }
    return result
  })
  async function refresh() {
    const request = ++generation
    if (loadedTeam !== graph.teamRoot) { projects.value = []; cache.clear(); loadedTeam = graph.teamRoot }
    loading.value = true
    error.value = ''
    try {
      const next = await loadProjectChats(teamScopes.value, cache)
      if (request === generation) projects.value = next
    } catch (cause) {
      if (request === generation) error.value = String(cause?.message || cause)
    } finally {
      if (request === generation) loading.value = false
    }
  }
  watch(() => [chat.config.enabled, graph.teamRoot, teamScopes.value.join('|'), graph.status?.graphRevision], () => {
    if (!chat.config.enabled) { generation++; projects.value = []; loading.value = false; return }
    void refresh()
  }, { immediate: true })
  onScopeDispose(() => { generation++ })
  async function save(project, endpoint, channel) {
    const updated = await saveProjectChat(project, endpoint, channel)
    generation++
    loading.value = false
    projects.value = projects.value.map(item => item.id === updated.id ? updated : item)
    return updated
  }
  return { projects, currentProject, currentChannel, channelProjects, loading, error, refresh, save }
}
