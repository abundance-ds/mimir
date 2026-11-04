<template>
  <div ref="rootRef" class="grid gap-2.5 sm:grid-cols-2" data-pi-launch-options>
    <div class="launcher-field relative">
      <span>Provider</span>
      <div class="relative flex items-center">
        <input
          ref="providerInputRef"
          :value="options.provider"
          data-pi-provider
          type="text"
          role="combobox"
          aria-autocomplete="list"
          :aria-expanded="providerMenuOpen && visibleProviders.length > 0"
          :aria-controls="providerMenuOpen ? 'pi-provider-listbox' : undefined"
          :disabled="Boolean(options.error)"
          autocomplete="off"
          autocorrect="off"
          autocapitalize="off"
          spellcheck="false"
          writingsuggestions="false"
          placeholder="Automatic"
          class="font-mono pr-6"
          @focus="openProviderMenu"
          @click="openProviderMenu"
          @input="onProviderInput($event.target.value)"
          @keydown="onProviderKeydown"
        />
        <button
          v-if="providerGroups.length"
          type="button"
          tabindex="-1"
          data-pi-provider-toggle
          aria-label="Show Pi providers"
          :disabled="Boolean(options.error)"
          class="pi-combo-chevron"
          @mousedown.prevent="toggleProviderMenu"
        >
          <IconChevronDown :size="11" :class="{ 'rotate-180': providerMenuOpen }" />
        </button>
      </div>
      <div
        v-if="providerMenuOpen && (visibleProviders.length > 0 || !providerDirtyFilter)"
        id="pi-provider-listbox"
        data-pi-provider-menu
        role="listbox"
        aria-label="Pi providers"
        class="pi-combo-menu"
      >
        <button
          v-if="!providerDirtyFilter"
          type="button"
          role="option"
          data-pi-provider-option=""
          :aria-selected="!options.provider"
          class="pi-combo-option"
          :class="{ 'pi-combo-option-active': providerActiveIndex === 0 }"
          @mouseenter="providerActiveIndex = 0"
          @mousedown.prevent="chooseProvider('')"
        >
          <span class="pi-combo-check" :class="{ 'opacity-100': !options.provider }">
            <IconCheck :size="10" />
          </span>
          <span class="min-w-0 flex-1 truncate font-sans">Automatic</span>
          <span class="pi-combo-meta">All providers</span>
        </button>
        <button
          v-for="(group, index) in visibleProviders"
          :key="group.provider"
          type="button"
          role="option"
          :data-pi-provider-option="group.provider"
          :aria-selected="options.provider === group.provider"
          class="pi-combo-option"
          :class="{
            'pi-combo-option-active': providerActiveIndex === (providerDirtyFilter ? index : index + 1),
          }"
          @mouseenter="providerActiveIndex = providerDirtyFilter ? index : index + 1"
          @mousedown.prevent="chooseProvider(group.provider)"
        >
          <span class="pi-combo-check" :class="{ 'opacity-100': options.provider === group.provider }">
            <IconCheck :size="10" />
          </span>
          <span class="min-w-0 flex-1 truncate font-mono">{{ group.provider }}</span>
          <span class="pi-combo-meta">{{ group.count }} {{ group.count === 1 ? 'model' : 'models' }}</span>
        </button>
      </div>
      <small>
        {{ providerGroups.length ? `${providerGroups.length} authenticated ${providerGroups.length === 1 ? 'provider' : 'providers'} ready.` : 'Optional. Pick or type a Pi provider.' }}
      </small>
    </div>

    <div class="launcher-field relative">
      <span>Model</span>
      <div class="relative flex items-center">
        <input
          ref="modelInputRef"
          :value="options.model"
          data-pi-model
          type="text"
          role="combobox"
          aria-autocomplete="list"
          :aria-expanded="modelMenuOpen && visibleModels.length > 0"
          :aria-controls="modelMenuOpen ? 'pi-model-listbox' : undefined"
          :disabled="Boolean(options.error)"
          autocomplete="off"
          autocorrect="off"
          autocapitalize="off"
          spellcheck="false"
          writingsuggestions="false"
          placeholder="Pi default"
          class="font-mono pr-6"
          @focus="openModelMenu"
          @click="openModelMenu"
          @input="onModelInput($event.target.value)"
          @keydown="onModelKeydown"
        />
        <button
          v-if="models.length"
          type="button"
          tabindex="-1"
          data-pi-model-toggle
          aria-label="Show Pi models"
          :disabled="Boolean(options.error)"
          class="pi-combo-chevron"
          @mousedown.prevent="toggleModelMenu"
        >
          <IconChevronDown :size="11" :class="{ 'rotate-180': modelMenuOpen }" />
        </button>
      </div>
      <div
        v-if="modelMenuOpen && (visibleModels.length > 0 || (!modelDirtyFilter && models.length > 0))"
        id="pi-model-listbox"
        data-pi-model-menu
        role="listbox"
        aria-label="Pi models"
        class="pi-combo-menu"
      >
        <button
          v-if="!modelDirtyFilter"
          type="button"
          role="option"
          data-pi-model-option=""
          :aria-selected="!options.model"
          class="pi-combo-option"
          :class="{ 'pi-combo-option-active': modelActiveIndex === 0 }"
          @mouseenter="modelActiveIndex = 0"
          @mousedown.prevent="chooseDefaultModel"
        >
          <span class="pi-combo-check" :class="{ 'opacity-100': !options.model }">
            <IconCheck :size="10" />
          </span>
          <span class="min-w-0 flex-1 truncate font-sans">Pi default</span>
          <span class="pi-combo-meta">Session default</span>
        </button>
        <button
          v-for="(entry, index) in visibleModels"
          :key="`${entry.provider}/${entry.model}`"
          type="button"
          role="option"
          :data-pi-model-option="`${entry.provider}/${entry.model}`"
          :aria-selected="isSelectedModel(entry)"
          class="pi-combo-option"
          :class="{
            'pi-combo-option-active': modelActiveIndex === (modelDirtyFilter ? index : index + 1),
          }"
          @mouseenter="modelActiveIndex = modelDirtyFilter ? index : index + 1"
          @mousedown.prevent="chooseModel(entry)"
        >
          <span class="pi-combo-check" :class="{ 'opacity-100': isSelectedModel(entry) }">
            <IconCheck :size="10" />
          </span>
          <span class="min-w-0 flex-1 truncate font-mono">
            <span v-if="!hasKnownProviderFilter" class="text-ink-3">{{ entry.provider }}/</span>{{ entry.model }}
          </span>
          <span class="pi-combo-meta">
            {{ entry.context }}<template v-if="entry.thinking"> · thinking</template>
          </span>
        </button>
      </div>
      <small data-pi-model-caption>{{ modelCaption }}</small>
    </div>

    <div class="launcher-field sm:col-span-2">
      <span>Thinking</span>
      <GraphSelect
        :model-value="options.thinking"
        :options="thinkingOptions"
        :disabled="Boolean(options.error)"
        aria-label="Pi thinking level"
        data-pi-thinking
        @update:model-value="update('thinking', $event)"
      />
      <small>
        {{ matchedCatalogModel && !matchedCatalogModel.thinking ? 'Selected model reports no thinking support in Pi.' : 'Used for new launches. Available levels depend on the model.' }}
      </small>
    </div>
    <p v-if="options.error" role="status" class="text-[10px] text-rem sm:col-span-2">
      Finish the CLI flags below to edit Pi options.
    </p>
  </div>
