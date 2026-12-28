<template>
  <Teleport to="body">
    <dialog ref="dialog" aria-modal="true" :aria-label="title" class="project-git-dialog" @cancel.prevent="close"
      @click="onBackdrop" @keydown.stop>
      <header class="border-b border-rule px-4 py-3"><h2 class="text-[13px] font-semibold">{{ title }}</h2></header>
      <slot />
    </dialog>
  </Teleport>
</template>

<script setup>
import { onBeforeUnmount, onMounted, ref } from 'vue'
const props = defineProps({ title: { type: String, required: true }, busy: Boolean })
const emit = defineEmits(['close'])
const dialog = ref(null)
function close() { if (!props.busy) emit('close') }
function onBackdrop(event) {
  if (event.target !== dialog.value) return
  const { top, bottom, left, right } = dialog.value.getBoundingClientRect()
  if (event.clientY < top || event.clientY > bottom || event.clientX < left || event.clientX > right) close()
}
onMounted(() => dialog.value.showModal())
onBeforeUnmount(() => dialog.value?.close())
</script>

<style>
.project-git-dialog { margin: auto; width: min(420px, calc(100vw - 24px)); max-height: calc(100vh - 24px); overflow: auto; border: 1px solid var(--color-rule); background: var(--color-surface); color: var(--color-ink); padding: 0; font-size: 12px; }
.project-git-dialog::backdrop { background: color-mix(in srgb, var(--color-ink) 30%, transparent); }
.project-git-dialog fieldset { display: grid; gap: 12px; padding: 16px; }
.project-git-dialog label { display: block; }
.project-git-dialog input:not([type=checkbox],[type=radio]) { width: 100%; margin-top: 3px; border: 1px solid var(--color-rule); background: var(--color-surface); color: var(--color-ink); padding: 5px 7px; }
.project-git-dialog input:is([type=checkbox],[type=radio]) { accent-color: var(--color-accent); margin-right: 4px; }
.project-git-dialog footer { display: flex; justify-content: flex-end; gap: 8px; padding: 10px 16px; border-top: 1px solid var(--color-rule); }
.project-git-dialog button:not([role]) { border: 1px solid var(--color-rule); padding: 4px 9px; }
.project-git-dialog button[type=submit] { background: var(--color-accent); color: var(--color-accent-ink); }
.project-git-dialog :is(button:not([role]),input):focus-visible { outline: 2px solid var(--color-accent); outline-offset: 1px; }
.project-git-dialog :is(button:not([role]),input):disabled { opacity: .55; }
</style>
