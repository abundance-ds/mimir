<template>
  <button type="button" class="relative grid size-[28px] shrink-0 place-items-center text-ink-3 hover:bg-chrome-mid hover:text-ink focus-visible:ring-1 focus-visible:ring-accent"
    data-files-git-mode :aria-label="label" :title="label" aria-haspopup="dialog" @click="show">
    <ProjectGitIcon v-if="status" :mode="mode" />
    <span v-if="status?.error" aria-hidden="true" class="absolute right-0 top-0 text-rem">!</span>
  </button>
  <ProjectGitDialog v-if="opened" title="Folder Git settings" :busy="busy" @close="opened = false">
    <form @submit.prevent="apply">
      <fieldset :disabled="busy || loading">
        <p class="break-all font-mono text-ink-2">{{ workspace }}</p>
        <p v-if="details?.branch">Branch <strong>{{ details.branch }}</strong></p>
        <p v-if="details?.remoteUrl" class="break-all">Origin
          <a v-if="origin" :href="origin" target="_blank" rel="noopener noreferrer" title="Open repository in browser"
            class="text-accent underline decoration-accent/40 underline-offset-2 hover:decoration-accent focus-visible:ring-1 focus-visible:ring-accent">{{ details.remoteUrl }}</a>
          <strong v-else>{{ details.remoteUrl }}</strong>
        </p>
        <label>Git mode on this computer
          <GraphSelect v-model="choice" class="mt-1" aria-label="Git mode on this computer"
            :options="modeOptions" :disabled="busy || loading">
            <template #trigger="{ option }">
              <span v-if="option" class="flex items-center gap-2">
                <ProjectGitIcon class="shrink-0" :mode="option.value" /><span class="truncate">{{ option.label }}</span>
              </span>
            </template>
            <template #option-icon="{ option }"><ProjectGitIcon :mode="option.value" /></template>
          </GraphSelect>
        </label>
        <template v-if="choice === 'github' && !details?.remoteUrl">
          <label>GitHub repository
            <GraphSelect v-model="remoteAction" class="mt-1" aria-label="GitHub repository" :options="remoteOptions" :disabled="busy || loading" />
          </label>
          <label v-if="remoteAction === 'publish'">Owner and repository name<input writingsuggestions="false" autocomplete="off" autocorrect="off" v-model.trim="repository" placeholder="owner/repository" required spellcheck="false" autocapitalize="off" /></label>
          <label v-else>Repository URL<input writingsuggestions="false" autocomplete="off" autocapitalize="off" autocorrect="off" v-model.trim="remoteInput" placeholder="https://github.com/owner/repository" required spellcheck="false" /></label>
        </template>
        <p v-if="choice === 'github' && current !== 'github'" class="text-ink-3">Mimir will upload the current branch and sync eligible changes.</p>
        <label v-if="canSetDefault">
          <input v-model="shared" type="checkbox" />
          {{ linked ? 'Also set this mode for new project downloads' : 'Link this repository to ' + project.title + ' for new downloads' }}
        </label>
        <p v-if="details?.managed" role="status">{{ details.pendingChanges || 0 }} pending changes<span v-if="details.unpublished"> · Waiting to push</span></p>
        <details v-if="details?.excluded?.length">
          <summary>{{ details.excluded.length }} excluded</summary>
          <ul class="max-h-32 overflow-auto"><li v-for="file in details.excluded" :key="file.path" class="break-all">{{ file.path }} · {{ file.reason }}</li></ul>
        </details>
        <p v-if="error || details?.error" role="alert" class="break-words text-rem">{{ error || details?.error }}</p>
        <button v-if="current === 'github'" class="justify-self-start" type="button" @click="syncNow">Sync now</button>
      </fieldset>
      <footer>
        <button type="button" :disabled="busy" @click="opened = false">Close</button>
        <button type="submit" :disabled="busy || loading || !details || choice === 'none' || (choice === current && !shared)">
          {{ busy ? 'Working…' : current === 'none' ? 'Initialize Git' : 'Apply' }}
        </button>
      </footer>
    </form>
  </ProjectGitDialog>
</template>

<script setup>
import { computed, onUnmounted, ref, watch } from 'vue'
import { IconLink, IconPlus } from '@tabler/icons-vue'
import GraphSelect from '../apps/business-graph/GraphSelect.vue'
import { getGraphNode } from '../../services/businessGraph.js'
import { loadWorkspaceConfig } from '../../services/workspaceConfig.js'
import { githubRepository, projectRepositoryUrls, publishProjectRepository, saveRepositoryMode } from '../../services/projectRepositories.js'
import { githubConnectionStatus, managedProjectStatus, setManagedProjectRemote, setProjectGitMode, syncManagedProject, teamRepositoryStatus } from '../../services/managedRepositories.js'
import ProjectGitDialog from './ProjectGitDialog.vue'
import ProjectGitIcon from './ProjectGitIcon.vue'

