<template>
  <Teleport to="body">
    <div v-if="open" class="identity-overlay" data-identity-setup>
      <section ref="dialog" class="identity-dialog" role="dialog" aria-modal="true" aria-labelledby="identity-title"
        tabindex="-1" @keydown="onKeydown">
        <h2 id="identity-title">You and your organisation</h2>
        <IdentitySettingsSection ref="form" onboarding @complete="$emit('close')" @team-setup="$emit('teamSetup')" />
      </section>
    </div>
  </Teleport>
</template>
<script setup>
import { nextTick, onUnmounted, ref, watch } from 'vue'
import IdentitySettingsSection from './settings/IdentitySettingsSection.vue'
const props = defineProps({ open: Boolean })
const emit = defineEmits(['close', 'teamSetup'])
const form = ref(null)
const dialog = ref(null)
let previousFocus
watch(() => props.open, async open => {
  if (open) { previousFocus = document.activeElement; await nextTick(); dialog.value?.focus() }
  else previousFocus?.isConnected && previousFocus.focus()
}, { immediate: true })
function onKeydown(event) {
  if (event.defaultPrevented) return
  if (event.key === 'Escape') {
    event.preventDefault(); event.stopPropagation()
    void form.value?.skip()
  }
  if (event.key !== 'Tab') return
  const items = [...dialog.value.querySelectorAll('button:not([disabled]), input:not([disabled]), [tabindex="0"]')]
  const first = items[0], last = items.at(-1)
  if (event.shiftKey && (document.activeElement === first || document.activeElement === dialog.value)) {
    event.preventDefault(); last?.focus()
  } else if (!event.shiftKey && document.activeElement === last) { event.preventDefault(); first?.focus() }
}
onUnmounted(() => { if (props.open && previousFocus?.isConnected) previousFocus.focus() })
</script>
<style scoped>
.identity-overlay { position: fixed; inset: 0; z-index: 110; display: grid; place-items: center; padding: 16px; background: rgb(0 0 0 / .3); }
.identity-dialog { width: min(440px, 100%); max-height: calc(100vh - 32px); overflow: auto; padding: 24px; border: 1px solid var(--color-rule); background: var(--color-surface); color: var(--color-ink); outline: none; }
h2 { font-size: 17px; font-weight: 600; margin: 0 0 20px; }
</style>
