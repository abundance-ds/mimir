<template>
  <ProjectGitDialog title="New project" :busy="busy" @close="close">
    <form class="relative" @submit.prevent="submit">
      <fieldset :disabled="busy" :class="{ invisible: setupLabel }">
        <div v-if="resuming" class="flex items-center justify-between"><span>Unfinished project setup</span>
          <button type="button" @click="startAnother">Start another project</button>
        </div>
        <label>Project name<input writingsuggestions="false" spellcheck="false" autocomplete="off" autocapitalize="off" autocorrect="off" v-model.trim="title" autofocus required :disabled="prepared" maxlength="160" /></label>
        <div>
          <label for="new-project-folder">Local folder</label>
          <div class="flex items-end gap-2">
            <input writingsuggestions="false" autocomplete="off" autocapitalize="off" autocorrect="off" id="new-project-folder" v-model="path" spellcheck="false" required :disabled="prepared" />
            <button type="button" :disabled="prepared" @click="browse">Browse…</button>
          </div>
        </div>
        <label>Project visibility
          <GraphSelect class="mt-1" aria-label="Project visibility" :model-value="scopeId" :options="visibilityOptions"
            :disabled="busy || prepared" @update:model-value="selectScope" />
        </label>
        <label><input v-model="sync" type="checkbox" :disabled="published" />Sync files with GitHub</label>
        <template v-if="sync">
          <label>Private GitHub repository
            <input writingsuggestions="false" autocomplete="off" autocorrect="off" v-model.trim="repository" placeholder="owner/repository" required spellcheck="false" autocapitalize="off" :disabled="published" />
          </label>
          <p class="text-ink-3">GitHub controls who can access the files.</p>
          <button v-if="connection && !connection.connected" type="button" @click="signIn">Sign in to GitHub</button>
        </template>
        <p v-else class="text-ink-3">Mimir will commit changes on this computer.</p>
        <p v-if="error" role="alert" class="break-words text-rem">{{ error }}</p>
        <p v-if="signingIn" role="status">{{ githubSignInHint }}</p>
      </fieldset>
      <footer :class="{ invisible: setupLabel }">
        <button type="button" :disabled="busy" @click="close">{{ prepared ? 'Close' : 'Cancel' }}</button>
        <button type="submit" :disabled="busy || !title || !path || (sync && !repository)">{{ prepared ? 'Finish setup' : sync ? 'Create and sync' : 'Create project' }}</button>
      </footer>
      <div v-if="setupLabel" role="status" class="absolute inset-0 flex flex-col items-center justify-center gap-6 px-6 text-center">
        <WorkingIndicator class="scale-200" aria-hidden="true" />
        <span class="max-w-full truncate text-[13px] font-medium">{{ showDetail ? step : setupLabel }}</span>
      </div>
    </form>
  </ProjectGitDialog>
</template>

<script setup>
import { computed, onMounted, ref, watch } from 'vue'
import { homeDir } from '@tauri-apps/api/path'
import { save } from '@tauri-apps/plugin-dialog'
import { IconLock, IconUsersGroup } from '@tabler/icons-vue'
import GraphSelect from '../apps/business-graph/GraphSelect.vue'
import { connectGithub, githubConnectionStatus, githubSignInHint, teamRepositoryStatus } from '../../services/managedRepositories.js'
import { githubRepository } from '../../services/projectRepositories.js'
import { createProjectFolder } from '../../services/createProjectFolder.js'
import ProjectGitDialog from './ProjectGitDialog.vue'
import WorkingIndicator from './WorkingIndicator.vue'