const props = defineProps({ workspace: { type: String, required: true }, status: Object })
const emit = defineEmits(['changed'])
const labels = { none: 'No Git', manual: 'Manual Git', local: 'Auto-commit locally', github: 'Auto-commit and sync with GitHub' }
const mode = computed(() => props.status?.mode || (props.status?.managed ? 'github' : props.status?.state === 'manual' ? 'manual' : 'none'))
const label = computed(() => (props.status ? labels[mode.value] : 'Folder Git settings') + (props.status?.error ? ' · Needs attention' : ''))
const opened = ref(false), busy = ref(false), loading = ref(false), error = ref('')
const details = ref(null), project = ref(null), choice = ref('none'), shared = ref(false)
const remoteAction = ref('publish'), repository = ref(''), remoteInput = ref('')
const current = computed(() => details.value?.mode || mode.value)
const origin = computed(() => githubRepository(details.value?.remoteUrl))
const modeOptions = computed(() => Object.entries(labels)
  .filter(([value]) => value !== 'none' || current.value === 'none')
  .map(([value, label]) => ({ value, label, disabled: value === 'github' && Boolean(details.value?.remoteUrl && !origin.value) })))
const remoteOptions = [
  { value: 'publish', label: 'Create a private repository', icon: IconPlus },
  { value: 'connect', label: 'Connect an empty repository', icon: IconLink },
]
const linked = computed(() => projectRepositoryUrls(project.value).includes(origin.value))
const canSetDefault = computed(() => project.value && choice.value !== 'none' && (linked.value || choice.value === 'github'))
watch([choice, project], () => {
  shared.value = Boolean(project.value && !details.value?.remoteUrl && choice.value === 'github')
})
watch(() => props.status, status => {
  if (status && opened.value && !busy.value) details.value = status
})
let request = 0
onUnmounted(() => { request++ })
async function show() {
  const token = ++request
  const path = props.workspace
  details.value = null
  opened.value = true
  loading.value = true
  error.value = ''
  project.value = null
  shared.value = false
  try {
    const status = await managedProjectStatus(path)
    if (token !== request) return
    details.value = status
    choice.value = current.value === 'none' ? 'local' : current.value
    const config = await loadWorkspaceConfig(path)
    const source = config?.project ? await getGraphNode(config.project) : null
    if (token !== request) return
    project.value = source?.kind === 'project' ? source : null
  } catch (cause) { if (token === request) error.value = String(cause?.message || cause) }
  finally { if (token === request) loading.value = false }
}
watch([choice, loading], async () => {
  if (choice.value !== 'github' || loading.value || details.value?.remoteUrl || repository.value) return
  const token = request
  const name = props.workspace.split(/[/\\]/).pop().replace(/[^\w.-]+/g, '-')
  try {
    const team = project.value?.provenance?.scopeId === 'team:main'
    const owner = team ? githubRepository((await teamRepositoryStatus())?.remoteUrl).split('/')[3] : (await githubConnectionStatus())?.login
    if (token === request && !repository.value) repository.value = [owner || '', name].join('/')
  } catch { /* The owner and repository can be entered directly. */ }
})
async function run(action) {
  if (busy.value) return
  const path = props.workspace
  busy.value = true
  error.value = ''
  try { await action(path) }
  catch (cause) { error.value = String(cause?.message || cause) }
  finally {
    try { details.value = await managedProjectStatus(path) } catch { /* Keep the last known status. */ }
    emit('changed')
    busy.value = false
  }
}
function syncNow() { return run(syncManagedProject) }
function apply() {
  return run(async path => {
    const mode = choice.value
    let url = origin.value
    if (mode === 'github' && !details.value.remoteUrl) {
      if (current.value === 'none') await setProjectGitMode(path, 'local', { initialize: true })
      if (remoteAction.value === 'publish') url = await publishProjectRepository(path, repository.value)
      else {
        url = githubRepository(remoteInput.value)
        if (!url) throw new Error('Enter a GitHub repository URL.')
        await setManagedProjectRemote(path, url)
      }
    }
    await setProjectGitMode(path, mode, {
      initialize: current.value === 'none', expectedOrigin: mode === 'github' ? details.value.remoteUrl || url : undefined,
    })
    if (mode === 'github') await syncManagedProject(path)
    if (shared.value && canSetDefault.value && url) await saveRepositoryMode(project.value, url, mode, { link: !linked.value })
    opened.value = false
  })
}
</script>
