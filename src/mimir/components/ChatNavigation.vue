<template>
  <section v-if="chat.config.enabled" data-chat-navigation class="chat-navigation" aria-label="Chats" @keydown="navigateRows">
    <template v-if="!collapsed">
      <div class="chat-heading">
        <span>Chats</span>
        <button type="button" class="pane-icon-button" aria-label="New channel or message" title="New channel or message" @click="newChat"><IconPlus :size="14" /></button>
      </div>
      <SidebarRow v-for="room in sidebarRooms" :key="room.id" compact :label="roomLabel(room)"
        :data-chat-room="room.id" :active="active && chat.activeTarget === room.id" :muted="room.muted"
        :title="roomLabel(room)" :aria-label="`${roomLabel(room)}${room.unreadCount > 0 ? ', unread messages' : ''}`"
        @click="openRoom(room)">
        <IconHash v-if="room.kind === 'channel'" :size="15" /><IconUser v-else :size="15" />
        <template #label><span :class="{ 'font-semibold': room.unreadCount > 0 }">{{ room.kind === 'channel' ? room.id.slice(1) : roomLabel(room) }}</span></template>
        <template #trailing><span v-if="room.unreadCount > 0" class="unread-dot" aria-hidden="true" /></template>
      </SidebarRow>
      <button v-if="currentProject && !currentChannel" type="button" class="chat-nav-action" data-project-chat-setup
        :title="`Set up chat for ${currentProject.title}`" @click="showProjectSetup">Set up project chat…</button>
      <button v-if="unreadRooms.length" type="button" class="chat-nav-action unread-action" data-chat-unread
        @click="showDirectory('unread')">{{ unreadLabel }}</button>
      <button type="button" class="chat-nav-action" data-chat-all @click="showDirectory('all')">All chats…</button>
    </template>
    <SidebarRow v-else compact label="Chats" :collapsed="true" :active="active" data-chat-rail
      :aria-label="`Chats${unreadRooms.length ? `, ${unreadLabel}` : ''}`" title="Chats" @click="showDirectory(unreadRooms.length ? 'unread' : 'all')">
      <span class="relative"><IconMessages :size="16" /><span v-if="unreadRooms.length" class="unread-dot rail-dot" /></span>
    </SidebarRow>

    <Teleport to="body">
      <div v-if="panel" class="chat-directory-overlay" @mousedown.self="closePanel">
        <section ref="dialog" class="chat-directory" role="dialog" aria-modal="true" aria-labelledby="chat-directory-title"
          tabindex="-1" @keydown="dialogKeydown">
          <header class="dialog-header">
            <h2 id="chat-directory-title">{{ panel === 'project' ? 'Project chat' : filter === 'unread' ? 'Unread chats' : 'All chats' }}</h2>
            <button type="button" class="pane-icon-button" aria-label="Close chat list" :disabled="busy" @click="closePanel"><IconX :size="15" /></button>
          </header>
          <template v-if="panel === 'directory'">
            <div class="directory-controls">
              <div class="directory-filters" aria-label="Chat filter">
                <button type="button" :aria-pressed="filter === 'unread'" @click="filter = 'unread'">Unread ({{ unreadRooms.length }})</button>
                <button type="button" :aria-pressed="filter === 'all'" @click="filter = 'all'">All chats</button>
              </div>
              <label class="sr-only" for="chat-directory-search">Find a chat</label>
              <input id="chat-directory-search" v-model="query" type="search" placeholder="Find a chat or project…"
                autocomplete="off" autocorrect="off" autocapitalize="off" spellcheck="false" writingsuggestions="false" />
            </div>
            <p v-if="!chat.connected" class="directory-notice" role="status">{{ connectionText }}</p>
            <div class="directory-list">
              <button v-for="room in visibleRooms" :key="room.id" type="button" class="directory-room" :data-directory-room="room.id"
                :disabled="busy" @click="openRoom(room)">
                <span class="room-top"><strong>{{ roomLabel(room) }}</strong><span v-if="room.unreadCount > 0" class="unread-word">Unread</span><time :datetime="room.lastMessageAt || undefined">{{ messageTime(room.lastMessageAt) }}</time></span>
                <span v-if="channelProjects[room.id]?.length" class="room-project">{{ channelProjects[room.id].join(', ') }}</span>
                <span class="room-preview">{{ previewText(room) }}</span>
                <span v-if="room.muted" class="room-project">Muted</span>
              </button>
              <p v-if="!filteredRooms.length" class="directory-empty" role="status">{{ query.trim() ? 'No matching chats.' : filter === 'unread' ? 'No unread chats.' : 'No conversations yet. Start a channel or message.' }}</p>
              <button v-if="visibleRooms.length < filteredRooms.length" type="button" class="directory-more" @click="limit += 50">Show more chats</button>
            </div>
            <footer class="directory-footer">
              <button type="button" @click="newChat"><IconPlus :size="14" /> New channel or message</button>
              <button v-if="currentProject" type="button" @click="showProjectSetup">Project chat…</button>
            </footer>
          </template>
          <form v-else class="project-chat-form" @submit.prevent="saveProject">
            <p class="project-name">{{ setupProject?.title }}</p>
            <p>This chat link is shared with the team. Other local folders linked to this Project use the same chat.</p>
            <div class="directory-filters" aria-label="Project chat action">
              <button type="button" :aria-pressed="setupMode === 'link'" :disabled="busy" @click="setupMode = 'link'">Link channel</button>
              <button type="button" :aria-pressed="setupMode === 'create'" :disabled="busy" @click="setupMode = 'create'">New channel</button>
            </div>
            <label for="project-chat-channel">Channel name</label>
            <input id="project-chat-channel" v-model="channelName" :disabled="busy" placeholder="#website-redesign" required
              autocomplete="off" autocorrect="off" autocapitalize="off" spellcheck="false" writingsuggestions="false" />
            <p v-if="setupMode === 'link'">Enter the name of an existing team channel.</p>
            <p v-if="!chat.connected" role="status">Connect to Chat before creating or joining a channel.</p>
            <button type="submit" class="project-chat-save" :disabled="busy || !channelName.trim() || !chat.connected">{{ busy ? 'Saving…' : setupMode === 'create' ? 'Create and link channel' : 'Link channel' }}</button>
          </form>
          <p v-if="error" class="directory-error" role="alert">{{ error }}</p>
          <p v-if="projectError && panel === 'directory'" class="directory-error" role="alert">Project links could not load. <button type="button" @click="refreshProjects">Try again</button></p>
        </section>
      </div>
    </Teleport>
  </section>
