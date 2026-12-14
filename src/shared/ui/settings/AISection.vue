<template>
  <div>
    <!-- ─── Keys ─── -->
    <div class="section-title">Keys</div>

    <div v-if="!isTauri" class="browser-notice">
      <IconInfoCircle :size="16" />
      <span>API key management is not available in browser mode.</span>
    </div>

    <template v-else>
      <div v-for="(prov, i) in providers" :key="prov.id" class="key-row">
        <div class="key-info">
          <div class="key-name-row">
            <span
              class="key-dot"
              :class="{ configured: keyStatus[prov.id]?.configured }"
            ></span>
            <span class="key-name">{{ prov.label }}</span>
            <span class="key-envvar">{{ keyStatus[prov.id]?.keyEnv || prov.envVar }}</span>
          </div>
          <span class="key-preview">
            <template v-if="keyStatus[prov.id]?.maskedPreview">
              {{ keyStatus[prov.id].maskedPreview }}
            </template>
            <template v-else-if="keyStatus[prov.id]?.configured">Configured</template>
            <em v-else>Not configured</em>
          </span>
        </div>
        <div class="key-input-row">
          <input autocorrect="off" autocapitalize="off" autocomplete="off" spellcheck="false" writingsuggestions="false"
            v-model="keyInputs[prov.id]"
            type="password"
            class="key-input"
            :placeholder="prov.placeholder"
            @keydown.enter="saveKey(prov.id)"
          />
          <button
            class="key-save-btn"
            :disabled="!keyInputs[prov.id]?.trim() || saving[prov.id]"
            @click="saveKey(prov.id)"
          >Save</button>
          <button
            v-if="keyStatus[prov.id]?.configured"
            type="button"
            data-ai-remove-key
            class="key-remove-btn"
            :disabled="saving[prov.id]"
            @click="clearKey(prov.id)"
          >Remove</button>
        </div>
        <div v-if="messages[prov.id]" class="key-message" :class="messages[prov.id].type">
          {{ messages[prov.id].text }}
        </div>
      </div>

      <div class="keys-footer">Keys are stored securely in your system keychain.</div>
    </template>

    <!-- ─── Features ─── -->
    <div class="section-title mt">Features</div>

    <!-- Ghost suggestions -->
    <div class="setting-row">
      <div class="setting-label">
        Ghost suggestions
        <span class="setting-desc">Suggest completions as you write (type ++ to trigger)</span>
      </div>
      <button
        class="toggle-switch"
        :class="{ 'toggle-on': settings.aiGhostSuggestions }"
        @click="settings.set('aiGhostSuggestions', !settings.aiGhostSuggestions)"
      >
        <span class="toggle-knob"></span>
      </button>
    </div>

    <!-- Ghost model sub-row -->
    <div v-if="settings.aiGhostSuggestions" class="setting-row sub-row">
      <div class="setting-label">
        Model
        <span class="setting-desc">Which model generates completions</span>
      </div>
      <div style="position: relative" ref="ghostDropdownRef">
        <button
          ref="ghostTriggerRef"
          type="button"
          class="ghost-picker-trigger"
          aria-haspopup="listbox"
          :aria-expanded="ghostModelOpen"
          aria-label="Ghost suggestions model"
          @click="ghostModelOpen = !ghostModelOpen"
          @keydown="onGhostTriggerKeydown"
        >
          <component v-if="ghostProviderIcon" :is="ghostProviderIcon" :size="11" class="ghost-picker-icon" />
          <span>{{ ghostModelLabel }}</span>
          <IconChevronDown :size="12" />
        </button>
        <div
          v-if="ghostModelOpen"
          ref="ghostListRef"
          class="ghost-picker-dropdown"
          role="listbox"
          aria-label="Ghost suggestions model"
          @keydown="onGhostListKeydown"
        >
          <button
            v-for="(model, index) in flatGhostModels"
            :key="model.id"
            type="button"
            role="option"
            class="ghost-picker-option"
            :class="{ selected: model.id === activeGhostModelId, 'group-start': model._groupStart && index > 0 }"
            :aria-selected="model.id === activeGhostModelId"
            :disabled="model.disabled"
            @click="!model.disabled && selectGhostModel(model.id)"
          >
            <component v-if="model.icon" :is="model.icon" :size="11" class="ghost-option-icon" />
            <span class="ghost-option-name">{{ model.displayName }}</span>
            <span v-if="model.savedOnly" class="ghost-option-tag">Saved</span>
          </button>
        </div>
      </div>
    </div>

    <!-- Inline rewrite -->
    <div class="setting-row" :class="{ last: !settings.aiInlineRewrite }">
      <div class="setting-label">
        AI rewrite
        <span class="setting-desc">Rewrite selected text with AI (&#x2318;K)</span>
      </div>
      <button
        class="toggle-switch"
        :class="{ 'toggle-on': settings.aiInlineRewrite }"
        @click="settings.set('aiInlineRewrite', !settings.aiInlineRewrite)"
      >
        <span class="toggle-knob"></span>
      </button>
    </div>

    <!-- Inline rewrite model sub-row -->
    <div v-if="settings.aiInlineRewrite" class="setting-row sub-row last" data-inline-model-row>
      <div class="setting-label">
        Model
        <span class="setting-desc">Which model rewrites text</span>
      </div>
      <ModelPicker
        class="settings-model-picker"
        data-inline-model-picker
        :modelId="activeInlineModelId"
        :selectedModel="selectedInlineModel"
        :models="inlineModels"
        :triggerLabel="inlineModelLabel"
        ariaLabel="AI rewrite model"
        @update:modelId="selectInlineModel"
      />
    </div>

  </div>
</template>

<script setup>
import { ref, reactive, computed, nextTick, onMounted, onUnmounted } from 'vue'
import { useSettingsStore } from '../../../stores/settings.js'
import { getAiKeyStatus, setAiApiKey, getModelRegistry } from '../../../services/ai/client.js'
import {
  findModel,
  ghostMenuItems,
  isLegacyAutoModel,
  modelDisplayName,
  modelMenuItems,
  providerConfigured,
  resolveLegacyAutoModel,
} from '../../../services/ai/modelControls.js'
import { IconChevronDown, IconInfoCircle } from '@tabler/icons-vue'
import ModelPicker from '../ModelPicker.vue'
import IconProviderAnthropic from '../../icons/IconProviderAnthropic.vue'
import IconProviderOpenAI from '../../icons/IconProviderOpenAI.vue'
import IconProviderGoogle from '../../icons/IconProviderGoogle.vue'

const providerIconMap = {
  anthropic: IconProviderAnthropic,
  openai: IconProviderOpenAI,
  google: IconProviderGoogle,
}

const settings = useSettingsStore()
const isTauri = typeof window !== 'undefined' && !!window.__TAURI_INTERNALS__

// ─── Keys ───

const providers = [
  { id: 'anthropic', label: 'Anthropic', placeholder: 'sk-ant-...', envVar: 'ANTHROPIC_API_KEY' },
  { id: 'openai',    label: 'OpenAI',    placeholder: 'sk-...',     envVar: 'OPENAI_API_KEY' },
  { id: 'google',    label: 'Google',    placeholder: 'AIza...',    envVar: 'GOOGLE_API_KEY' },
]

const keyStatus = reactive({})
const keyInputs = reactive({})
const saving = reactive({})
const messages = reactive({})

async function loadKeyStatus() {
  try {
    const statuses = await getAiKeyStatus()
    keyStatuses.value = statuses
    for (const s of statuses) {
      keyStatus[s.provider] = s
    }
  } catch { /* ignore */ }
}

async function clearKey(providerId) {
  saving[providerId] = true
  messages[providerId] = null
  try {
    await setAiApiKey(providerId, '')
    messages[providerId] = { type: 'success', text: 'Key removed.' }
    await loadKeyStatus()
  } catch (err) {
    messages[providerId] = { type: 'error', text: err?.message || 'Failed to remove key.' }
  } finally {
    saving[providerId] = false
  }
}

async function saveKey(providerId) {
  const key = keyInputs[providerId]?.trim()
  if (!key) return
  saving[providerId] = true
  messages[providerId] = null
  try {
    await setAiApiKey(providerId, key)
    keyInputs[providerId] = ''
    messages[providerId] = { type: 'success', text: 'Key saved successfully.' }
    await loadKeyStatus()
  } catch (err) {
    messages[providerId] = { type: 'error', text: err?.message || 'Failed to save key.' }
  } finally {
    saving[providerId] = false
  }
}

// ─── Ghost & Inline models ───

const ghostModelOpen = ref(false)
const ghostDropdownRef = ref(null)
const ghostTriggerRef = ref(null)
const ghostListRef = ref(null)
const registry = ref(null)
const keyStatuses = ref([])

const effectiveGhostModelId = computed(() => (
  isLegacyAutoModel(settings.aiGhostModel)
    ? (resolveLegacyAutoModel(registry.value, keyStatuses.value, 'ghost')?.id || '')
    : settings.aiGhostModel
))

const selectedGhostModel = computed(() => findModel(registry.value, effectiveGhostModelId.value))
const activeGhostModelId = computed(() => selectedGhostModel.value?.id || effectiveGhostModelId.value || '')

const flatGhostModels = computed(() => {
  if (!registry.value) return []
  const items = ghostMenuItems(registry.value, keyStatuses.value, effectiveGhostModelId.value)
  let lastProvider = null
  let sawSaved = false
  return items.map((model, index) => {
    const groupStart = model.savedOnly
      ? false
      : (index > 0 && sawSaved && lastProvider === null)
        || (lastProvider !== null && model.provider !== lastProvider)
    if (model.savedOnly) sawSaved = true
    else lastProvider = model.provider
    return {
      id: model.id,
      displayName: model.shortLabel || modelDisplayName(model),
      provider: model.provider,
      icon: providerIconMap[model.provider] || null,
      disabled: model.disabled,
      savedOnly: Boolean(model.savedOnly),
      _groupStart: groupStart,
    }
  })
})

const ghostModelLabel = computed(() => {
  const model = selectedGhostModel.value
  if (!registry.value) return 'Loading models…'
  if (!model) return 'Saved model unavailable'
  const name = model.shortLabel || modelDisplayName(model)
  return providerConfigured(keyStatuses.value, model.provider) ? name : `${name} · No key configured`
})

const ghostProviderIcon = computed(() => {
  return providerIconMap[selectedGhostModel.value?.provider] || null
})

function selectGhostModel(id) {
  settings.set('aiGhostModel', id)
  ghostModelOpen.value = false
  ghostTriggerRef.value?.focus()
}

function enabledGhostOptions() {
  if (!ghostListRef.value) return []
  return Array.from(ghostListRef.value.querySelectorAll('.ghost-picker-option:not(:disabled)'))
}

function focusGhostOption(index) {
  const options = enabledGhostOptions()
  if (!options.length) return
  const clamped = ((index % options.length) + options.length) % options.length
  options[clamped]?.focus()
}

function onGhostTriggerKeydown(event) {
  if (event.key === 'ArrowDown' || event.key === 'ArrowUp') {
    event.preventDefault()
    if (!ghostModelOpen.value) ghostModelOpen.value = true
    nextTick(() => {
      const options = enabledGhostOptions()
      const currentIndex = options.findIndex((element) => element.getAttribute('aria-selected') === 'true')
      if (currentIndex >= 0) focusGhostOption(currentIndex)
      else focusGhostOption(event.key === 'ArrowUp' ? options.length - 1 : 0)
    })
  } else if (event.key === 'Escape' && ghostModelOpen.value) {
    event.preventDefault()
    ghostModelOpen.value = false
  }
}

function onGhostListKeydown(event) {
  const options = enabledGhostOptions()
  if (event.key === 'Escape') {
    event.preventDefault()
    event.stopPropagation()
    ghostModelOpen.value = false
    ghostTriggerRef.value?.focus()
    return
  }
  if (event.key === 'Tab') {
    ghostModelOpen.value = false
    return
  }
  if (!options.length) return
  const currentIndex = options.indexOf(document.activeElement)
  if (event.key === 'ArrowDown') {
    event.preventDefault()
    focusGhostOption(currentIndex < 0 ? 0 : currentIndex + 1)
  } else if (event.key === 'ArrowUp') {
    event.preventDefault()
    focusGhostOption(currentIndex < 0 ? options.length - 1 : currentIndex - 1)
  } else if (event.key === 'Home') {
    event.preventDefault()
    focusGhostOption(0)
  } else if (event.key === 'End') {
    event.preventDefault()
    focusGhostOption(options.length - 1)
  }
}

const effectiveInlineModelId = computed(() => (
  isLegacyAutoModel(settings.aiInlineModel)
    ? (resolveLegacyAutoModel(registry.value, keyStatuses.value, 'rewrite')?.id || '')
    : settings.aiInlineModel
))

const selectedInlineModel = computed(() => findModel(registry.value, effectiveInlineModelId.value))
const activeInlineModelId = computed(() => selectedInlineModel.value?.id || effectiveInlineModelId.value || '')

const inlineModels = computed(() => (
  registry.value ? modelMenuItems(registry.value, keyStatuses.value, effectiveInlineModelId.value) : []
))

const inlineModelLabel = computed(() => {
  const model = selectedInlineModel.value
  if (!registry.value) return 'Loading models…'
  if (!model) return 'Saved model unavailable'
  const name = modelDisplayName(model)
  return providerConfigured(keyStatuses.value, model.provider) ? name : `${name} · No key configured`
})

function selectInlineModel(id) {
  settings.set('aiInlineModel', id)
}

function migrateLegacyAutoSettings(reg, keys) {
  if (isLegacyAutoModel(settings.aiGhostModel)) {
    const migratedGhost = resolveLegacyAutoModel(reg, keys, 'ghost')
    if (migratedGhost) settings.set('aiGhostModel', migratedGhost.id)
  }
  if (isLegacyAutoModel(settings.aiInlineModel)) {
    const migratedInline = resolveLegacyAutoModel(reg, keys, 'rewrite')
    if (migratedInline) settings.set('aiInlineModel', migratedInline.id)
  }
}

// ─── Lifecycle ───

function onClickOutside(e) {
  if (ghostDropdownRef.value && !ghostDropdownRef.value.contains(e.target)) {
    ghostModelOpen.value = false
  }
}

onMounted(async () => {
  document.addEventListener('pointerdown', onClickOutside)
  if (isTauri) {
    const [reg, keys] = await Promise.all([getModelRegistry(), getAiKeyStatus()])
    registry.value = reg
    keyStatuses.value = keys
    for (const s of keys) keyStatus[s.provider] = s
    migrateLegacyAutoSettings(reg, keys)
  }
})

onUnmounted(() => {
  document.removeEventListener('pointerdown', onClickOutside)
})
</script>

<style scoped>
.key-row {
  padding: 12px 0;
  border-bottom: 1px solid var(--color-rule-light);
}
.key-row:last-of-type {
  border-bottom: none;
}

.key-info {
  display: flex;
  align-items: center;
  justify-content: space-between;
  margin-bottom: 8px;
}

.key-name-row {
  display: flex;
  align-items: center;
  gap: 8px;
}

.key-dot {
  width: 7px;
  height: 7px;
  border-radius: 50%;
  background: var(--color-ink-4);
  flex-shrink: 0;
}
.key-dot.configured {
  background: #4a9;
}

.key-name {
  font-family: var(--font-sans);
  font-size: 12px;
  font-weight: 500;
  color: var(--color-ink);
}

.key-envvar {
  font-family: var(--font-mono);
  font-size: 9px;
  color: var(--color-ink-3);
  background: var(--color-chrome-mid);
  padding: 1px 5px;
  border-radius: 3px;
  margin-left: 4px;
}

.key-preview {
  font-family: var(--font-mono);
  font-size: 10px;
  color: var(--color-ink-3);
}
.key-preview em {
  font-style: italic;
  color: var(--color-ink-3);
}

.key-input-row {
  display: flex;
  align-items: center;
  gap: 8px;
}

.key-input {
  flex: 1;
  font-family: var(--font-mono);
  font-size: 11px;
  color: var(--color-ink-2);
  background: var(--color-chrome-mid);
  border: 1px solid var(--color-rule-light);
  border-radius: 5px;
  height: 28px;
  padding: 0 10px;
  outline: none;
  transition: border-color 120ms ease;
}
.key-input:focus {
  border-color: var(--color-accent);
}

.key-save-btn {
  font-family: var(--font-sans);
  font-size: 11px;
  font-weight: 500;
  color: var(--color-accent-ink);
  background: var(--color-accent);
  border: none;
  border-radius: 5px;
  height: 28px;
  padding: 0 14px;
  flex-shrink: 0;
}
.key-save-btn:hover:not(:disabled) {
  opacity: 0.85;
}
.key-save-btn:disabled {
  opacity: 0.4;
  cursor: default;
}

.key-remove-btn {
  height: 28px;
  flex-shrink: 0;
  border: 1px solid var(--color-rule-light);
  border-radius: 5px;
  padding: 0 10px;
  color: var(--color-ink-3);
  font-family: var(--font-sans);
  font-size: 10px;
}
.key-remove-btn:hover:not(:disabled) {
  color: var(--color-ink);
  background: var(--color-chrome-mid);
}
.key-remove-btn:disabled {
  opacity: 0.4;
  cursor: default;
}

.key-message {
  font-family: var(--font-sans);
  font-size: 10px;
  margin-top: 6px;
  padding-left: 15px;
}
.key-message.success {
  color: #4a9;
}
.key-message.error {
  color: #c55;
}

.keys-footer {
  font-family: var(--font-sans);
  font-size: 10px;
  color: var(--color-ink-3);
  text-align: center;
  padding: 14px 0 4px;
}

.browser-notice {
  display: flex;
  align-items: flex-start;
  gap: 10px;
  font-family: var(--font-sans);
  font-size: 11px;
  color: var(--color-ink-3);
  background: var(--color-chrome-mid);
  border: 1px solid var(--color-rule-light);
  border-radius: 6px;
  padding: 14px;
}

.sub-row {
  padding-left: 16px;
}

.ghost-picker-trigger {
  display: inline-flex;
  align-items: center;
  gap: 4px;
  height: 28px;
  padding: 0 10px;
  border-radius: 999px;
  color: var(--color-ink-2);
  font-family: var(--font-mono);
  font-size: 12px;
  border: 1px solid var(--color-rule-light);
  background: var(--color-surface);
}
.ghost-picker-trigger:hover {
  background: var(--color-chrome-high);
}
.ghost-picker-trigger:focus-visible {
  outline: 1px solid var(--color-accent);
  outline-offset: 1px;
}
.ghost-picker-icon {
  flex-shrink: 0;
  color: var(--color-ink-3);
}
.ghost-picker-dropdown {
  position: absolute;
  top: 100%;
  right: 0;
  margin-top: 4px;
  background: var(--color-surface);
  border: 1px solid var(--color-rule);
  border-radius: 6px;
  padding: 5px;
  min-width: 228px;
  z-index: 20;
  box-shadow: 0 8px 30px rgba(0,0,0,.18);
}
.ghost-picker-option {
  display: flex;
  align-items: center;
  gap: 8px;
  width: 100%;
  padding: 7px 10px;
  border-radius: 4px;
  font-size: 12px;
  text-align: left;
}
.ghost-picker-option.group-start {
  margin-top: 4px;
  padding-top: 8px;
  border-top: 1px solid var(--color-rule-light);
}
.ghost-picker-option:hover {
  background: var(--color-chrome-high);
}
.ghost-picker-option:focus-visible {
  outline: 1px solid var(--color-accent);
  outline-offset: -1px;
}
.ghost-picker-option.selected {
  background: var(--color-accent-soft);
  color: var(--color-accent);
  font-weight: 600;
}
.ghost-picker-option:disabled {
  opacity: 0.4;
  cursor: default;
}
.ghost-picker-option:disabled:hover {
  background: transparent;
}
.ghost-option-name {
  font-family: var(--font-mono);
  flex-shrink: 0;
}
.ghost-option-tag {
  margin-left: auto;
  font-family: var(--font-sans);
  font-size: 9px;
  font-weight: 500;
  color: var(--color-ink-3);
}
.ghost-option-icon {
  flex-shrink: 0;
  color: var(--color-ink-3);
}

.settings-model-picker :deep(.picker-trigger) {
  border: 1px solid var(--color-rule-light);
  background: var(--color-surface);
}
.settings-model-picker :deep(.picker-trigger:hover) {
  background: var(--color-chrome-high);
}

.mt {
  margin-top: 20px;
}
</style>
