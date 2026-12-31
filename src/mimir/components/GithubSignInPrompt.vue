<template>
  <ProjectGitDialog v-if="prompt" title="Sign in to GitHub" @close="cancel">
    <div class="grid gap-3 p-4">
      <label for="github-device-code">Enter this one-time code on GitHub.</label>
      <div class="flex items-center gap-2">
        <input id="github-device-code" :value="prompt.code" readonly spellcheck="false"
          autocomplete="off" autocorrect="off" autocapitalize="off" writingsuggestions="false"
          class="min-w-0 flex-1 select-all font-mono tracking-widest" @focus="$event.target.select()" />
        <button type="button" @click="copyCode">Copy</button>
      </div>
      <p v-if="feedback" role="status" class="text-ink-2">{{ feedback }}</p>
    </div>
    <footer>
      <button type="button" @click="cancel">Cancel</button>
      <a :href="deviceUrl" class="border border-rule px-2 py-1 text-accent underline" @click.prevent="openGithub">Open GitHub</a>
    </footer>
  </ProjectGitDialog>
</template>

<script setup>
import { onBeforeUnmount, onMounted, ref } from 'vue'
import { invoke } from '@tauri-apps/api/core'
import { listen } from '@tauri-apps/api/event'
import { openExternalUrl } from '../../services/externalLinks.js'
import ProjectGitDialog from './ProjectGitDialog.vue'

const deviceUrl = 'https://github.com/login/device'
const prompt = ref(null)
const feedback = ref('')
let revision = 0
let disposed = false
let unlisten

async function refresh() {
  const request = ++revision
  const next = await invoke('github_sign_in_prompt')
  if (disposed || request !== revision) return
  if (prompt.value?.id !== next?.id) feedback.value = ''
  prompt.value = next
}

onMounted(async () => {
  if (!window.__TAURI_INTERNALS__) return
  const stop = await listen('mimir://github-sign-in-changed', refresh, {
    target: { kind: 'WebviewWindow', label: 'main' },
  })
  if (disposed) { stop(); return }
  unlisten = stop
  await refresh()
})
onBeforeUnmount(() => { disposed = true; unlisten?.() })

async function copyCode() {
  const current = prompt.value
  try {
    await navigator.clipboard.writeText(current.code)
    if (prompt.value?.id === current.id) feedback.value = 'Code copied.'
  } catch {
    if (prompt.value?.id === current.id) feedback.value = 'Select the code to copy it, or type it on GitHub.'
  }
}

async function openGithub() {
  const id = prompt.value.id
  try { await openExternalUrl(deviceUrl) }
  catch {
    if (prompt.value?.id === id) feedback.value = 'Open github.com/login/device in your browser and enter the code.'
  }
}

async function cancel() {
  const id = prompt.value.id
  try { await invoke('github_cancel_sign_in', { id }) }
  catch {
    if (prompt.value?.id === id) feedback.value = 'Could not cancel sign-in. Try again.'
  }
}
</script>
