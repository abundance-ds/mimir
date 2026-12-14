<template>
  <div class="model-picker">
    <button
      ref="referenceRef"
      type="button"
      class="picker-trigger"
      :disabled="disabled"
      aria-haspopup="listbox"
      :aria-expanded="isOpen"
      :aria-label="ariaLabel"
      @click="toggle"
      @keydown="onTriggerKeydown"
    >
      <component v-if="currentProviderIcon" :is="currentProviderIcon" :size="12" class="picker-provider-icon" />
      <span class="picker-label">{{ currentLabel }}</span>
      <IconChevronDown :size="12" />
    </button>
    <div
      v-if="isOpen"
      ref="floatingRef"
      class="picker-dropdown"
      role="listbox"
      :aria-label="ariaLabel"
      :style="floatingStyles"
      @keydown="onListKeydown"
    >
      <button
        v-for="(model, index) in flatModels"
        :key="model.id"
        class="picker-option"
        :class="{ selected: model.id === activeModelId, 'group-start': model._groupStart && index > 0 }"
        :disabled="model.disabled"
        role="option"
        :aria-selected="model.id === activeModelId"
        type="button"
        @click="select(model)"
      >
        <component v-if="providerIconMap[model.provider]" :is="providerIconMap[model.provider]" :size="11" class="option-provider-icon" />
        <span class="option-name">{{ model.displayName || model.name || model.id }}</span>
        <span v-if="model.savedOnly" class="option-tag">Saved</span>
      </button>
    </div>
  </div>
</template>

<script setup>
import { computed, nextTick } from 'vue'
import { IconChevronDown } from '@tabler/icons-vue'
import { usePopover } from '../composables/usePopover.js'
import IconProviderAnthropic from '../icons/IconProviderAnthropic.vue'
import IconProviderOpenAI from '../icons/IconProviderOpenAI.vue'
import IconProviderGoogle from '../icons/IconProviderGoogle.vue'

const providerIconMap = {
  anthropic: IconProviderAnthropic,
  openai: IconProviderOpenAI,
  google: IconProviderGoogle,
}

const props = defineProps({
  modelId: String,
  selectedModel: { type: Object, default: null },
  models: { type: Array, default: () => [] },
  triggerLabel: { type: String, default: '' },
  ariaLabel: { type: String, default: 'AI model' },
  disabled: Boolean,
})
const emit = defineEmits(['update:modelId'])

const { referenceRef, floatingRef, floatingStyles, isOpen, toggle, close } = usePopover()

const activeModelId = computed(() => props.selectedModel?.id || props.modelId || '')

const currentModel = computed(() => props.selectedModel || props.models.find((item) => item.id === activeModelId.value))

const currentLabel = computed(() => (
  props.triggerLabel
  || currentModel.value?.displayName
  || currentModel.value?.name
  || activeModelId.value
  || 'Model'
))

const currentProviderIcon = computed(() => {
  return providerIconMap[currentModel.value?.provider] || null
})

const flatModels = computed(() => {
  const savedOnly = props.models.filter((model) => model.savedOnly)
  const current = props.models.filter((model) => !model.savedOnly)
  const providerOrder = ['anthropic', 'google', 'openai']
  const grouped = providerOrder.flatMap((provider) =>
    current.filter((model) => model.provider === provider),
  )
  const other = current.filter((model) => !providerOrder.includes(model.provider))
  let lastProvider = null
  const currentItems = [...grouped, ...other].map((model, index) => {
    const groupStart = (index === 0 && savedOnly.length > 0)
      || (lastProvider !== null && model.provider !== lastProvider)
    lastProvider = model.provider
    return { ...model, _groupStart: groupStart }
  })
  const savedItems = savedOnly.map((model) => ({ ...model, _groupStart: false }))
  return [...savedItems, ...currentItems]
})

function enabledOptions() {
  if (!floatingRef.value) return []
  return Array.from(floatingRef.value.querySelectorAll('.picker-option:not(:disabled)'))
}

function focusOption(index) {
  const options = enabledOptions()
  if (!options.length) return
  const clamped = ((index % options.length) + options.length) % options.length
  options[clamped]?.focus()
}

function onTriggerKeydown(event) {
  if (event.key === 'ArrowDown' || event.key === 'ArrowUp') {
    event.preventDefault()
    if (!isOpen.value) toggle()
    nextTick(() => {
      const options = enabledOptions()
      const currentIndex = options.findIndex((element) => element.getAttribute('aria-selected') === 'true')
      if (currentIndex >= 0) focusOption(currentIndex)
      else focusOption(event.key === 'ArrowUp' ? options.length - 1 : 0)
    })
  } else if (event.key === 'Escape' && isOpen.value) {
    event.preventDefault()
    close()
  }
}

function onListKeydown(event) {
  const options = enabledOptions()
  if (event.key === 'Escape') {
    event.preventDefault()
    event.stopPropagation()
    close()
    referenceRef.value?.focus()
    return
  }
  if (event.key === 'Tab') {
    close()
    return
  }
  if (!options.length) return
  const currentIndex = options.indexOf(document.activeElement)
  if (event.key === 'ArrowDown') {
    event.preventDefault()
    focusOption(currentIndex < 0 ? 0 : currentIndex + 1)
  } else if (event.key === 'ArrowUp') {
    event.preventDefault()
    focusOption(currentIndex < 0 ? options.length - 1 : currentIndex - 1)
  } else if (event.key === 'Home') {
    event.preventDefault()
    focusOption(0)
  } else if (event.key === 'End') {
    event.preventDefault()
    focusOption(options.length - 1)
  }
}

function select(model) {
  if (model.disabled) return
  emit('update:modelId', model.id)
  close()
  referenceRef.value?.focus()
}
</script>

<style scoped>
.model-picker { position: relative; }
.picker-trigger {
  display: inline-flex; align-items: center; gap: 4px;
  height: 28px; padding: 0 10px;
  border-radius: 999px; color: var(--color-ink-2);
  font-family: var(--font-mono); font-size: 12px;
}
.picker-trigger:hover { background: var(--color-surface); }
.picker-trigger:focus-visible { outline: 1px solid var(--color-accent); outline-offset: 1px; }
.picker-trigger:disabled { opacity: 0.4; pointer-events: none; }
.picker-dropdown {
  background: var(--color-surface); border: 1px solid var(--color-rule); border-radius: 6px;
  padding: 5px; width: 280px; z-index: 20;
  box-shadow: 0 8px 30px rgba(0,0,0,.18);
}
.picker-option {
  display: flex; align-items: center; gap: 8px; width: 100%;
  padding: 7px 10px; border-radius: 4px;
  font-size: 12px; text-align: left;
}
.picker-option.group-start { margin-top: 4px; padding-top: 8px; border-top: 1px solid var(--color-rule-light); }
.picker-option:hover { background: var(--color-chrome-high); }
.picker-option:focus-visible { outline: 1px solid var(--color-accent); outline-offset: -1px; }
.picker-option.selected { background: var(--color-accent-soft); color: var(--color-accent); font-weight: 600; }
.picker-option:disabled { opacity: 0.4; cursor: default; }
.picker-option:disabled:hover { background: transparent; }
.option-name { font-family: var(--font-mono); flex-shrink: 0; }
.option-tag {
  margin-left: auto;
  font-family: var(--font-sans);
  font-size: 9px;
  font-weight: 500;
  color: var(--color-ink-3);
}
.picker-provider-icon,
.option-provider-icon { flex-shrink: 0; color: var(--color-ink-3); }
</style>