</template>

<script setup>
import { computed, nextTick, onUnmounted, ref, watch } from 'vue'
import { IconHash, IconMessages, IconPlus, IconUser, IconX } from '@tabler/icons-vue'
import { useChatStore } from '../../stores/chat.js'
import { createChatChannel, joinChatChannel, listChatMessages } from '../../services/chat.js'
import { normalizeChatChannel } from '../../services/projectChats.js'
import { useProjectChats } from '../composables/useProjectChats.js'
import SidebarRow from './SidebarRow.vue'

const props = defineProps({ collapsed: Boolean, active: Boolean })
const emit = defineEmits(['selectChat', 'newChat'])
const chat = useChatStore()
const { currentProject, currentChannel, channelProjects, error: projectError, refresh: refreshProjects, save } = useProjectChats(chat)
const panel = ref(''), filter = ref('unread'), query = ref(''), limit = ref(50)
const dialog = ref(null), error = ref(''), busy = ref(false)
const setupProject = ref(null), setupMode = ref('link'), channelName = ref('')
const previews = ref({})
let previousFocus = null, previewGeneration = 0
const unreadRooms = computed(() => chat.targets.filter(room => room.unreadCount > 0))
const unreadLabel = computed(() => `${unreadRooms.value.length} unread ${unreadRooms.value.length === 1 ? 'chat' : 'chats'}`)
const allRooms = computed(() => {
  const rooms = new Map(chat.targets.map(room => [room.id, room]))
  if (!rooms.has('#general')) rooms.set('#general', { id: '#general', kind: 'channel', title: 'general' })
  for (const channel of Object.keys(channelProjects.value)) {
    if (!rooms.has(channel)) rooms.set(channel, { id: channel, kind: 'channel', title: channel.slice(1) })
  }
  return [...rooms.values()]
})
const sidebarRooms = computed(() => {
  const ids = ['#general', currentChannel.value]
  // Keep the room being read visible even when it belongs to another Project.
  if (props.active) ids.push(chat.activeTarget)
  return [...new Set(ids.filter(Boolean))].map(id => allRooms.value.find(room => room.id === id)).filter(Boolean)
})
const filteredRooms = computed(() => {
  const term = query.value.trim().toLowerCase()
  return (filter.value === 'unread' ? unreadRooms.value : allRooms.value)
    .filter(room => `${roomLabel(room)} ${(channelProjects.value[room.id] || []).join(' ')}`.toLowerCase().includes(term))
    .slice().sort((a, b) => filter.value === 'unread'
      ? String(b.lastMessageAt || '').localeCompare(String(a.lastMessageAt || '')) || a.id.localeCompare(b.id)
      : (a.id === '#general' ? -1 : b.id === '#general' ? 1 : a.kind.localeCompare(b.kind) || roomLabel(a).localeCompare(roomLabel(b))))
})
const visibleRooms = computed(() => filteredRooms.value.slice(0, limit.value))
const connectionText = computed(() => ['needs_credentials', 'error'].includes(chat.status.state)
  ? 'Chat needs attention. Open General to check your sign-in. Saved messages remain available.'
  : 'Offline. Saved messages remain available.')

