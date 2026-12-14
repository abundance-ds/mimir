<template>
  <div
    :data-file-row="entry.path"
    :data-file-depth="row.depth"
    :data-file-drop-target="dropTarget ? '' : undefined"
    role="treeitem"
    :aria-level="row.depth + 1"
    :aria-expanded="entry.isDirectory ? String(row.expanded) : undefined"
    :aria-selected="selected"
    class="files-ledger-grid group relative grid w-full min-w-[248px] items-center"
    :class="[
      row.secondary ? 'h-9' : 'h-7',
      compact ? 'compact-file-row' : '',
      showAge ? 'with-file-age' : '',
      selected ? (compact ? 'bg-chrome-high text-ink' : 'bg-accent-soft text-ink') : (compact ? 'text-ink-2 hover:bg-chrome-mid' : 'text-ink-2 hover:bg-chrome-high'),
      dropTarget ? 'bg-accent-soft ring-1 ring-inset ring-accent' : '',
      dragSource ? 'opacity-45' : '',
    ]"
    @contextmenu.prevent="$emit('context', row, $event)"
    @click="select"
    @dblclick.prevent="activate"
  >
    <span
      v-for="guide in indentDepth"
      :key="guide"
      aria-hidden="true"
      class="pointer-events-none absolute inset-y-0 w-px"
      :class="compact ? 'bg-rule' : 'bg-rule-light'"
      :style="{ left: `calc(10px + ${guide - 1} * var(--file-indent))` }"
    />
    <span
      v-if="ancestry && !compact"
      aria-hidden="true"
      class="pointer-events-none absolute inset-y-0 w-px bg-accent/55"
      :style="{ left: `calc(10px + ${Math.max(indentDepth - 1, 0)} * var(--file-indent))` }"
    />

    <form
      v-if="editing"
      class="flex h-full min-w-0 flex-1 items-center"
      :style="{ paddingLeft: `calc(7px + ${indentDepth} * var(--file-indent))` }"
      @click.stop
      @dblclick.stop
      @submit.prevent="$emit('commit-edit')"
    >
      <span class="grid size-5 shrink-0 place-items-center text-ink-3">
        <IconFolderPlus v-if="editKind === 'folder'" :size="14" :stroke-width="1.7" />
        <IconFilePlus v-else :size="14" :stroke-width="1.7" />
      </span>
      <input writingsuggestions="false"
        data-files-inline-name
        :value="editDraft"
        :placeholder="editKind === 'folder' ? 'folder-name' : 'file-name.md'"
        class="mr-2 h-6 min-w-28 flex-1 border border-accent bg-surface px-1.5 font-mono text-[12px] text-ink outline-none"
        autocomplete="off"
        autocapitalize="off"
        autocorrect="off"
        spellcheck="false"
        @input="$emit('update:editDraft', $event.target.value)"
        @keydown.enter="commitOnEnter"
        @keydown.esc="cancelOnEscape"
        @blur="commitOnBlur"
      />
    </form>

    <button
      v-else
      type="button"
      class="flex h-full min-w-0 items-center text-left outline-none focus-visible:ring-1 focus-visible:ring-inset focus-visible:ring-accent"
      :style="{ paddingLeft: `calc(4px + ${indentDepth} * var(--file-indent))` }"
      :title="entryTitle"
      :aria-label="entryAriaLabel"
    >
      <span class="file-disclosure grid size-5 shrink-0 place-items-center text-ink-4">
        <IconLoader2
          v-if="row.loading"
          :size="12"
          :stroke-width="1.8"
          class="motion-safe:animate-spin"
        />
        <IconChevronDown
          v-else-if="entry.isDirectory && row.expanded"
          :size="12"
          :stroke-width="2"
        />
        <IconChevronRight
          v-else-if="entry.isDirectory"
          :size="12"
          :stroke-width="2"
        />
      </span>
      <component
        :is="entryIcon"
        :size="15"
        :stroke-width="1.65"
        class="mr-1.5 shrink-0"
        :class="[iconClass, { 'file-folder-icon': entry.isDirectory }]"
      />
      <span class="min-w-0 flex-1" :class="{ 'file-label': nameParts }">
        <span
          data-file-name
          class="block truncate text-[12px]"
          :class="{
            'file-name-parts': nameParts,
            'long-extension': nameParts && nameParts.extension.length > 5,
            'font-medium': entry.isDirectory,
            'font-semibold text-ink': active,
          }"
        >
          <template v-if="nameParts">
            <span class="file-stem min-w-0 truncate">
              <span class="min-w-0 truncate">{{ nameParts.prefix }}</span>
              <span class="shrink-0">{{ nameParts.tail }}</span>
            </span>
            <span class="file-extension shrink-0">{{ nameParts.extension }}</span>
          </template>
          <template v-else>{{ entry.name }}</template>
        </span>
        <span
          v-if="row.secondary"
          class="block truncate font-mono text-[9px] leading-3 text-ink-4"
        >
          {{ secondaryPath }}
        </span>
      </span>
      <span
        v-if="row.missing"
        class="mr-2 shrink-0 font-mono text-[9px] uppercase tracking-[0.08em] text-rem"
      >
        Missing
      </span>
    </button>

    <span
      v-if="!compact"
      data-file-kind
      class="files-ledger-kind min-w-0 truncate px-1 font-mono text-[9px] text-ink-3"
      :title="kindDisplay"
    >
      {{ kindDisplay }}
    </span>

    <span
      data-file-git
      class="truncate px-1 text-right font-mono text-[9px] font-semibold tabular-nums"
      :class="gitClass"
      :title="gitTitle"
      :aria-label="gitTitle || 'No Git change'"
    >
      {{ gitDisplay || (compact ? '' : '—') }}
    </span>

    <time
      v-if="!compact || showAge"
      data-file-modified
      class="text-right font-mono tabular-nums text-ink-3"
      :class="compact ? 'order-last text-[10px]' : 'files-ledger-modified px-1 text-[9px]'"
      :datetime="dateTime || undefined"
      :title="compact && !dateTime ? undefined : modifiedTitle"
    >
      {{ compact ? modifiedAge : modifiedDisplay }}
    </time>

    <span
      v-if="!compact"
      data-file-size
      class="files-ledger-size px-1 text-right font-mono text-[9px] tabular-nums text-ink-3"
    >
      {{ sizeDisplay }}
    </span>

    <span v-if="compact" class="grid w-4 place-items-center text-ink-3" aria-hidden="true">
      <IconStarFilled v-if="favorite && showFavoriteMarker && !editing" data-file-favorite-marker :size="10" />
    </span>
    <button
      v-else-if="!editing"
      type="button"
      data-file-favorite
      :aria-label="favorite ? `Remove ${entry.name} from Favorites` : row.missing ? `${entry.name} is missing` : `Add ${entry.name} to Favorites`"
      :title="favorite ? 'Remove from Favorites' : row.missing ? 'Missing files cannot be added to Favorites' : 'Add to Favorites'"
      :disabled="row.missing && !favorite"
      class="grid size-7 place-items-center outline-none hover:bg-chrome hover:text-ink focus-visible:ring-1 focus-visible:ring-accent disabled:opacity-40 disabled:hover:bg-transparent disabled:hover:text-ink-4"
      :class="favorite ? 'text-accent' : 'text-ink-4'"
      @click.stop="$emit('favorite', row)"
    >
      <IconStarFilled v-if="favorite" :size="12" />
      <IconStar v-else :size="13" :stroke-width="1.7" />
    </button>
    <span v-else aria-hidden="true" />
  </div>