</template>

<script setup>
import { computed, onMounted, onUnmounted, ref } from 'vue'
import { IconCheck, IconChevronDown } from '@tabler/icons-vue'
import GraphSelect from '../../../mimir/apps/business-graph/GraphSelect.vue'
import {
  PI_THINKING_LEVELS,
  filterPiModels,
  findPiCatalogModel,
  groupPiModelsByProvider,
  readPiLauncherOptions,
  setPiLauncherModelSelection,
  setPiLauncherOption,
} from './piLauncherOptions.js'

const props = defineProps({
  modelValue: { type: String, default: '' },
  models: { type: Array, default: () => [] },
  loading: { type: Boolean, default: false },
  diagnostic: { type: String, default: '' },
})
const emit = defineEmits(['update:modelValue', 'select-model'])

const rootRef = ref(null)
const providerInputRef = ref(null)
const modelInputRef = ref(null)
const providerMenuOpen = ref(false)
const modelMenuOpen = ref(false)
const providerDirtyFilter = ref(false)
const modelDirtyFilter = ref(false)
const providerActiveIndex = ref(0)
const modelActiveIndex = ref(0)

const options = computed(() => readPiLauncherOptions(props.modelValue))
const providerGroups = computed(() => groupPiModelsByProvider(props.models))
const hasKnownProviderFilter = computed(() => {
  const provider = String(options.value.provider || '').trim().toLowerCase()
  return Boolean(provider) && providerGroups.value.some(group => group.provider.toLowerCase() === provider)
})
const visibleProviders = computed(() => {
  if (!providerDirtyFilter.value) return providerGroups.value
  const term = String(options.value.provider || '').trim().toLowerCase()
  if (!term) return providerGroups.value
  return providerGroups.value.filter(group => group.provider.toLowerCase().includes(term))
})
const visibleModels = computed(() => filterPiModels(props.models, {
  provider: options.value.provider,
  query: modelDirtyFilter.value ? options.value.model : '',
}))
const matchedCatalogModel = computed(() => findPiCatalogModel(props.models, options.value))
const modelCaption = computed(() => {
  if (matchedCatalogModel.value) {
    const parts = [
      matchedCatalogModel.value.provider,
      `${matchedCatalogModel.value.context} ctx`,
      `${matchedCatalogModel.value.maxOut} out`,
      matchedCatalogModel.value.thinking ? 'thinking' : 'no thinking',
    ]
    if (matchedCatalogModel.value.images) parts.push('images')
    return parts.join(' · ')
  }
  if (props.loading) return 'Loading authenticated models from Pi…'
  if (props.diagnostic && !props.models.length) return props.diagnostic
  return 'Pick an authenticated model or type a model ID.'
})
const thinkingOptions = computed(() => [
  { value: '', label: 'Pi default' },
  ...PI_THINKING_LEVELS.map(value => ({ value, label: value === 'xhigh' ? 'Extra high' : `${value[0].toUpperCase()}${value.slice(1)}` })),
  ...(!PI_THINKING_LEVELS.includes(options.value.thinking) && options.value.thinking
    ? [{ value: options.value.thinking, label: options.value.thinking }]
    : []),
])

