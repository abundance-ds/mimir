<template>
  <section :aria-label="title">
    <div class="mb-1.5 flex items-center justify-between">
      <h3 class="m-0 text-[9px] font-semibold uppercase tracking-[1.8px] text-ink-3">{{ title }}</h3>
      <span class="font-mono text-[9px] tabular-nums text-ink-4">{{ rows.length }}</span>
    </div>
    <div ref="listRoot" class="overflow-hidden border border-rule-light bg-surface">
      <article
        v-for="(row, index) in rows"
        :key="row.key"
        data-launcher-preset
        :data-launcher-key="row.key"
        class="border-b border-rule-light last:border-b-0"
        :class="{
          'launcher-drop-before': reorder.dropIndicator.value?.beforeId === row.key,
          'launcher-drop-after': reorder.dropIndicator.value?.afterId === row.key,
        }"
      >
        <div
          class="flex min-h-[48px] items-center gap-2.5 px-3 py-2"
          @pointerdown="reorder.onPointerDown($event, row.key)"
          @keydown="onRowKeydown($event, row, index)"
        >
          <span
            v-if="rows.length > 1"
            data-launcher-drag-handle
            aria-hidden="true"
            title="Drag to reorder"
            class=" -ml-1 grid w-3.5 shrink-0 cursor-grab place-items-center text-ink-4 hover:text-ink-2"
          >
            <IconGripVertical :size="13" :stroke-width="1.8" />
          </span>

          <span class="grid size-7 shrink-0 place-items-center bg-chrome-mid text-ink-2">
            <component
              :is="iconFor(row)"
              :size="15"
              :stroke-width="1.8"
              :monochrome="true"
            />
          </span>

          <button
            type="button"
            class="min-w-0 flex-1 text-left focus-visible:outline-none"
            :aria-expanded="openId === row.key"
            :aria-controls="`launcher-details-${row.key}`"
            @click="onToggleOpen(row.key)"
          >
            <span class="flex min-w-0 items-center gap-1.5">
              <strong class="truncate text-[11.5px] font-medium text-ink">{{ row.title || 'Untitled preset' }}</strong>
              <span
                v-if="agentFor(row)?.version"
                class="shrink-0 bg-chrome-mid px-1 font-mono text-[8.5px] text-ink-3"
              >
                {{ agentFor(row).version }}
              </span>
              <kbd
                v-if="shortcutFor(row)"
                :data-launcher-shortcut="row.id"
                :title="`Go to chord: ${chordPrefix} then ${shortcutFor(row)}`"
                class="shrink-0 border border-rule-light bg-chrome-mid px-1 font-mono text-[8.5px] text-ink-3"
              >
                {{ chordPrefix }} {{ shortcutFor(row) }}
              </kbd>
            </span>
            <span class="mt-0.5 flex min-w-0 items-center gap-1.5">
              <span class="truncate font-mono text-[9px]" :class="available(row) ? 'text-ink-3' : 'text-rem'">
                {{ commandLabel(row) }}
              </span>
              <span v-if="row.flagsText" class="truncate bg-chrome-mid px-1 font-mono text-[8.5px] text-ink-3">
                {{ row.flagsText }}
              </span>
            </span>
          </button>

          <div v-if="rows.length > 1" class="flex shrink-0 items-center gap-0.5" data-no-reorder>
            <button
              type="button"
              :data-launcher-move-up="row.id"
              :disabled="index === 0"
              :aria-label="`Move ${row.title || 'preset'} up`"
              title="Move up (Alt+Shift+Up)"
              class="launcher-order-button"
              @click="$emit('move', row.key, -1)"
            >
              <IconArrowUp :size="12" :stroke-width="1.9" />
            </button>
            <button
              type="button"
              :data-launcher-move-down="row.id"
              :disabled="index === rows.length - 1"
              :aria-label="`Move ${row.title || 'preset'} down`"
              title="Move down (Alt+Shift+Down)"
              class="launcher-order-button"
              @click="$emit('move', row.key, 1)"
            >
              <IconArrowDown :size="12" :stroke-width="1.9" />
            </button>
          </div>

          <span
            class="hidden shrink-0 items-center gap-1 text-[9px] sm:flex"
            :class="available(row) ? 'text-ink-4' : 'text-rem'"
          >
            <span class="size-1.5 rounded-full" :class="available(row) ? 'bg-add' : 'bg-rem'" />
            {{ available(row) ? 'Ready' : 'Not found' }}
          </span>

          <button
            type="button"
            data-no-reorder
            :data-launcher-customize="row.id"
            class="shrink-0 px-1.5 py-1 text-[9.5px] font-medium text-accent hover:bg-accent-soft focus-visible:outline-none focus-visible:ring-1 focus-visible:ring-accent"
            @click="$emit('toggleOpen', row.key)"
          >
            {{ openId === row.key ? 'Close' : 'Customise' }}
          </button>

          <button
            type="button"
            role="switch"
            data-no-reorder
            :data-launcher-enabled="row.id"
            class="launcher-switch"
            :class="{ 'launcher-switch-on': row.enabled && available(row) }"
            :aria-checked="row.enabled && available(row)"
            :aria-label="`${row.title || 'Preset'} launcher ${row.enabled && available(row) ? 'shown' : 'hidden'}`"
            :title="switchTitle(row)"
            :disabled="!available(row)"
            @click="$emit('toggleEnabled', row.key, !row.enabled)"
          >
            <span />
          </button>
        </div>

        <div
          v-if="openId === row.key"
          :id="`launcher-details-${row.key}`"
          data-no-reorder
          class="border-t border-rule-light bg-chrome-low px-3 pb-3 pt-2.5"
        >
          <label class="launcher-field mb-2.5">
            <span>Name</span>
            <input autocorrect="off" autocapitalize="off" spellcheck="false" writingsuggestions="false" v-model="row.title" data-launcher-name type="text" autocomplete="off" />
          </label>

          <PiLauncherOptions
            v-if="row.kind === 'agent' && row.agentId === 'pi'"
            v-model="row.flagsText"
            :models="piModels"
            :loading="piModelsLoading"
            :diagnostic="piModelsDiagnostic"
            class="mb-3"
            @select-model="onSelectPiModel(row, $event)"
          />

          <label class="launcher-field">
            <span>CLI flags</span>
            <input autocorrect="off" autocapitalize="off" writingsuggestions="false"
              v-model="row.flagsText"
              data-launcher-args
              type="text"
              autocomplete="off"
              spellcheck="false"
              :placeholder="flagsPlaceholder(row)"
              class="font-mono"
            />
            <small>Write flags exactly as you would in a terminal. Quotes preserve spaces.</small>
          </label>

          <div class="mt-3 flex flex-wrap items-center justify-between gap-2">
            <span>
              <span class="block text-[9px] font-semibold uppercase tracking-[0.08em] text-ink-3">Start in</span>
              <span class="mt-0.5 block text-[9px] text-ink-4">The folder this CLI session opens in</span>
            </span>
            <div class="launcher-segments" aria-label="Working directory">
              <button
                v-for="option in cwdOptions"
                :key="option.id"
                type="button"
                :class="{ active: row.cwdMode === option.id }"
                :aria-pressed="row.cwdMode === option.id"
                @click="row.cwdMode = option.id"
              >
                {{ option.label }}
              </button>
            </div>
          </div>
          <label v-if="row.cwdMode === 'custom'" class="launcher-field mt-2">
            <span>Custom folder</span>
            <input autocorrect="off" autocapitalize="off" writingsuggestions="false"
              v-model="row.cwdPath"
              type="text"
              autocomplete="off"
              spellcheck="false"
              placeholder="/absolute/path"
              class="font-mono"
            />
          </label>

          <button
            type="button"
            :data-launcher-advanced="row.id"
            class="mt-3 flex items-center gap-1 text-[9.5px] font-medium text-ink-3 hover:text-ink"
            :aria-expanded="advancedId === row.key"
            @click="$emit('toggleAdvanced', row.key)"
          >
            <IconChevronRight
              :size="12"
              :stroke-width="2"
              class="transition-transform"
              :class="{ 'rotate-90': advancedId === row.key }"
            />
            Advanced details
          </button>

          <div v-if="advancedId === row.key" class="mt-2 grid gap-2.5 border-t border-rule-light pt-3 sm:grid-cols-2">
            <label class="launcher-field">
              <span>Preset id</span>
              <input autocorrect="off" autocapitalize="off" writingsuggestions="false" v-model="row.id" data-launcher-id type="text" autocomplete="off" spellcheck="false" class="font-mono" />
              <small>Routines can refer to this stable id.</small>
            </label>
            <label class="launcher-field sm:col-span-2">
              <span>Command override</span>
              <input autocorrect="off" autocapitalize="off" writingsuggestions="false"
                v-model="row.binary"
                data-launcher-binary
                type="text"
                autocomplete="off"
                spellcheck="false"
                :placeholder="row.kind === 'agent' ? 'Use the detected command' : 'Use the default login shell'"
                class="font-mono"
              />
            </label>
            <label class="launcher-field sm:col-span-2">
              <span>Environment</span>
              <textarea autocorrect="off" autocapitalize="off" autocomplete="off" writingsuggestions="false"
                v-model="row.envText"
                data-launcher-env
                rows="2"
                spellcheck="false"
                placeholder="KEY=value"
                class="font-mono"
              />
              <small>One KEY=value entry per line.</small>
            </label>
            <div class="flex items-center justify-end sm:col-span-2">
              <button
                type="button"
                class="px-2 py-1 text-[9.5px] font-medium text-rem hover:bg-rem/10"
                @click="$emit('remove', row.key)"
              >
                Remove preset
              </button>
            </div>
          </div>
        </div>
      </article>
    </div>
  </section>