const props = defineProps({ team: Boolean, workspace: String, activate: { type: Function, required: true } })
const emit = defineEmits(['close'])
const key = 'mimir.pendingProjectFolder'
function readDraft() {
  try { return JSON.parse(localStorage.getItem(key)) || {} } catch { return {} }
}
const saved = readDraft()
const id = ref(saved.id || 'project-' + crypto.randomUUID())
const title = ref(saved.title || '')
const scopeId = ref(saved.scopeId || (props.team ? 'team:main' : 'private:local'))
const visibilityOptions = computed(() => [
  { value: 'private:local', label: 'Private', icon: IconLock },
  ...(props.team || scopeId.value === 'team:main' ? [{ value: 'team:main', label: 'Team', icon: IconUsersGroup }] : []),
])
const sync = ref(saved.sync ?? props.team)
const resuming = ref(Boolean(saved.prepared))
const prepared = ref(Boolean(saved.prepared)), published = ref(Boolean(saved.published))
const parent = ref((props.workspace || '').replace(/[/\\][^/\\]+[/\\]?$/, ''))
const customPath = ref(saved.path ?? null), customRepo = ref(saved.repository ?? null)
const teamOwner = ref(''), connection = ref(null)
const signingIn = ref(false), error = ref('')
const setupLabel = ref(''), step = ref(''), showDetail = ref(false)
const busy = computed(() => signingIn.value || Boolean(setupLabel.value))
watch(setupLabel, (label, _, onCleanup) => {
  showDetail.value = false
  if (!label) return
  const timer = setTimeout(() => { showDetail.value = true }, 10_000)
  onCleanup(() => clearTimeout(timer))
})
const folder = computed(() => title.value.replace(/[/\\:\x00-\x1f]/g, '-').replace(/^\.+|[. ]+$/g, ''))
const path = computed({
  get: () => customPath.value ?? (parent.value && folder.value ? parent.value.replace(/[/\\]+$/, '') + '/' + folder.value : ''),
  set: value => { customPath.value = value || null },
})
const suggestedName = computed(() => folder.value.normalize('NFKD')
  .replace(/[^a-zA-Z0-9._-]+/g, '-').replace(/^[^a-zA-Z0-9]+|[-.]+$/g, '').slice(0, 100) || 'project')
const repository = computed({
  get() {
    const owner = scopeId.value === 'team:main' ? teamOwner.value : connection.value?.login
    return customRepo.value ?? [owner || '', suggestedName.value].join('/')
  },
  set(value) { customRepo.value = value },
})
function startAnother() {
  localStorage.removeItem(key)
  id.value = 'project-' + crypto.randomUUID()
  title.value = ''
  prepared.value = false
  published.value = false
  resuming.value = false
  error.value = ''
  customPath.value = null
  scopeId.value = props.team ? 'team:main' : 'private:local'
  resetScopeDefaults()
}
function selectScope(value) {
  if (value === scopeId.value) return
  scopeId.value = value
  resetScopeDefaults()
}
function resetScopeDefaults() {
  sync.value = scopeId.value === 'team:main'
  customRepo.value = null
}
onMounted(async () => {
  if (parent.value) return
  try { parent.value = await homeDir() } catch { /* The folder field and Browse remain available. */ }
})
watch(sync, async enabled => {
  if (!enabled || connection.value) return
  const [team, github] = await Promise.allSettled([teamRepositoryStatus(), githubConnectionStatus()])
  if (team.status === 'fulfilled') teamOwner.value = githubRepository(team.value?.remoteUrl).split('/')[3] || ''
  if (github.status === 'fulfilled') connection.value = github.value
}, { immediate: true })
async function signIn() {
  signingIn.value = true
  error.value = ''
  try { connection.value = await connectGithub() }
  catch (cause) { error.value = String(cause?.message || cause) }
  finally { signingIn.value = false }
}
async function browse() {
  try {
    const selection = await save({ title: 'Choose a new project folder', defaultPath: path.value || undefined })
    if (selection) path.value = typeof selection === 'string' ? selection : selection.path
  } catch (cause) { error.value = String(cause?.message || cause) }
}
function close() {
  if (busy.value) return
  if (!prepared.value) localStorage.removeItem(key)
  emit('close')
}
async function submit() {
  if (busy.value) return
  setupLabel.value = prepared.value ? `Finishing setup for ${title.value}…` : `Creating ${title.value}…`
  const draft = {
    id: id.value, title: title.value, scopeId: scopeId.value, sync: sync.value,
    path: path.value.trim(), repository: repository.value.trim(),
    prepared: prepared.value, published: published.value,
  }
  function checkpoint(changes) {
    Object.assign(draft, changes)
    prepared.value = draft.prepared
    published.value = draft.published
    localStorage.setItem(key, JSON.stringify(draft))
  }
  try {
    checkpoint({})
    const project = await createProjectFolder(draft, checkpoint, message => { step.value = message })
    step.value = 'Opening the project…'
    await props.activate(draft.path, project)
    localStorage.removeItem(key)
    emit('close')
  } catch (cause) { error.value = String(cause?.message || cause) }
  finally { setupLabel.value = '' }
}
</script>
