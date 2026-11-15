import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { createPinia, setActivePinia } from 'pinia'
import { flushPromises, mount } from '@vue/test-utils'
import { nextTick } from 'vue'
import { invoke } from '@tauri-apps/api/core'
import { useBusinessGraphStore } from '../../stores/businessGraph.js'
import { useChatStore } from '../../stores/chat.js'
import { useSettingsStore } from '../../stores/settings.js'
import ChatNavigation from './ChatNavigation.vue'

const projectsApi = vi.hoisted(() => ({ loadProjectChats: vi.fn(), saveProjectChat: vi.fn() }))
vi.mock('../../services/projectChats.js', async original => ({ ...(await original()), ...projectsApi }))
let wrapper, chat, graph
const endpoint = 'wss://chat.example/webirc'
const projects = [
  { id: 'website', kind: 'project', title: 'Website redesign', properties: { chatChannel: '#website', chatEndpoint: endpoint } },
  { id: 'ops', kind: 'project', title: 'Operations', properties: { chatChannel: '#operations', chatEndpoint: endpoint } },
]
const targets = [
  { id: '#general', kind: 'channel', joined: true, unreadCount: 0 },
  { id: '#website', kind: 'channel', joined: true, unreadCount: 3, firstUnreadId: 'first-web', lastMessageAt: '2026-11-13T10:42:00Z' },
  { id: '#operations', kind: 'channel', joined: true, unreadCount: 8, firstUnreadId: 'first-ops', lastMessageAt: '2026-11-12T10:42:00Z', muted: true },
]
beforeEach(() => {
  setActivePinia(createPinia())
  vi.clearAllMocks()
  projectsApi.loadProjectChats.mockResolvedValue(structuredClone(projects))
  graph = useBusinessGraphStore()
  graph.status = { scopes: [{ kind: 'team', id: 'team' }], graphRevision: 1 }
  graph.workspaceProjectId = 'website'
  graph.teamRoot = '/team'
  chat = useChatStore()
  chat.config = { enabled: true, endpoint, account: 'paul' }
  chat.status = { state: 'connected' }
  chat.targets = structuredClone(targets)
  chat.activeTarget = '#general'
  vi.mocked(invoke).mockImplementation(async (name, args) => {
    if (name === 'chat_messages') return [{ id: `last-${args.target}`, senderNick: 'Anna', body: 'The revised plan is ready.' }]
    if (name === 'chat_targets') return structuredClone(targets)
    return undefined
  })
})
afterEach(() => { wrapper?.unmount(); document.body.innerHTML = '' })
async function render(props = {}) {
  wrapper = mount(ChatNavigation, { props, attachTo: document.body })
  await flushPromises()
  return wrapper
}
const click = async selector => { document.querySelector(selector).click(); await flushPromises() }

