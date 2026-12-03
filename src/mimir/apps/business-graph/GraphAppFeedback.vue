<template>
  <div v-if="error" data-graph-error role="alert" class="graph-alert">
    <IconAlertTriangle :size="15" class="shrink-0" />
    <span>{{ error }}</span>
    <button type="button" data-graph-control="retry" @click="$emit('retry')">Retry</button>
  </div>

  <div v-if="lastDeletion || closedIssueUndo" class="graph-toasts">
    <div v-if="closedIssueUndo" data-graph-close-undo role="status" class="graph-toast">
      <span>{{ closedIssueUndoError ? `Could not undo: ${closedIssueUndoError}` : closedIssueUndo.entries.length === 1
        ? `Closed “${closedIssueUndo.entries[0].title}”`
        : `Closed ${closedIssueUndo.entries.length} issues` }}</span>
      <button
        type="button"
        data-graph-control="undo-close-issues"
        :disabled="undoingClosedIssues"
        @click="$emit('undoClosedIssues')"
      >{{ undoingClosedIssues ? 'Restoring…' : closedIssueUndoError ? 'Retry' : 'Undo' }}</button>
      <button
        type="button"
        data-graph-control="dismiss-close-undo"
        aria-label="Dismiss closed issue notification"
        :disabled="undoingClosedIssues"
        @click="$emit('dismissClosedIssueUndo')"
      ><IconX :size="14" /></button>
    </div>
    <div v-if="lastDeletion" data-graph-undo role="status" class="graph-toast">
      <span>
        {{
          undoError
            ? `Could not restore “${lastDeletion.title}”: ${undoError}`
            : `Moved “${lastDeletion.title}” to Trash`
        }}
      </span>
      <button type="button" data-graph-control="undo-delete" @click="$emit('undo')">
        {{ undoError ? 'Retry' : 'Undo' }}
      </button>
    </div>
  </div>
</template>

<script setup>
import { IconAlertTriangle, IconX } from '@tabler/icons-vue'

defineProps({
  error: { type: String, default: '' },
  lastDeletion: { type: Object, default: null },
  undoError: { type: String, default: '' },
  closedIssueUndo: { type: Object, default: null },
  closedIssueUndoError: { type: String, default: '' },
  undoingClosedIssues: { type: Boolean, default: false },
})

defineEmits(['retry', 'undo', 'undoClosedIssues', 'dismissClosedIssueUndo'])
</script>

<style scoped>
.graph-alert {
  display: flex;
  min-height: 42px;
  flex: 0 0 auto;
  align-items: center;
  gap: 9px;
  border-bottom: 1px solid color-mix(in srgb, var(--color-rem) 28%, var(--color-rule));
  background: color-mix(in srgb, var(--color-rem) 5%, var(--graph-raised));
  padding: 7px 14px;
  color: var(--color-rem);
  font-size: 11px;
}

.graph-alert span {
  min-width: 0;
  flex: 1 1 auto;
}

.graph-alert button {
  min-height: 28px;
  border-radius: 4px;
  padding: 0 9px;
  font-weight: 650;
}

.graph-alert button:hover {
  background: color-mix(in srgb, var(--color-rem) 9%, transparent);
}

.graph-toasts {
  position: absolute;
  z-index: 110;
  bottom: 36px;
  left: 50%;
  display: grid;
  gap: 6px;
  max-width: calc(100% - 32px);
  transform: translateX(-50%);
}

.graph-toast {
  display: flex;
  min-width: 0;
  min-height: 42px;
  align-items: center;
  gap: 14px;
  border-radius: 2px;
  background: var(--color-ink);
  padding: 8px 13px;
  color: var(--color-surface);
  font-size: 11px;
  box-shadow: var(--graph-shadow);
}

.graph-toast span {
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}

.graph-toast button {
  flex-shrink: 0;
  color: inherit;
  font-weight: 700;
  text-decoration: underline;
  text-decoration-color: color-mix(in srgb, white 40%, transparent);
  text-underline-offset: 3px;
}
.graph-toast button:focus-visible { outline: 2px solid currentColor; outline-offset: 3px; }
.graph-toast button:disabled { opacity: 0.5; }
</style>
