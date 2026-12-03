<template>
  <section v-if="chat.config.enabled" data-chat-navigation class="chat-navigation" aria-label="Chats" @keydown="navigateRows">
    <template v-if="!collapsed">
      <div class="chat-heading">
        <button type="button" class="chat-disclosure" data-chat-toggle :aria-expanded="!settings.sidebarChatsCollapsed"
          aria-controls="sidebar-chat-rooms" :aria-label="settings.sidebarChatsCollapsed ? 'Expand Chats' : 'Collapse Chats'"
          @click="settings.set('sidebarChatsCollapsed', !settings.sidebarChatsCollapsed)">
          <span>Chats</span><IconChevronRight v-if="settings.sidebarChatsCollapsed" :size="12" /><IconChevronDown v-else :size="12" />
        </button>
        <button v-if="settings.sidebarChatsCollapsed && unreadRooms.length" type="button" class="collapsed-unread"
          data-chat-unread :aria-label="unreadLabel" :title="unreadLabel" @click="showDirectory('unread')">{{ unreadRooms.length }}</button>
        <button type="button" class="pane-icon-button" aria-label="New channel or message" title="New channel or message" @click="newChat"><IconPlus :size="14" /></button>
      </div>
      <nav v-if="!settings.sidebarChatsCollapsed" id="sidebar-chat-rooms" aria-label="Chat rooms">
        <button v-if="unreadRooms.length" type="button" class="chat-nav-action unread-action" data-chat-unread
          :title="unreadLabel" @click="showDirectory('unread')"><span class="nav-icon"><IconInbox :size="16" /></span><span class="nav-label">{{ unreadLabel }}</span><IconChevronRight :size="12" class="nav-end" /></button>
        <button v-for="room in sidebarRooms" :key="room.id" type="button" class="chat-room"
          :data-chat-room="room.id" :aria-current="active && chat.activeTarget === room.id ? 'page' : undefined"
          :class="{ 'is-unread': room.unreadCount > 0 }"
          :title="roomDescription(room)" :aria-label="`${roomDescription(room)}${room.unreadCount > 0 ? ', unread messages' : ''}`"
          @click="openRoom(room)">
          <span class="nav-icon"><IconHash v-if="room.kind === 'channel'" :size="16" /><IconUser v-else :size="16" /></span>
          <span class="room-copy"><span class="nav-label">{{ roomTitle(room) }}</span><span class="room-context">{{ roomContext(room) }}</span></span>
          <span v-if="room.unreadCount > 0" class="unread-dot" aria-hidden="true" />
        </button>
        <button v-if="currentProject && !currentChannel" type="button" class="chat-nav-action" data-project-chat-setup
          :title="`Set up chat for ${currentProject.title}`" @click="showProjectSetup"><span class="nav-icon"><IconMessagePlus :size="16" /></span><span class="nav-label">Set up project chat…</span></button>
        <button type="button" class="chat-nav-action" data-chat-all @click="showDirectory('all')"><span class="nav-icon"><IconMessages :size="16" /></span><span class="nav-label">All chats</span><IconChevronRight :size="12" class="nav-end" /></button>
      </nav>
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
            <h2 id="chat-directory-title">{{ panel === 'project' ? 'Project chat' : 'Chats' }}</h2>
            <button v-if="panel === 'directory'" type="button" class="directory-new" :disabled="busy" title="New channel or message" @click="newChat"><IconPlus :size="14" />New chat</button>
            <button type="button" class="pane-icon-button" aria-label="Close chat list" :disabled="busy" @click="closePanel"><IconX :size="15" /></button>
          </header>
          <template v-if="panel === 'directory'">
            <div class="directory-controls">
              <label class="sr-only" for="chat-directory-search">Find a chat</label>
              <div class="directory-search"><IconSearch :size="16" aria-hidden="true" />
                <input id="chat-directory-search" v-model="query" type="search" placeholder="Find a chat or project…"
                  autocomplete="off" autocorrect="off" autocapitalize="off" spellcheck="false" writingsuggestions="false" />
              </div>
            </div>
            <div class="directory-tabs" aria-label="Chat filter">
              <button type="button" :aria-pressed="filter === 'all'" @click="filter = 'all'">All chats</button>
              <button type="button" :aria-pressed="filter === 'unread'" @click="filter = 'unread'">Unread <span>{{ unreadRooms.length }}</span></button>
            </div>
            <p v-if="!chat.connected" class="directory-notice" role="status">{{ connectionText }}</p>
            <div class="directory-list">
              <button v-for="room in visibleRooms" :key="room.id" type="button" class="directory-room" :data-directory-room="room.id"
                :class="{ 'is-unread': room.unreadCount > 0 }" :disabled="busy" @click="openRoom(room)">
                <span class="directory-room-icon"><IconHash v-if="room.kind === 'channel'" :size="20" /><IconUser v-else :size="20" /></span>
                <span class="directory-room-copy">
                  <span class="room-top"><strong>{{ roomTitle(room) }}</strong><time :datetime="room.lastMessageAt || undefined">{{ messageTime(room.lastMessageAt) }}</time></span>
                  <span class="room-project">{{ roomContext(room) }}<span v-if="room.muted" class="room-muted"><IconBellOff :size="11" />Muted</span></span>
                  <span class="room-bottom"><span class="room-preview">{{ previewText(room) }}</span><span v-if="room.unreadCount > 0" class="unread-word">{{ room.unreadCount }} unread</span></span>
                </span>
              </button>
              <div v-if="!filteredRooms.length" class="directory-empty" role="status">
                <IconSearch v-if="query.trim()" :size="24" /><IconInbox v-else :size="24" />
                <p>{{ query.trim() ? 'No matching chats.' : filter === 'unread' ? 'No unread chats.' : 'No conversations yet.' }}</p>
                <button v-if="query.trim()" type="button" @click="query = ''">Clear search</button>
                <button v-else-if="filter === 'unread'" type="button" @click="filter = 'all'">View all chats</button>
                <button v-else type="button" @click="newChat">Start a chat</button>
              </div>
              <button v-if="visibleRooms.length < filteredRooms.length" type="button" class="directory-more" @click="limit += 50">Show more chats</button>
            </div>
            <footer v-if="currentProject" class="directory-footer">
              <span :title="currentProject.title">{{ currentProject.title }}</span>
              <button type="button" :disabled="busy" @click="showProjectSetup">{{ currentChannel ? 'Manage project chat' : 'Set up project chat' }}<IconChevronRight :size="12" /></button>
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
import { inject, computed, nextTick, onUnmounted, ref, watch } from 'vue'
import { IconBellOff, IconChevronDown, IconChevronRight, IconHash, IconInbox, IconMessagePlus, IconMessages, IconPlus, IconSearch, IconUser, IconX } from '@tabler/icons-vue'
import { useChatStore } from '../../stores/chat.js'
import { useSettingsStore } from '../../stores/settings.js'
import { createChatChannel, joinChatChannel, listChatMessages } from '../../services/chat.js'
import { normalizeChatChannel } from '../../services/projectChats.js'
import { projectChatLinksKey, useProjectChats } from '../composables/useProjectChats.js'
import SidebarRow from './SidebarRow.vue'