</template>

<script setup>
import { computed } from 'vue'
import { relativeTime } from '../../shared/time.js'
import {
  IconBraces,
  IconChevronDown,
  IconChevronRight,
  IconCode,
  IconFile,
  IconFileCode,
  IconFilePlus,
  IconFileText,
  IconFileTypePdf,
  IconFolder,
  IconFolderPlus,
  IconJson,
  IconLoader2,
  IconMarkdown,
  IconPhoto,
  IconStar,
  IconStarFilled,
} from '@tabler/icons-vue'
import {
  formatFileSize,
  formatModifiedTime,
  fileKind,
  gitLabel,
  gitMark,
  modifiedDateTime,
  splitFileName,
} from '../files/fileLedger.js'

const props = defineProps({
  compact: Boolean,
  indentDepth: { type: Number, required: true },
  modifiedNow: { type: Number, default: null },
  showFavoriteMarker: { type: Boolean, default: true },
  row: { type: Object, required: true },
  selected: { type: Boolean, default: false },
  active: { type: Boolean, default: false },
  ancestry: { type: Boolean, default: false },
  favorite: { type: Boolean, default: false },
  dropTarget: { type: Boolean, default: false },
  dragSource: { type: Boolean, default: false },
  editing: { type: Boolean, default: false },
  editKind: { type: String, default: 'file' },
  editDraft: { type: String, default: '' },
})

