import { beforeEach, describe, expect, it, vi } from 'vitest'
import { invoke } from '@tauri-apps/api/core'
import { loadProjectChats, normalizeChatChannel, projectChatLink, saveProjectChat } from './projectChats.js'

const endpoint = 'wss://chat.example/webirc'
const project = { id: 'website', kind: 'project', title: 'Website', properties: {},
  provenance: { scopeId: 'team', sourcePath: '/team/website.md', sourceRevision: 'r1' } }
const summary = { id: project.id, sourcePath: project.provenance.sourcePath, sourceRevision: 'r1' }
beforeEach(() => { vi.mocked(invoke).mockReset() })

describe('shared Project chats', () => {
  it('binds channel links to the server and rejects unsafe names', () => {
    expect(normalizeChatChannel(' Website-Redesign ')).toBe('#website-redesign')
    expect(() => normalizeChatChannel('#a\r\nJOIN #private')).toThrow()
    expect(() => normalizeChatChannel('a'.repeat(64))).toThrow()
    const node = { ...project, properties: { chatChannel: '#website', chatEndpoint: endpoint } }
    expect(projectChatLink(node, endpoint)).toBe('#website')
    expect(projectChatLink(node, 'wss://other.example/webirc')).toBe('')
  })

  it('loads shared Projects independently of UI filters and caches by source revision', async () => {
    vi.mocked(invoke).mockImplementation(async command => command === 'graph_query'
      ? { items: [summary], total: 1, graphRevision: 1 } : project)
    const cache = new Map()
    expect(await loadProjectChats(['team'], cache)).toEqual([project])
    expect(await loadProjectChats(['team'], cache)).toEqual([project])
    expect(invoke).toHaveBeenCalledWith('graph_query', expect.objectContaining({ query: expect.objectContaining({ scopeIds: ['team'], kinds: ['project'] }) }))
    expect(vi.mocked(invoke).mock.calls.filter(([name]) => name === 'graph_get')).toHaveLength(1)
  })

  it('does not substitute a private record with the same id', async () => {
    vi.mocked(invoke).mockImplementation(async command => command === 'graph_query'
      ? { items: [summary], total: 1 } : { ...project, provenance: { ...project.provenance, scopeId: 'private', sourcePath: '/private/website.md' } })
    expect(await loadProjectChats(['team'])).toEqual([])
    expect(await loadProjectChats([])).toEqual([])
  })

  it('pages the catalog and refuses a mixed-revision result', async () => {
    vi.mocked(invoke).mockResolvedValueOnce({ items: [summary], total: 2, graphRevision: 1 })
      .mockResolvedValueOnce({ items: [{ ...summary, id: 'second' }], total: 2, graphRevision: 2 })
    await expect(loadProjectChats(['team'])).rejects.toThrow('Projects changed')
  })

  it('saves only the link with the exact Project source and revision', async () => {
    await saveProjectChat(project, endpoint, 'Website')
    expect(invoke).toHaveBeenCalledWith('graph_update', expect.objectContaining({ patch: {
      id: 'website', expectedSourcePath: '/team/website.md', expectedRevision: 'r1',
      setProperties: { chatChannel: '#website', chatEndpoint: endpoint },
    } }))
  })
})
