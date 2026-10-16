<template>
  <section class="html-preview flex min-h-0 min-w-0 flex-1 flex-col" data-html-preview :data-preview-id="entry.id">
    <div v-if="entry.busy || entry.error" class="flex shrink-0 items-center gap-2 border-b border-rule px-3 py-2 text-[11px]"
      :class="entry.error ? 'text-rem' : 'text-ink-3'" :role="entry.error ? 'alert' : 'status'">
      {{ entry.error || 'Loading page…' }}
    </div>
    <iframe v-if="entry.url" :key="entry.revision" :src="entry.url"
      :title="`Rendered · ${name}`" sandbox="allow-scripts allow-forms allow-modals allow-downloads"
      referrerpolicy="no-referrer" class="min-h-0 w-full flex-1 border-0" data-html-frame />
  </section>
</template>

<script setup>
import { computed } from 'vue'
import { basename } from '../../../shared/utils/path.js'
const props = defineProps({ entry: { type: Object, required: true } })
const name = computed(() => basename(props.entry.path))
</script>

<style scoped>
/* Authored HTML owns its colours. An unstyled document uses browser white. */
iframe { background: white; color-scheme: normal; }
</style>