function roomLabel(room) {
  if (room.kind === 'channel') return room.id
  return chat.members.find(member => (member.account || member.nick)?.toLowerCase() === room.id.toLowerCase())?.displayName || room.title || room.id
}
function messageTime(value) {
  if (!value || !Number.isFinite(Date.parse(value))) return ''
  const date = new Date(value)
  return date.toDateString() === new Date().toDateString()
    ? date.toLocaleTimeString([], { hour: '2-digit', minute: '2-digit' })
    : date.toLocaleDateString([], { month: 'short', day: 'numeric' })
}
function previewText(room) {
  const preview = previews.value[room.id]
  if (preview?.failed) return 'Preview unavailable. Open the chat to try again.'
  const message = preview?.message
  if (!message) return room.lastMessageAt ? 'Loading preview…' : room.joined || room.kind === 'direct' ? 'No messages yet.' : 'Join this channel'
  if (message.deleted) return 'Message deleted'
  const sender = message.agentLabel || message.senderAccount || message.senderNick || 'Teammate'
  const body = message.body || (message.attachments?.length ? 'Shared a file' : 'New message')
  return `${sender}: ${body.replace(/\s+/g, ' ').trim()}`
}
watch(() => [panel.value, ...visibleRooms.value.map(room => `${room.id}:${room.lastMessageAt}:${room.unreadCount}`), chat.latestLiveMessage], async () => {
  const generation = ++previewGeneration
  if (panel.value !== 'directory') return
  const rooms = visibleRooms.value.filter(room => room.lastMessageAt)
  // Preview reads never call selectTarget, loadLatest, or markRead.
  for (let offset = 0; offset < rooms.length; offset += 4) {
    if (generation !== previewGeneration) return
    await Promise.all(rooms.slice(offset, offset + 4).map(async room => {
      try {
        const messages = await listChatMessages(room.id, { limit: 1 })
        if (generation === previewGeneration) previews.value = { ...previews.value, [room.id]: { message: messages.at(-1) } }
      } catch {
        if (generation === previewGeneration) previews.value = { ...previews.value, [room.id]: { failed: true } }
      }
    }))
  }
})
watch([query, filter], () => { limit.value = 50 })
watch(() => chat.config.enabled, enabled => { if (!enabled) panel.value = '' })
watch(panel, async (value, previous) => {
  chat.navigationOpen = Boolean(value)
  if (value) {
    if (!previous) previousFocus = document.activeElement
    await nextTick()
    dialog.value?.querySelector('input')?.focus()
  } else if (previousFocus?.isConnected) previousFocus.focus()
}, { flush: 'sync' })
function showDirectory(mode) { error.value = ''; query.value = ''; filter.value = mode; panel.value = 'directory' }
function closePanel() { if (!busy.value) panel.value = '' }
function newChat() {
  closePanel()
  if (['needs_credentials', 'error'].includes(chat.status.state)) emit('selectChat', '')
  else emit('newChat')
}
async function openRoom(room) {
  error.value = ''
  if (['needs_credentials', 'error'].includes(chat.status.state) && !room.lastMessageAt) {
    closePanel(); emit('selectChat', ''); return
  }
  busy.value = true
  try {
    if (!chat.targets.some(target => target.id === room.id) && room.kind === 'channel') {
      await joinChatChannel(room.id)
      await chat.refreshTargets()
    }
    busy.value = false
    closePanel()
    emit('selectChat', room.id, { messageId: room.firstUnreadId || undefined })
  } catch (cause) {
    error.value = String(cause?.message || cause)
    if (!panel.value) panel.value = 'directory'
  } finally { busy.value = false }
}
function showProjectSetup() {
  setupProject.value = currentProject.value
  if (!setupProject.value) return
  setupMode.value = 'link'
  channelName.value = currentChannel.value || ''
  error.value = ''
  panel.value = 'project'
}
async function saveProject() {
  const project = setupProject.value, endpoint = chat.config.endpoint
  if (!project || busy.value) return
  busy.value = true; error.value = ''
  let channel, requested = false
  try {
    channel = normalizeChatChannel(channelName.value)
    if (setupMode.value === 'create') await createChatChannel(channel, `Discussion for ${project.title}`)
    else await joinChatChannel(channel)
    requested = true
    await save(project, endpoint, channel)
    await chat.refreshTargets()
    busy.value = false
    closePanel()
    emit('selectChat', channel)
  } catch (cause) {
    error.value = `${requested ? `Channel request sent for ${channel}, but the project link could not be saved. ` : ''}${String(cause?.message || cause)}`
  } finally { busy.value = false }
}
function dialogKeydown(event) {
  if (event.isComposing) return
  if (event.key === 'Escape') { event.preventDefault(); event.stopPropagation(); closePanel() }
  if (event.key !== 'Tab') return
  const items = [...dialog.value.querySelectorAll('button:not(:disabled), input:not(:disabled)')]
  const index = items.indexOf(document.activeElement)
  if (event.shiftKey && index <= 0) { event.preventDefault(); items.at(-1)?.focus() }
  else if (!event.shiftKey && (index === items.length - 1 || index < 0)) { event.preventDefault(); items[0]?.focus() }
}
function navigateRows(event) {
  if (panel.value || event.isComposing || event.altKey || event.ctrlKey || event.metaKey || event.shiftKey) return
  if (!['ArrowUp', 'ArrowDown', 'Home', 'End'].includes(event.key)) return
  const items = [...event.currentTarget.querySelectorAll('button')]
  const index = items.indexOf(event.target)
  if (index < 0) return
  event.preventDefault()
  const next = event.key === 'Home' ? 0 : event.key === 'End' ? items.length - 1 : Math.max(0, Math.min(items.length - 1, index + (event.key === 'ArrowDown' ? 1 : -1)))
  items[next]?.focus()
}
onUnmounted(() => { previewGeneration++; chat.navigationOpen = false; if (panel.value && previousFocus?.isConnected) previousFocus.focus() })
</script>

