<template>
  <span class="inline-flex shrink-0" role="img" :aria-label="mark.label" :title="mark.label">
    <component :is="mark.icon" :size="15" :stroke-width="1.75" aria-hidden="true" />
  </span>
</template>

<script setup>
import { computed } from 'vue'
import { IconBriefcase, IconFolder, IconFolderCheck, IconLock, IconUsersGroup } from '@tabler/icons-vue'

const props = defineProps({ scope: { type: String, required: true } })
const marks = {
  private: { icon: IconLock, label: 'Private' },
  team: { icon: IconUsersGroup, label: 'Team' },
  project: { icon: IconFolderCheck, label: 'Workspace' },
  none: { icon: IconFolder, label: 'No project' },
  linked: { icon: IconBriefcase, label: 'Linked project' },
}
const mark = computed(() => marks[props.scope] || marks.linked)
</script>