onMounted(() => document.addEventListener('pointerdown', onDocumentPointerDown))
onUnmounted(() => document.removeEventListener('pointerdown', onDocumentPointerDown))

function onDocumentPointerDown(event) {
  if (rootRef.value?.contains(event.target)) return
  providerMenuOpen.value = false
  modelMenuOpen.value = false
}

function openProviderMenu() {
  if (options.value.error || !providerGroups.value.length) return
  providerDirtyFilter.value = false
  providerMenuOpen.value = true
  modelMenuOpen.value = false
  const index = providerGroups.value.findIndex(group => group.provider === options.value.provider)
  providerActiveIndex.value = index >= 0 ? index + 1 : 0
}

function toggleProviderMenu() {
  if (providerMenuOpen.value) {
    providerMenuOpen.value = false
    return
  }
  providerInputRef.value?.focus()
  openProviderMenu()
}

function openModelMenu() {
  if (options.value.error || !props.models.length) return
  modelDirtyFilter.value = false
  modelMenuOpen.value = true
  providerMenuOpen.value = false
  const index = visibleModels.value.findIndex(entry => isSelectedModel(entry))
  modelActiveIndex.value = index >= 0 ? index + 1 : 0
}

function toggleModelMenu() {
  if (modelMenuOpen.value) {
    modelMenuOpen.value = false
    return
  }
  modelInputRef.value?.focus()
  openModelMenu()
}

function onProviderInput(value) {
  providerDirtyFilter.value = true
  providerMenuOpen.value = providerGroups.value.length > 0
  providerActiveIndex.value = 0
  update('provider', value)
}

function onModelInput(value) {
  modelDirtyFilter.value = true
  modelMenuOpen.value = props.models.length > 0
  modelActiveIndex.value = 0
  update('model', value)
}

function chooseProvider(provider) {
  if (options.value.error) return
  const previousModel = options.value.model
  providerMenuOpen.value = false
  providerDirtyFilter.value = false
  if (!provider) {
    update('provider', '')
    return
  }
  const group = providerGroups.value.find(candidate => candidate.provider === provider)
  const modelInProvider = group?.models.some(entry => entry.model === options.value.model)
  if (group && !modelInProvider) {
    const nextModel = group.defaultModel
    emit(
      'update:modelValue',
      setPiLauncherModelSelection(props.modelValue, { provider, model: nextModel }),
    )
    const entry = group.models.find(candidate => candidate.model === nextModel) || { provider, model: nextModel }
    emit('select-model', { ...entry, previousModel })
    return
  }
  update('provider', provider)
}

function chooseDefaultModel() {
  if (options.value.error) return
  modelMenuOpen.value = false
  modelDirtyFilter.value = false
  emit('update:modelValue', setPiLauncherModelSelection(props.modelValue, { provider: '', model: '' }))
}