<style scoped>
.chat-navigation { flex-shrink: 0; min-width: 0; padding-top: 6px; }
.chat-heading { display: flex; align-items: center; justify-content: space-between; height: 28px; padding-left: 12px; font-size: 11px; color: var(--color-ink-3); }
.chat-nav-action { display: block; width: 100%; min-height: 24px; padding: 3px 12px; text-align: left; font-size: 11px; color: var(--color-ink-3); overflow-wrap: anywhere; }
.chat-nav-action:hover { background: var(--color-chrome-mid); color: var(--color-ink); }
.unread-action { color: var(--color-ink); font-weight: 600; }
.unread-dot { display: block; width: 6px; height: 6px; margin-right: 8px; border-radius: 50%; background: var(--color-accent); }
.rail-dot { position: absolute; top: -2px; right: -4px; margin: 0; }
.chat-directory-overlay { position: fixed; inset: 0; z-index: 220; display: grid; place-items: center; padding: 16px; background: rgb(0 0 0 / .25); }
.chat-directory { display: flex; flex-direction: column; width: min(480px, 100%); max-height: calc(100dvh - 32px); min-height: 0; overflow: hidden; border: 1px solid var(--color-rule); border-radius: 4px; background: var(--color-surface); color: var(--color-ink); box-shadow: 0 8px 28px rgb(0 0 0 / .18); }
.dialog-header { display: flex; align-items: center; justify-content: space-between; flex-shrink: 0; padding: 0 12px; }
h2 { font-size: 13px; font-weight: 600; }
.directory-controls { padding: 12px; border-bottom: 1px solid var(--color-rule-light); }
.directory-filters { display: flex; gap: 4px; margin-bottom: 10px; }
.directory-filters button { padding: 5px 9px; font-size: 11px; color: var(--color-ink-3); }
.directory-filters button[aria-pressed='true'] { background: var(--color-accent-soft); color: var(--color-ink); }
input { width: 100%; padding: 7px 9px; border: 1px solid var(--color-rule); background: var(--color-surface); font-size: 12px; }
.directory-list { min-height: 0; overflow-y: auto; }
.directory-room { display: block; width: 100%; padding: 12px 16px; text-align: left; border-bottom: 1px solid var(--color-rule-light); }
.directory-room:hover { background: var(--color-chrome-high); }
.room-top { display: flex; flex-wrap: wrap; align-items: baseline; gap: 6px; }
.room-top strong { flex: 1; min-width: 0; overflow-wrap: anywhere; font-size: 12px; }
.room-top time, .unread-word { font-size: 10px; color: var(--color-ink-3); }
.unread-word { font-weight: 600; color: var(--color-ink); }
.room-project { display: block; margin-top: 3px; font-size: 10px; color: var(--color-ink-3); overflow-wrap: anywhere; }
.room-preview { display: -webkit-box; -webkit-line-clamp: 2; -webkit-box-orient: vertical; overflow: hidden; overflow-wrap: anywhere; margin-top: 5px; font-size: 12px; line-height: 1.5; color: var(--color-ink-2); }
.directory-empty { padding: 28px 16px; font-size: 12px; color: var(--color-ink-3); }
.directory-notice { padding: 8px 12px; font-size: 11px; background: var(--color-chrome-high); }
.directory-footer { display: flex; flex-wrap: wrap; gap: 6px 12px; padding: 10px 12px; border-top: 1px solid var(--color-rule); }
.directory-footer button { display: flex; align-items: center; gap: 5px; font-size: 11px; min-height: 24px; }
.directory-more { width: 100%; padding: 10px; font-size: 11px; }
.directory-error { padding: 10px 16px; font-size: 11px; color: var(--color-rem); overflow-wrap: anywhere; }
.directory-error button { text-decoration: underline; }
.project-chat-form { padding: 16px; overflow-y: auto; font-size: 12px; }
.project-chat-form p { margin-bottom: 12px; color: var(--color-ink-3); line-height: 1.5; }
.project-chat-form .project-name { font-weight: 600; color: var(--color-ink); }
.project-chat-form label { display: block; margin: 10px 0 4px; }
.project-chat-form input { margin-bottom: 8px; }
.project-chat-save { padding: 7px 12px; margin-top: 8px; background: var(--color-accent); color: var(--color-accent-ink); }
button:disabled { opacity: .45; }
button:focus-visible, input:focus-visible { outline: 2px solid var(--color-accent); outline-offset: -2px; }
</style>