const props = defineProps({ collapsed: Boolean, active: Boolean })
const emit = defineEmits(['selectChat', 'newChat'])
const chat = useChatStore()
const settings = useSettingsStore()
const { currentProject, currentChannel, channelProjects, error: projectError, refresh: refreshProjects, save } = inject(projectChatLinksKey, null) || useProjectChats(chat)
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
function roomTitle(room) {
  if (room.id === '#general') return 'General'
  return channelProjects.value[room.id]?.join(', ') || roomLabel(room)
}
function roomContext(room) {
  if (room.id === '#general') return 'Team chat'
  return channelProjects.value[room.id]?.length ? roomLabel(room) : room.kind === 'direct' ? 'Direct message' : 'Team channel'
}
function roomDescription(room) { return `${roomTitle(room)}, ${roomContext(room)}` }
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
  const rooms = [...dialog.value.querySelectorAll('[data-directory-room]:not(:disabled)')]
  const roomIndex = rooms.indexOf(document.activeElement)
  if (rooms.length && (roomIndex >= 0 || document.activeElement?.id === 'chat-directory-search') && ['ArrowDown', 'ArrowUp'].includes(event.key)) {
    event.preventDefault()
    rooms[Math.max(0, Math.min(rooms.length - 1, roomIndex + (event.key === 'ArrowDown' ? 1 : -1)))]?.focus()
  }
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
/* Align room icons and labels with the shell; use two lines only for room identity. */
.chat-navigation { flex-shrink: 0; min-width: 0; padding: 6px 0 4px; }
.chat-heading { display: flex; align-items: center; height: 28px; color: var(--color-ink-3); }
.chat-disclosure { display: flex; align-items: center; gap: 4px; align-self: stretch; flex: 1; min-width: 0; padding-left: 12px; text-align: left; font-size: 11px; }
.chat-disclosure:hover { color: var(--color-ink); }
.chat-disclosure svg { flex-shrink: 0; }
.collapsed-unread { min-width: 22px; height: 24px; font-size: 11px; font-weight: 600; color: var(--color-accent); }
.collapsed-unread:hover { background: var(--color-accent-soft); }
.chat-nav-action, .chat-room { display: flex; align-items: center; width: 100%; min-width: 0; text-align: left; color: var(--color-ink-2); }
.chat-nav-action { height: 28px; font-size: 12px; }
.chat-room { height: 40px; }
.chat-nav-action:hover, .chat-room:hover { background: var(--color-chrome-mid); color: var(--color-ink); }
.chat-room[aria-current='page'] { background: var(--color-accent-soft); color: var(--color-ink); }
.nav-icon { display: grid; place-items: center; width: 28px; margin-left: 12px; margin-right: 8px; flex-shrink: 0; color: var(--color-ink-3); }
.nav-label { overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
.chat-nav-action > .nav-label { flex: 1; }
.nav-end { margin: 0 10px 0 4px; flex-shrink: 0; color: var(--color-ink-3); }
.room-copy { display: flex; flex-direction: column; min-width: 0; flex: 1; padding-right: 8px; gap: 1px; font-size: 12px; line-height: 16px; }
.room-context { overflow: hidden; text-overflow: ellipsis; white-space: nowrap; color: var(--color-ink-3); font-size: 10px; line-height: 12px; }
.is-unread .nav-label, .unread-action { color: var(--color-ink); font-weight: 600; }
.unread-dot { display: block; flex-shrink: 0; width: 5px; height: 5px; margin-right: 13px; border-radius: 50%; background: var(--color-accent); }
.rail-dot { position: absolute; top: -2px; right: -4px; margin: 0; }
.chat-directory-overlay { position: fixed; inset: 0; z-index: 220; display: grid; place-items: center; padding: 16px; background: rgb(0 0 0 / .25); }
.chat-directory { display: flex; flex-direction: column; width: min(520px, 100%); max-height: min(620px, calc(100dvh - 32px)); min-height: 0; overflow: hidden; border: 1px solid var(--color-rule); border-radius: 6px; background: var(--color-surface); color: var(--color-ink); box-shadow: 0 12px 36px rgb(0 0 0 / .18); }
.dialog-header { gap: 12px; padding-right: 8px; }
h2 { flex: 1; font-size: 13px; font-weight: 600; }
.directory-new { display: flex; align-items: center; gap: 4px; min-height: 28px; padding: 0 6px; font-size: 11px; color: var(--color-ink-2); }
.directory-new:hover { background: var(--color-chrome-mid); color: var(--color-ink); }
.directory-controls { padding: 16px 16px 8px; }
.directory-search { position: relative; color: var(--color-ink-3); }
.directory-search > svg { position: absolute; top: 10px; left: 10px; pointer-events: none; }
.directory-search input { padding: 9px 10px 9px 34px; }
.directory-tabs { display: flex; flex-shrink: 0; gap: 20px; padding: 0 16px; border-bottom: 1px solid var(--color-rule-light); }
.directory-tabs button { display: flex; align-items: center; gap: 7px; height: 36px; border-bottom: 2px solid transparent; font-size: 12px; color: var(--color-ink-3); }
.directory-tabs button[aria-pressed='true'] { border-bottom-color: var(--color-accent); color: var(--color-ink); font-weight: 600; }
.directory-tabs button:hover { color: var(--color-ink); }
.directory-tabs button span { font-size: 10px; font-variant-numeric: tabular-nums; }
.directory-filters { display: flex; gap: 4px; margin-bottom: 10px; }
.directory-filters button { padding: 5px 9px; font-size: 11px; color: var(--color-ink-3); }
.directory-filters button[aria-pressed='true'] { background: var(--color-accent-soft); color: var(--color-ink); }
input { width: 100%; padding: 7px 9px; border: 1px solid var(--color-rule); background: var(--color-surface); font-size: 12px; }
.directory-list { min-height: 0; overflow-y: auto; overscroll-behavior: contain; }
.directory-room { display: flex; gap: 12px; width: 100%; padding: 14px 16px; text-align: left; border-bottom: 1px solid var(--color-rule-light); }
.directory-room:last-of-type { border-bottom: 0; }
.directory-room:hover, .directory-room:focus-visible { background: var(--color-chrome-high); }
.directory-room-icon { display: grid; place-items: center; align-self: flex-start; flex-shrink: 0; width: 28px; height: 28px; color: var(--color-ink-3); }
.directory-room-copy { display: block; flex: 1; min-width: 0; }
.room-top { display: flex; align-items: baseline; gap: 12px; }
.room-top strong { flex: 1; min-width: 0; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; font-size: 13px; font-weight: 500; }
.is-unread .room-top strong { font-weight: 650; }
.room-top time { flex-shrink: 0; font-size: 10px; color: var(--color-ink-3); }
.room-project { display: flex; align-items: center; flex-wrap: wrap; gap: 6px 12px; margin-top: 2px; font-size: 11px; color: var(--color-ink-3); overflow-wrap: anywhere; }
.room-muted { display: inline-flex; align-items: center; gap: 3px; font-size: 10px; }
.room-bottom { display: flex; align-items: baseline; gap: 12px; margin-top: 6px; }
.room-preview { display: block; flex: 1; min-width: 0; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; font-size: 12px; line-height: 1.5; color: var(--color-ink-2); }
.unread-word { flex-shrink: 0; font-size: 10px; font-weight: 600; color: var(--color-ink); }
.directory-empty { display: flex; flex-direction: column; align-items: center; gap: 10px; padding: 36px 16px; font-size: 12px; color: var(--color-ink-3); }
.directory-empty p { color: var(--color-ink); }
.directory-empty button { min-height: 28px; padding: 0 8px; text-decoration: underline; text-underline-offset: 3px; }
.directory-notice { padding: 10px 16px; font-size: 11px; background: var(--color-chrome-high); }
.directory-footer { display: flex; flex-shrink: 0; align-items: center; gap: 12px; padding: 8px 16px; border-top: 1px solid var(--color-rule); background: var(--color-chrome); }
.directory-footer > span { flex: 1; min-width: 0; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; font-size: 10px; color: var(--color-ink-3); }
.directory-footer button { display: flex; align-items: center; gap: 5px; font-size: 11px; min-height: 28px; }
.directory-footer button:hover { text-decoration: underline; text-underline-offset: 3px; }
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