function chooseModel(entry) {
  if (options.value.error || !entry) return
  const previousModel = options.value.model
  modelMenuOpen.value = false
  modelDirtyFilter.value = false
  emit(
    'update:modelValue',
    setPiLauncherModelSelection(props.modelValue, {
      provider: entry.provider,
      model: entry.model,
    }),
  )
  emit('select-model', { ...entry, previousModel })
}

function isSelectedModel(entry) {
  if (!entry) return false
  if (options.value.provider) {
    return options.value.provider === entry.provider && options.value.model === entry.model
  }
  return options.value.model === entry.model || options.value.model === `${entry.provider}/${entry.model}`
}

function onProviderKeydown(event) {
  const count = (providerDirtyFilter.value ? 0 : 1) + visibleProviders.value.length
  if (event.key === 'Escape' && providerMenuOpen.value) {
    event.preventDefault()
    event.stopPropagation()
    providerMenuOpen.value = false
    return
  }
  if (event.key === 'ArrowDown' || event.key === 'ArrowUp') {
    if (!providerGroups.value.length) return
    event.preventDefault()
    if (!providerMenuOpen.value) {
      openProviderMenu()
      return
    }
    if (count > 0) {
      providerActiveIndex.value = (providerActiveIndex.value + (event.key === 'ArrowDown' ? 1 : -1) + count) % count
    }
    return
  }
  if (event.key === 'Enter' && providerMenuOpen.value && count > 0) {
    event.preventDefault()
    if (!providerDirtyFilter.value && providerActiveIndex.value === 0) {
      chooseProvider('')
      return
    }
    const index = providerDirtyFilter.value ? providerActiveIndex.value : providerActiveIndex.value - 1
    const group = visibleProviders.value[index]
    if (group) chooseProvider(group.provider)
  }
}

function onModelKeydown(event) {
  const count = (modelDirtyFilter.value ? 0 : 1) + visibleModels.value.length
  if (event.key === 'Escape' && modelMenuOpen.value) {
    event.preventDefault()
    event.stopPropagation()
    modelMenuOpen.value = false
    return
  }
  if (event.key === 'ArrowDown' || event.key === 'ArrowUp') {
    if (!props.models.length) return
    event.preventDefault()
    if (!modelMenuOpen.value) {
      openModelMenu()
      return
    }
    if (count > 0) {
      modelActiveIndex.value = (modelActiveIndex.value + (event.key === 'ArrowDown' ? 1 : -1) + count) % count
    }
    return
  }
  if (event.key === 'Enter' && modelMenuOpen.value && count > 0) {
    event.preventDefault()
    if (!modelDirtyFilter.value && modelActiveIndex.value === 0) {
      chooseDefaultModel()
      return
    }
    const index = modelDirtyFilter.value ? modelActiveIndex.value : modelActiveIndex.value - 1
    const entry = visibleModels.value[index]
    if (entry) chooseModel(entry)
  }
}

function update(name, value) {
  if (options.value.error) return
  emit('update:modelValue', setPiLauncherOption(props.modelValue, name, value))
}
</script>

<style scoped>
.pi-combo-chevron {
  position: absolute;
  right: 4px;
  display: grid;
  width: 20px;
  height: 20px;
  place-items: center;
  color: var(--color-ink-3);
}
.pi-combo-chevron:hover:not(:disabled) {
  color: var(--color-ink);
}
.pi-combo-menu {
  position: absolute;
  left: 0;
  right: 0;
  top: 46px;
  z-index: 40;
  max-height: 216px;
  overflow-y: auto;
  border: 1px solid var(--color-rule);
  background: var(--color-surface);
  padding: 2px;
  box-shadow: 0 8px 24px rgba(0, 0, 0, 0.16);
}
.pi-combo-option {
  display: flex;
  width: 100%;
  min-width: 0;
  align-items: center;
  gap: 6px;
  padding: 5px 6px;
  text-align: left;
  font-size: 10px;
  font-weight: 400;
  text-transform: none;
  letter-spacing: 0;
  color: var(--color-ink);
}
.pi-combo-option:hover,
.pi-combo-option-active {
  background: var(--color-accent-soft);
}
.pi-combo-check {
  display: grid;
  width: 12px;
  height: 12px;
  flex-shrink: 0;
  place-items: center;
  color: var(--color-accent);
  opacity: 0;
}
.pi-combo-meta {
  flex-shrink: 0;
  font-family: var(--font-mono);
  font-size: 8.5px;
  color: var(--color-ink-3);
}
</style>