const emit = defineEmits([
  'select',
  'activate',
  'toggle',
  'favorite',
  'context',
  'commit-edit',
  'cancel-edit',
  'update:editDraft',
])

const entry = computed(() => props.row.entry)
const nameParts = computed(() => (
  props.compact && !entry.value.isDirectory ? splitFileName(entry.value.name) : null
))
const extension = computed(() => (
  String(entry.value.name || '').split('.').at(-1)?.toLowerCase() || ''
))
const entryIcon = computed(() => {
  if (entry.value.isDirectory) return IconFolder
  if (entry.value.openBehavior === 'pdf' || extension.value === 'pdf') return IconFileTypePdf
  if (['png', 'jpg', 'jpeg', 'gif', 'webp', 'svg', 'bmp'].includes(extension.value)) return IconPhoto
  if (['md', 'markdown', 'mdown', 'mkd'].includes(extension.value)) return IconMarkdown
  if (['json', 'jsonc'].includes(extension.value)) return IconJson
  if (['js', 'jsx', 'ts', 'tsx', 'vue', 'rs', 'py', 'go', 'java', 'c', 'cpp'].includes(extension.value)) return IconFileCode
  if (['css', 'scss', 'html', 'xml', 'yaml', 'yml', 'toml', 'sql'].includes(extension.value)) return IconCode
  if (entry.value.textReadable !== false) return IconFileText
  if (['lock', 'map'].includes(extension.value)) return IconBraces
  return IconFile
})
const iconClass = computed(() => {
  if (props.compact) return props.active || (entry.value.isDirectory && props.row.expanded) ? 'text-ink-2' : 'text-ink-3'
  if (entry.value.isDirectory) return props.row.expanded ? 'text-accent' : 'text-ink-3'
  if (entry.value.openBehavior === 'pdf' || extension.value === 'pdf') return 'text-rem'
  return props.active ? 'text-accent' : 'text-ink-3'
})
const kindDisplay = computed(() => fileKind(entry.value))
const showAge = computed(() => props.compact && props.modifiedNow !== null)
const dateTime = computed(() => (
  props.compact && (entry.value.isDirectory || props.row.missing) ? '' : modifiedDateTime(entry.value.mtime)
))
const modifiedAge = computed(() => (
  dateTime.value ? relativeTime(Number(entry.value.mtime), props.modifiedNow, { compact: true }) : ''
))
const modifiedDisplay = computed(() => (
  entry.value.isDirectory ? '—' : formatModifiedTime(entry.value.mtime)
))
const modifiedTitle = computed(() => (
  dateTime.value ? `Modified ${new Date(dateTime.value).toLocaleString()}` : 'Modification time unavailable'
))
const entryTitle = computed(() => {
  const path = entry.value.relativePath || entry.value.name
  return props.compact && dateTime.value ? `${path}\n${modifiedTitle.value}` : path
})
const sizeDisplay = computed(() => (
  entry.value.isDirectory ? '—' : formatFileSize(entry.value.size)
))
const secondaryPath = computed(() => {
  const value = String(entry.value.relativePath || '')
  const index = value.lastIndexOf('/')
  return index < 0 ? 'workspace' : value.slice(0, index)
})
const gitDisplay = computed(() => (
  entry.value.isDirectory
    ? (props.row.gitCount ? String(props.row.gitCount) : gitMark(props.row.gitStatus))
    : gitMark(props.row.gitStatus)
))
const gitTitle = computed(() => (
  entry.value.isDirectory && props.row.gitCount
    ? `${props.row.gitCount} changed ${props.row.gitCount === 1 ? 'file' : 'files'} inside`
    : gitLabel(props.row.gitStatus)
))
const gitClass = computed(() => props.compact && (entry.value.isDirectory || props.row.gitStatus === 'modified') ? 'text-ink-4' : ({
  new: 'text-add',
  modified: 'text-accent',
  deleted: 'text-rem',
  renamed: 'text-ink-3',
  excluded: 'text-ink-4',
}[props.row.gitStatus] || (props.row.gitCount ? 'text-accent' : 'text-ink-4')))
const entryAriaLabel = computed(() => {
  const parts = [entry.value.name]
  if (props.row.missing) parts.push('Missing')
  if (props.favorite) parts.push('Favorite')
  parts.push(kindDisplay.value)
  if (gitTitle.value) parts.push(gitTitle.value)
  if (!entry.value.isDirectory) {
    parts.push(`Modified ${modifiedDisplay.value}`)
    parts.push(sizeDisplay.value)
  }
  return parts.join(', ')
})