</template>

<script setup>
import { computed, ref } from 'vue'
import {
  IconArrowDown,
  IconArrowUp,
  IconChevronRight,
  IconGripVertical,
  IconMathPi,
  IconRobot,
  IconTerminal2,
} from '@tabler/icons-vue'
import { usePointerReorder } from '../../../mimir/composables/usePointerReorder.js'
import IconProviderAnthropic from '../../../shared/icons/IconProviderAnthropic.vue'
import IconProviderGoogle from '../../../shared/icons/IconProviderGoogle.vue'
import IconProviderOpenAI from '../../../shared/icons/IconProviderOpenAI.vue'
import { SHORTCUTS, shortcutKeys } from '../../shortcuts.js'
import PiLauncherOptions from './PiLauncherOptions.vue'

const props = defineProps({
  title: { type: String, required: true },
  rows: { type: Array, default: () => [] },
  agents: { type: Array, default: () => [] },
  piModels: { type: Array, default: () => [] },
  piModelsLoading: { type: Boolean, default: false },
  piModelsDiagnostic: { type: String, default: '' },
  openId: { type: String, default: '' },
  advancedId: { type: String, default: '' },
})

const emit = defineEmits(['toggleOpen', 'toggleAdvanced', 'toggleEnabled', 'remove', 'move', 'reorder'])

