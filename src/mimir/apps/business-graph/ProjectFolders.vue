<template>
  <section class="project-folders mb-4 border-y border-rule-light py-2 text-[11px] text-ink-2" aria-label="Project files" :aria-busy="busy">
    <div class="flex flex-wrap items-center gap-x-3 gap-y-1">
      <IconFolder :size="14" aria-hidden="true" />
      <strong class="mr-auto min-w-0 truncate font-medium" :title="linked ? workspace : ''">{{ linked ? workspace.split('/').pop() : 'No local folder' }}</strong>
      <button :disabled="busy" v-if="!linked" @click="attach('existing')">Use existing folder…</button>
      <button :disabled="busy" v-if="!linked && !repositories.length" @click="attach('create')">Create local folder…</button>
      <button v-if="linked && !remote && !locating && !publishing" :disabled="busy" @click="preparePublish">Share folder…</button>
      <button :disabled="busy" @click="editLinks">{{ editing ? 'Close' : repositories.length ? 'Manage links…' : 'Link repository…' }}</button>
    </div>
    <div v-for="url in repositories" :key="url" class="flex flex-wrap items-center gap-x-3 py-1">
      <IconBrandGithub :size="14" aria-hidden="true" />
      <button class="mr-auto truncate" :title="url" @click="visit(url)">{{ url.slice('https://github.com/'.length) }}</button>
      <span v-if="linked && origin === url" class="text-ink-3">Open here</span>
      <button v-else class="text-accent" :disabled="busy || locating" @click="getFiles(url)">{{ localByUrl[url] ? 'Open folder' : 'Get files…' }}</button>
      <button v-if="editing" :disabled="busy" :aria-label="'Remove link to ' + url" @click="saveLinks(repositories.filter(item => item !== url))">Remove link</button>
    </div>
    <button v-if="editing && linked" class="mt-1" :disabled="busy" @click="attach('existing')">Use another local folder…</button>
    <form v-if="editing" class="mt-2 flex flex-wrap items-end gap-2" @submit.prevent="addLink">
      <label class="min-w-[140px] flex-1">GitHub repository
        <input ref="urlInput" v-model="urlDraft" required aria-label="GitHub repository URL" placeholder="https://github.com/owner/repository"
          spellcheck="false" autocorrect="off" autocomplete="off" autocapitalize="off" writingsuggestions="false">
      </label>
      <button :disabled="busy || !urlDraft.trim()">Add link</button>
    </form>
    <form v-if="publishing" class="mt-2" @submit.prevent="publish">
      <label>New private GitHub repository
        <input v-model="repoName" required aria-label="GitHub owner and repository name" placeholder="owner/repository"
          autocomplete="off" autocapitalize="off" autocorrect="off" spellcheck="false" writingsuggestions="false">
      </label>
      <p class="my-1 text-ink-3">Mimir will upload the current branch and sync eligible changes. Manage access on GitHub.</p>
      <button type="submit" :disabled="busy || !repoName.trim()">Create private repository and sync</button>
      <button type="button" class="ml-3" :disabled="busy" @click="publishing = false">Cancel</button>
    </form>
    <p v-if="error" role="alert" class="mt-1 select-text text-rem">{{ error }}</p>
    <p v-else-if="progress" role="status" class="mt-1 text-ink-3">{{ progress }}</p>
  </section>
</template>

<script setup>
import { computed, inject, nextTick, onUnmounted, ref, watch } from 'vue'
import { IconBrandGithub, IconFolder } from '@tabler/icons-vue'
import { save } from '@tauri-apps/plugin-dialog'
import { useBusinessGraphStore } from '../../../stores/businessGraph.js'
import { projectWorkspacePaths } from '../../../services/workspaceConfig.js'
import { cloneProjectRepository, githubRepository, projectOrigin, publishProjectRepository } from '../../../services/projectRepositories.js'
import { githubConnectionStatus, teamRepositoryStatus, syncManagedProject } from '../../../services/managedRepositories.js'
import { openExternalUrl } from '../../../services/externalLinks.js'
import { projectNavigationKey } from '../../projectNavigation.js'

const props = defineProps({ project: { type: Object, required: true }, linked: Boolean, workspace: { type: String, default: '' } })
const emit = defineEmits(['changed'])
const navigation = inject(projectNavigationKey)
const graph = useBusinessGraphStore()
const repositories = computed(() => [...new Set((Array.isArray(props.project.properties?.repositories)
  ? props.project.properties.repositories : []).map(githubRepository).filter(Boolean))])
