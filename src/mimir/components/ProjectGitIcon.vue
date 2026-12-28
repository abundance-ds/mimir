<template>
  <svg width="14" height="14" aria-hidden="true" fill="none" stroke="currentColor" stroke-linecap="round" stroke-linejoin="round">
    <use :href="icons + '#' + mode" />
  </svg>
</template>

<script setup>
import icons from './project-git-icons.svg?no-inline'
defineProps({ mode: { type: String, required: true } })
</script>