const listRoot = ref(null)
const reorder = usePointerReorder({
  root: listRoot,
  rowSelector: '[data-launcher-preset]',
  keyAttribute: 'data-launcher-key',
  keys: () => props.rows.map(row => row.key),
  onReorder: keys => emit('reorder', keys),
})

const chordPrefix = shortcutKeys(SHORTCUTS.find(item => item.id === 'quick-open')).join('')

const cwdOptions = [
  { id: 'workspace', label: 'Project' },
  { id: 'home', label: 'Home' },
  { id: 'custom', label: 'Custom' },
]

const shortcutByKey = computed(() => {
  const map = new Map()
  const activeRows = props.rows.filter(row => row.enabled && available(row))
  const agents = activeRows.filter(row => row.kind === 'agent')
  agents.slice(0, 9).forEach((row, index) => {
    map.set(row.key, String(index + 1))
  })
  const terminal = activeRows.find(row => row.kind === 'terminal' && row.id === 'terminal')
    || activeRows.find(row => row.kind === 'terminal')
  if (terminal) map.set(terminal.key, '0')
  return map
})

function shortcutFor(row) {
  return shortcutByKey.value.get(row.key) || ''
}

function onToggleOpen(key) {
  if (!reorder.suppressClick.value) emit('toggleOpen', key)
}

function onRowKeydown(event, row, index) {
  if (
    !event.altKey
    || !event.shiftKey
    || !['ArrowUp', 'ArrowDown'].includes(event.key)
  ) {
    return
  }
  const direction = event.key === 'ArrowDown' ? 1 : -1
  const target = index + direction
  if (target < 0 || target >= props.rows.length) return
  event.preventDefault()
  emit('move', row.key, direction)
}

function onSelectPiModel(row, entry) {
  if (!entry?.model) return
  const currentTitle = String(row.title || '').trim()
  const previousAutoTitle = entry.previousModel ? `Pi · ${entry.previousModel}` : ''
  if (
    /^Pi(\s+\d+)?$/i.test(currentTitle)
    || (previousAutoTitle && currentTitle === previousAutoTitle)
  ) {
    row.title = `Pi · ${entry.model}`
  }
}

function agentFor(row) {
  return props.agents.find(agent => agent.id === row.agentId) || null
}

function available(row) {
  return row.kind === 'terminal' || Boolean(row.binary.trim()) || Boolean(agentFor(row)?.installed)
}

