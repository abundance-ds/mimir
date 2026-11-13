import { getGraphNode, queryGraph, updateGraphNode } from './businessGraph.js'

export function normalizeChatChannel(value) {
  const channel = `#${String(value || '').trim().replace(/^#/, '')}`.toLowerCase()
  if (!/^#[a-z0-9_.-]{1,63}$/.test(channel)) {
    throw new Error('Use 1–63 letters, numbers, dashes, underscores, or dots for the channel name.')
  }
  return channel
}

export function projectChatLink(project, endpoint) {
  const properties = project?.properties
  if (!properties?.chatChannel || properties.chatEndpoint !== endpoint) return ''
  try { return normalizeChatChannel(properties.chatChannel) } catch { return '' }
}

// Query only shared Projects, independently of the Graph UI's active filters.
// Details are reused by source revision; unchanged projects require no reads.
export async function loadProjectChats(scopeIds, cache = new Map()) {
  if (!scopeIds.length) return []
  const summaries = []
  let revision
  for (;;) {
    const page = await queryGraph({ scopeIds, kinds: ['project'], limit: 500,
      offset: summaries.length, order: { sortBy: 'title', direction: 'asc' } })
    if (revision !== undefined && page?.graphRevision !== revision) {
      throw new Error('Projects changed during loading. Try again.')
    }
    revision = page?.graphRevision
    const items = page?.items || []
    summaries.push(...items)
    if (!items.length || summaries.length >= (page?.total ?? summaries.length)) break
  }
  const projects = []
  for (let offset = 0; offset < summaries.length; offset += 4) {
    const batch = await Promise.all(summaries.slice(offset, offset + 4).map(async summary => {
      const key = `${summary.sourcePath}\0${summary.sourceRevision}`
      let node = summary.sourceRevision ? cache.get(key) : null
      if (!node) {
        node = await getGraphNode(summary.id)
        // Never silently bind to a duplicate id in another scope/source.
        if (node?.kind !== 'project' || node.provenance?.sourcePath !== summary.sourcePath
          || !scopeIds.includes(node.provenance?.scopeId)) return null
        cache.set(key, node)
      }
      return node
    }))
    projects.push(...batch.filter(Boolean))
  }
  const live = new Set(summaries.map(row => `${row.sourcePath}\0${row.sourceRevision}`))
  for (const key of cache.keys()) if (!live.has(key)) cache.delete(key)
  return projects
}

export async function saveProjectChat(project, endpoint, channel) {
  return updateGraphNode({
    id: project.id,
    expectedSourcePath: project.provenance.sourcePath,
    expectedRevision: project.provenance.sourceRevision,
    setProperties: { chatChannel: normalizeChatChannel(channel), chatEndpoint: endpoint },
  })
}
