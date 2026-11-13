// Real sidebar and Chat UI, disposable data, no network or native writes.
import { createApp, h, ref } from 'vue'
import { createPinia } from 'pinia'
import '../src/shared/styles/app.css'
import '../src/shared/styles/fonts.css'
import '../src/shared/styles/themes.css'
import WorkbenchSidebar from '../src/mimir/components/WorkbenchSidebar.vue'
import ChatNavigation from '../src/mimir/components/ChatNavigation.vue'
import ChatActivity from '../src/mimir/activities/ChatActivity.vue'
import { useChatStore } from '../src/stores/chat.js'
import { useBusinessGraphStore } from '../src/stores/businessGraph.js'
import { useSettingsStore } from '../src/stores/settings.js'

const params = new URLSearchParams(location.search)
document.documentElement.dataset.theme = params.get('theme') || 'parchment'
const endpoint = 'wss://chat.example/webirc'
const projects = ['website', 'operations'].map(id => ({ id, kind: 'project',
  title: id === 'website' ? 'Website redesign' : 'Operations',
  properties: { chatChannel: `#${id}`, chatEndpoint: endpoint },
  provenance: { scopeId: 'team', sourcePath: `/fixture/${id}.md`, sourceRevision: 'r1' },
}))
const rooms = ['general', 'website', 'operations'].map((name, index) => ({
  id: `#${name}`, title: name, kind: 'channel', joined: true, memberCount: 2,
  unreadCount: index ? index * 3 : 0, firstUnreadId: index ? `${name}-0` : null,
  lastMessageAt: new Date(Date.now() - index * 86400000).toISOString(), muted: index === 2,
}))
const messages = Object.fromEntries(rooms.map(room => [room.id, Array.from({ length: 45 }, (_, i) => ({
  id: `${room.title}-${i}`, target: room.id, senderNick: i % 2 ? 'Ben' : 'Anna',
  body: i % 2 ? 'Can you check the dates?' : 'The revised plan is ready.',
  serverTime: new Date(Date.parse(room.lastMessageAt) - (44 - i) * 60000).toISOString(),
  attachments: [], reactions: [], own: false,
}))]))
const calls = []
window.__TAURI_INTERNALS__ = {
  metadata: { currentWindow: { label: 'chat-check' }, currentWebview: { label: 'chat-check' } },
  transformCallback: () => 0, unregisterCallback() {},
  invoke: async (command, args = {}) => {
    calls.push({ command, args })
    if (command === 'graph_query') return { items: projects.map(project => ({ ...project, sourcePath: project.provenance.sourcePath, sourceRevision: 'r1' })), total: 2, graphRevision: 1 }
    if (command === 'graph_get') return projects.find(project => project.id === args.id)
    if (command === 'chat_messages') return (messages[args.target] || []).slice(-args.limit)
    if (command === 'chat_messages_around') return (messages[args.target] || []).slice(0, 36)
    if (command === 'chat_targets') return rooms
    if (command === 'chat_members') return []
    if (command === 'graph_update') {
      const project = projects.find(project => project.id === args.patch.id)
      Object.assign(project.properties, args.patch.setProperties)
      return structuredClone(project)
    }
    return null
  },
}
const app = createApp({
  setup() {
    const collapsed = ref(false), selected = ref(false)
    const chat = useChatStore(), graph = useBusinessGraphStore()
    useSettingsStore().editorTheme = params.get('theme') || 'parchment'
    graph.status = { scopes: [{ id: 'team', kind: 'team' }], graphRevision: 1 }
    graph.teamRoot = '/fixture'
    graph.workspaceProjectId = 'website'
    chat.initialized = true
    chat.config = { enabled: true, endpoint, account: 'paul', displayName: 'Paul' }
    chat.status = { state: 'connected' }
    chat.targets = rooms
    chat.activeTarget = '#general'
    async function openRoom(target, options) { if (target) await chat.selectTarget(target, options); selected.value = true }
    window.chatFixture = { chat, graph, calls, collapsed, selected }
    return () => [
      h('div', { style: `width:${collapsed.value ? 52 : Number(params.get('width') || 280)}px;flex-shrink:0;height:100%;display:flex` }, [
        h(WorkbenchSidebar, { collapsed: collapsed.value, workspaceName: 'Website redesign', workspacePath: '/fixture/website',
          tools: [{ id: 'today', title: 'Today', icon: 'today' }, { id: 'graph', title: 'Graph', icon: 'graph' }],
          activities: [{ id: 'agent', kind: 'agent', title: 'Review the plan', status: 'idle' }], filesCollapsed: true,
          onToggleCollapse: () => { collapsed.value = !collapsed.value },
        }, { chats: () => h(ChatNavigation, { collapsed: collapsed.value, active: selected.value,
          onSelectChat: openRoom, onNewChat: () => { selected.value = true; chat.requestNewChat() } }),
        }),
      ]),
      h('main', { style: 'flex:1;min-width:0;display:flex;flex-direction:column;background:var(--color-surface);border-left:1px solid var(--color-rule)' }, [
        h('header', { class: 'pane-header', style: 'padding:10px;font-size:12px' }, selected.value ? chat.activeTarget : 'Agent session'),
        selected.value ? h(ChatActivity, { activity: { id: 'chats', kind: 'chat' }, active: true })
          : h('p', { style: 'padding:24px;font-size:12px' }, 'Select a chat in the sidebar.'),
      ]),
      h('aside', { 'data-editor-fixture': '', style: 'width:30%;min-width:100px;padding:16px;border-left:1px solid var(--color-rule);background:var(--color-surface);font-size:12px' }, 'Plan draft — unchanged'),
    ]
  },
})
app.use(createPinia()).mount('#app')