describe('Chat sidebar and unread directory', () => {
  it('collapses with the saved setting and keeps unread and new-chat access available', async () => {
    await render()
    const settings = useSettingsStore()
    const set = vi.spyOn(settings, 'set')
    const toggle = wrapper.get('[data-chat-toggle]')
    toggle.element.focus()
    await toggle.trigger('click')
    expect(set).toHaveBeenCalledWith('sidebarChatsCollapsed', true)
    expect(toggle.attributes('aria-expanded')).toBe('false')
    expect(document.activeElement).toBe(toggle.element)
    expect(wrapper.find('[data-chat-room]').exists()).toBe(false)
    expect(wrapper.find('[data-chat-all]').exists()).toBe(false)
    expect(wrapper.get('[data-chat-unread]').attributes('aria-label')).toBe('2 unread chats')
    await wrapper.get('[data-chat-unread]').trigger('click'); await flushPromises()
    expect(document.querySelectorAll('[data-directory-room]')).toHaveLength(2)
    expect(chat.activeTarget).toBe('#general')
    await click('[aria-label="Close chat list"]')
    await wrapper.get('[aria-label="New channel or message"]').trigger('click')
    expect(wrapper.emitted('newChat')).toHaveLength(1)
    wrapper.unmount()
    await render()
    expect(wrapper.get('[data-chat-toggle]').attributes('aria-expanded')).toBe('false')
    await wrapper.setProps({ collapsed: true })
    expect(wrapper.find('[data-chat-rail]').exists()).toBe(true)
    await wrapper.setProps({ collapsed: false })
    expect(wrapper.find('[data-chat-room]').exists()).toBe(false)
    await wrapper.get('[data-chat-toggle]').trigger('click')
    expect(wrapper.findAll('[data-chat-room]')).toHaveLength(2)
  })

  it('moves from search to rooms with the keyboard and offers a route from an empty unread list', async () => {
    await render()
    await wrapper.get('[data-chat-unread]').trigger('click'); await flushPromises()
    document.activeElement.dispatchEvent(new KeyboardEvent('keydown', { key: 'ArrowDown', bubbles: true }))
    expect(document.activeElement.dataset.directoryRoom).toBe('#website')
    document.activeElement.dispatchEvent(new KeyboardEvent('keydown', { key: 'ArrowDown', bubbles: true }))
    expect(document.activeElement.dataset.directoryRoom).toBe('#operations')
    document.activeElement.dispatchEvent(new KeyboardEvent('keydown', { key: 'ArrowUp', bubbles: true }))
    expect(document.activeElement.dataset.directoryRoom).toBe('#website')
    chat.targets = chat.targets.map(room => ({ ...room, unreadCount: 0 }))
    await nextTick()
    await click('.directory-empty button')
    expect(document.querySelectorAll('[data-directory-room]')).toHaveLength(3)
  })

  it('shows General and the shared Project room directly, counting chats rather than messages', async () => {
    await render()
    expect(wrapper.findAll('[data-chat-room]').map(row => row.attributes('data-chat-room'))).toEqual(['#general', '#website'])
    expect(wrapper.get('[data-chat-unread]').text()).toBe('2 unread chats')
    expect(wrapper.get('[data-chat-room="#website"] .nav-label').text()).toBe('Website redesign')
    expect(wrapper.get('[data-chat-room="#website"] .room-context').text()).toBe('#website')
    await wrapper.get('[data-chat-room="#website"]').trigger('click')
    expect(wrapper.emitted('selectChat')).toEqual([['#website', { messageId: 'first-web' }]])
  })

  it('previews unread rooms without selecting them or marking them read', async () => {
    await render()
    await wrapper.get('[data-chat-unread]').trigger('click')
    await flushPromises()
    expect(document.querySelectorAll('[data-directory-room]')).toHaveLength(2)
    expect(document.body.textContent).toContain('Website redesign')
    expect(document.body.textContent).toContain('Anna: The revised plan is ready.')
    expect(document.body.textContent).toContain('Muted')
    expect(chat.activeTarget).toBe('#general')
    await chat.markRead('latest', '#website')
    expect(vi.mocked(invoke).mock.calls.some(([name]) => ['chat_mark_read', 'chat_set_active'].includes(name))).toBe(false)
    await click('[data-directory-room="#operations"]')
    expect(wrapper.emitted('selectChat')).toEqual([['#operations', { messageId: 'first-ops' }]])
    expect(graph.workspaceProjectId).toBe('website')
    expect(chat.navigationOpen).toBe(false)
  })

  it('updates unread rows live, supports search, and retains an empty state', async () => {
    await render()
    await wrapper.get('[data-chat-unread]').trigger('click')
    await flushPromises()
    const search = document.querySelector('#chat-directory-search')
    search.value = 'operations'; search.dispatchEvent(new Event('input'))
    await nextTick()
    expect(document.querySelectorAll('[data-directory-room]')).toHaveLength(1)
    chat.targets = chat.targets.map(room => ({ ...room, unreadCount: 0 }))
    await nextTick()
    expect(wrapper.find('[data-chat-unread]').exists()).toBe(false)
    search.value = ''; search.dispatchEvent(new Event('input')); await nextTick()
    expect(document.body.textContent).toContain('No unread chats.')
  })

  it('opens the same directory in rail mode and returns keyboard focus on Escape', async () => {
    await render({ collapsed: true })
    const trigger = wrapper.get('[data-chat-rail] button')
    trigger.element.focus()
    await trigger.trigger('click'); await flushPromises()
    expect(document.activeElement.id).toBe('chat-directory-search')
    document.activeElement.dispatchEvent(new KeyboardEvent('keydown', { key: 'Escape', bubbles: true }))
    await nextTick()
    expect(document.querySelector('[role="dialog"]')).toBeNull()
    expect(document.activeElement).toBe(trigger.element)
  })

  it('keeps cached previews and room access available offline', async () => {
    chat.status.state = 'disconnected'
    await render()
    await wrapper.get('[data-chat-unread]').trigger('click'); await flushPromises()
    expect(document.body.textContent).toContain('Offline. Saved messages remain available.')
    await click('[data-directory-room="#operations"]')
    expect(wrapper.emitted('selectChat')[0][0]).toBe('#operations')
    expect(vi.mocked(invoke).mock.calls.some(([name]) => name === 'chat_join')).toBe(false)
  })

  it('does not create a room until the user explicitly sets up a shared Project chat', async () => {
    projectsApi.loadProjectChats.mockResolvedValue([{ ...projects[0], properties: {} }])
    projectsApi.saveProjectChat.mockResolvedValue(projects[0])
    await render()
    expect(vi.mocked(invoke).mock.calls.some(([name]) => name === 'chat_create_channel')).toBe(false)
    await wrapper.get('[data-project-chat-setup]').trigger('click'); await flushPromises()
    const field = document.querySelector('#project-chat-channel')
    field.value = 'website'; field.dispatchEvent(new Event('input')); await nextTick()
    document.querySelector('form').dispatchEvent(new Event('submit', { bubbles: true, cancelable: true }))
    await flushPromises()
    expect(projectsApi.saveProjectChat).toHaveBeenCalledWith(expect.objectContaining({ id: 'website' }), endpoint, '#website')
    expect(invoke).toHaveBeenCalledWith('chat_join', { target: '#website' })
    expect(wrapper.emitted('selectChat')).toEqual([['#website']])
  })

  it('does not show project setup for folders without a shared Project', async () => {
    graph.workspaceProjectId = ''
    await render()
    expect(wrapper.find('[data-project-chat-setup]').exists()).toBe(false)
    expect(wrapper.findAll('[data-chat-room]')).toHaveLength(1)
  })

  it('retains the form and reports a partial result if the shared link write fails', async () => {
    projectsApi.loadProjectChats.mockResolvedValue([{ ...projects[0], properties: {} }])
    projectsApi.saveProjectChat.mockRejectedValue(new Error('Project revision changed.'))
    await render()
    await wrapper.get('[data-project-chat-setup]').trigger('click'); await flushPromises()
    const create = [...document.querySelectorAll('.directory-filters button')].find(button => button.textContent === 'New channel')
    create.click(); await nextTick()
    const field = document.querySelector('#project-chat-channel')
    field.value = 'website'; field.dispatchEvent(new Event('input')); await nextTick()
    document.querySelector('form').dispatchEvent(new Event('submit', { bubbles: true, cancelable: true }))
    await flushPromises()
    expect(invoke).toHaveBeenCalledWith('chat_create_channel', { name: '#website', topic: 'Discussion for Website redesign' })
    expect(document.querySelector('[role="alert"]').textContent).toContain('Channel request sent for #website, but the project link could not be saved.')
    expect(document.querySelector('#project-chat-channel').value).toBe('website')
    expect(wrapper.emitted('selectChat')).toBeUndefined()
  })

  it('rejects a stale Project catalog when the team changes', async () => {
    let finish
    projectsApi.loadProjectChats.mockImplementationOnce(() => new Promise(resolve => { finish = resolve }))
    await render()
    graph.teamRoot = '/other-team'
    projectsApi.loadProjectChats.mockResolvedValue([])
    await flushPromises()
    finish(structuredClone(projects)); await flushPromises()
    expect(wrapper.find('[data-chat-room="#website"]').exists()).toBe(false)
    expect(wrapper.find('[data-project-chat-setup]').exists()).toBe(false)
  })
})