const editing = ref(false), publishing = ref(false), busy = ref(false), locating = ref(false)
const urlDraft = ref(''), repoName = ref(''), urlInput = ref(null), error = ref(''), progress = ref('')
const remote = ref(''), localByUrl = ref({})
const origin = computed(() => githubRepository(remote.value))
let generation = 0, alive = true
onUnmounted(() => { alive = false; generation++ })
watch(() => [props.project.id, props.workspace, props.linked], async () => {
  const request = ++generation
  locating.value = true
  remote.value = ''
  localByUrl.value = {}
  try {
    const [currentOrigin, folders] = await Promise.all([props.linked ? projectOrigin(props.workspace) : null, projectWorkspacePaths(props.project.id)])
    const entries = await Promise.all((folders || []).map(async ({ path }) => [githubRepository(await projectOrigin(path)), path]))
    if (request !== generation) return
    remote.value = currentOrigin || ''
    localByUrl.value = Object.fromEntries(entries.filter(([url]) => url))
    if (editing.value && !urlDraft.value) urlDraft.value = origin.value
  } catch (cause) { if (request === generation) error.value = String(cause?.message || cause) }
  finally { if (request === generation) locating.value = false }
}, { immediate: true })

function editLinks() {
  editing.value = !editing.value
  publishing.value = false
  error.value = ''
  urlDraft.value = repositories.value.includes(origin.value) ? '' : origin.value
  if (editing.value) nextTick(() => urlInput.value?.focus())
}
async function run(label, action) {
  if (busy.value) return
  busy.value = true
  error.value = ''
  progress.value = label
  try { await action() }
  catch (cause) { if (alive) error.value = String(cause?.message || cause) }
  finally { busy.value = false; progress.value = '' }
}
async function writeLinks(urls) {
  const { id, provenance } = props.project
  await graph.update({ id, expectedSourcePath: provenance.sourcePath, expectedRevision: provenance.sourceRevision,
    setProperties: { repositories: urls } })
  if (alive) { urlDraft.value = ''; emit('changed') }
}
const saveLinks = urls => run('Saving link…', () => writeLinks(urls))
function addLink() {
  const url = githubRepository(urlDraft.value)
  if (!url) { error.value = 'Enter a GitHub repository URL with its owner and name.'; return }
  if (repositories.value.includes(url)) { error.value = 'This repository is already linked.'; return }
  return saveLinks([...repositories.value, url])
}
function attach(action, path) {
  return run('Opening folder…', () => navigation.attach(props.project, action, path))
}
function visit(url) { return run('', () => openExternalUrl(url)) }
function getFiles(url) {
  const path = localByUrl.value[url]
  if (path) return attach('existing', path)
  return run('Getting files…', async () => {
    const project = props.project
    const destination = await save({ title: 'Choose a new folder for the repository', defaultPath: url.split('/').pop() })
    if (!destination || !alive) return
    await cloneProjectRepository(url, destination)
    if (alive && props.project.id === project.id && (graph.homeProjectId || graph.workspaceProjectId) === project.id) await navigation.attach(project, 'existing', destination)
  })
}
function preparePublish() {
  return run('', async () => {
    editing.value = false
    const owner = props.project.provenance.scopeId === 'team:main'
      ? githubRepository((await teamRepositoryStatus())?.remoteUrl).split('/')[3]
      : (await githubConnectionStatus())?.login
    repoName.value = [owner || '', props.workspace.split('/').pop().replace(/[^a-zA-Z0-9._-]+/g, '-')].join('/')
    publishing.value = true
  })
}
function publish() {
  const workspace = props.workspace
  return run('Publishing folder…', async () => {
    const url = await publishProjectRepository(workspace, repoName.value.trim())
    remote.value = url
    publishing.value = false
    urlDraft.value = url
    try {
      await writeLinks([...new Set([...repositories.value, githubRepository(url)])])
      await syncManagedProject(workspace)
    } catch (cause) {
      editing.value = true
      throw new Error(`Created ${url}. ${String(cause?.message || cause)}`)
    }
  })
}
</script>

<style scoped>
.project-folders button { min-height: 26px; font-weight: 550; }
.project-folders button:hover { color: var(--color-accent); }
.project-folders button:focus-visible, .project-folders input:focus-visible { outline: 2px solid var(--color-accent); outline-offset: 2px; }
.project-folders button:disabled { opacity: .5; }
.project-folders input { display: block; width: 100%; background: var(--color-surface); border: 1px solid var(--color-rule); padding: 5px 7px; }
</style>