// The name field sits inside the tree, so Enter must commit here and stop:
// left to bubble, the tree keyboard handler cancels the implicit submit and
// opens the row it has focus on instead. An Enter that closes an IME
// composition is the input method speaking, not the user confirming a name.
function commitOnEnter(event) {
  if (event.isComposing || event.keyCode === 229) return
  event.preventDefault()
  event.stopPropagation()
  if (event.repeat) return
  emit('commit-edit')
}

function cancelOnEscape(event) {
  if (event.isComposing || event.keyCode === 229) return
  event.preventDefault()
  event.stopPropagation()
  emit('cancel-edit')
}

// Moving focus away confirms the name, as in the Finder. But the field also
// loses focus for reasons the user did not decide: another application takes
// the window, the Activity surface behind it turns invisible, or the virtual
// row window drops the row. Those keep the draft, which lives in the panel and
// returns with the field.
function commitOnBlur(event) {
  const field = event.target
  if (!document.hasFocus()) return
  if (!field.isConnected) return
  if (field.checkVisibility && !field.checkVisibility({ visibilityProperty: true })) return
  emit('commit-edit')
}

function select(event) {
  // WebKit does not focus buttons on click. Keep keys in Files while a
  // preview opens, including clicks on a row's metadata or folder name.
  event.currentTarget.querySelector('button')?.focus({ preventScroll: true })
  if (entry.value.isDirectory) emit('toggle', props.row)
  else emit('select', event)
}

function activate() {
  if (entry.value.isDirectory) emit('toggle', props.row)
  else emit('activate', props.row)
}
</script>

<style scoped>
.files-ledger-grid {
  --file-indent: 17px;
  grid-template-columns: minmax(180px, 1fr) 86px 40px 112px 60px 28px;
}

@container files (max-width: 539px) {
  .files-ledger-grid {
    grid-template-columns: minmax(180px, 1fr) 40px 112px 60px 28px;
  }

  .files-ledger-kind {
    display: none;
  }
}

@container files (max-width: 479px) {
  .files-ledger-grid {
    grid-template-columns: minmax(180px, 1fr) 40px 112px 28px;
  }

  .files-ledger-size {
    display: none;
  }
}

@container files (max-width: 399px) {
  .files-ledger-grid {
    grid-template-columns: minmax(180px, 1fr) 40px 28px;
  }

  .files-ledger-modified {
    display: none;
  }
}

.compact-file-row.files-ledger-grid {
  --file-indent: 12px;
  grid-template-columns: minmax(0, 1fr) 32px 16px;
  min-width: 0;
  overflow: hidden;
  padding-right: 2px;
}

.compact-file-row input { min-width: 0; }

.compact-file-row.with-file-age {
  grid-template-columns: minmax(0, 1fr) 28px 16px 28px;
  padding-right: 0.75rem;
}

@container files (max-width: 191px) {
  .compact-file-row.files-ledger-grid {
    --file-indent: 8px;
    grid-template-columns: minmax(0, 1fr) 20px 12px;
  }

  .compact-file-row [data-file-git] { padding-inline: 0; text-align: center; }
  .compact-file-row .file-disclosure:empty,
  .compact-file-row .file-folder-icon { display: none; }
  .compact-file-row .file-disclosure { margin-right: 4px; }
}

.file-label { container: file-label / inline-size; }
.file-name-parts, .file-name-parts span { white-space: pre; }
.file-extension { max-width: calc(100% - 24px); overflow: hidden; text-overflow: ellipsis; }

/* Start with normal end truncation. As space permits, protect the extension
   first, then the last three characters of the stem. */
@container file-label (min-width: 56px) {
  .file-name-parts:not(.long-extension) { display: flex; }
}

@container file-label (min-width: 88px) {
  .file-name-parts, .file-name-parts:not(.long-extension) .file-stem { display: flex; }
}

@container file-label (min-width: 120px) {
  .file-stem { display: flex; }
}
</style>