function commandLabel(row) {
  if (row.binary.trim()) return row.binary.trim()
  if (row.kind === 'terminal') return 'Default login shell'
  const agent = agentFor(row)
  return agent?.installed ? (agent.binaryPath || agent.binary || row.agentId) : 'Not installed'
}

function iconFor(row) {
  if (row.kind === 'terminal') return IconTerminal2
  if (row.agentId === 'codex') return IconProviderOpenAI
  if (row.agentId === 'claude') return IconProviderAnthropic
  if (row.agentId === 'pi') return IconMathPi
  if (['gemini', 'antigravity'].includes(row.agentId)) return IconProviderGoogle
  return IconRobot
}

function flagsPlaceholder(row) {
  return {
    codex: '--model gpt-6.2-sol --full-auto',
    claude: '--dangerously-skip-permissions --verbose',
    pi: '--model openai/gpt-6.2-sol',
    gemini: '--model gemini-4-hydrogen',
    antigravity: '--effort high',
  }[row.agentId] || '--flag value'
}

function switchTitle(row) {
  if (!available(row)) return 'Install the CLI or set a command override first'
  return row.enabled ? 'Hide launcher from the sidebar' : 'Show launcher in the sidebar'
}
</script>

<style scoped>
.launcher-drop-before {
  box-shadow: inset 0 2px 0 var(--color-accent);
}
.launcher-drop-after {
  box-shadow: inset 0 -2px 0 var(--color-accent);
}
.launcher-order-button {
  display: grid;
  width: 20px;
  height: 20px;
  place-items: center;
  color: var(--color-ink-3);
}
.launcher-order-button:hover:not(:disabled) {
  background: var(--color-chrome-mid);
  color: var(--color-ink);
}
.launcher-order-button:disabled {
  opacity: 0.28;
}
.launcher-switch {
  position: relative;
  width: 32px;
  height: 18px;
  flex-shrink: 0;
  border: 1px solid var(--color-rule);
  border-radius: 999px;
  background: var(--color-chrome);
  padding: 0;
}
.launcher-switch span {
  position: absolute;
  left: 2px;
  top: 2px;
  width: 12px;
  height: 12px;
  border-radius: 999px;
  background: white;
  transition: transform 120ms ease;
}
.launcher-switch-on {
  border-color: var(--color-accent);
  background: var(--color-accent);
}
.launcher-switch-on span {
  transform: translateX(14px);
}
.launcher-switch:disabled {
  opacity: 0.35;
}
:deep(.launcher-field) {
  display: flex;
  min-width: 0;
  flex-direction: column;
  gap: 4px;
  font-size: 9px;
  font-weight: 600;
  text-transform: uppercase;
  letter-spacing: 0.08em;
  color: var(--color-ink-3);
}
:deep(.launcher-field small) {
  font-size: 9px;
  font-weight: 400;
  line-height: 1.35;
  text-transform: none;
  letter-spacing: 0;
  color: var(--color-ink-4);
}
:deep(.launcher-field input),
:deep(.launcher-field textarea) {
  width: 100%;
  border: 1px solid var(--color-rule-light);
  border-radius: 4px;
  background: var(--color-surface);
  padding: 5px 7px;
  font-size: 10px;
  font-weight: 400;
  line-height: 1.45;
  text-transform: none;
  letter-spacing: 0;
  color: var(--color-ink);
  outline: none;
}
:deep(.launcher-field input) {
  height: 28px;
}
:deep(.launcher-field textarea) {
  resize: vertical;
}
:deep(.launcher-field input:focus),
:deep(.launcher-field textarea:focus) {
  border-color: var(--color-accent);
  box-shadow: inset 0 0 0 1px var(--color-accent-soft);
}
.launcher-segments {
  display: flex;
  height: 25px;
  align-items: center;
  overflow: hidden;
  border: 1px solid var(--color-rule-light);
  border-radius: 5px;
  background: var(--color-surface);
  padding: 1px;
}
.launcher-segments button {
  height: 21px;
  padding: 0 8px;
  border-radius: 3px;
  font-size: 9px;
  color: var(--color-ink-3);
}
.launcher-segments button:hover:not(.active) {
  color: var(--color-ink);
}
.launcher-segments button.active {
  background: var(--color-chrome-high);
  font-weight: 600;
  color: var(--color-ink);
}
@media (prefers-reduced-motion: reduce) {
  .launcher-switch span,
  .transition-transform {
    transition: none;
  }
}
</style>
