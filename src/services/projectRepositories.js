import { invoke } from '@tauri-apps/api/core'
import { queryGraph } from './businessGraph.js'

// One portable identity for GitHub's HTTPS and SSH forms. Never store credentials.
export function githubRepository(value) {
  const match = /^(?:https:\/\/github\.com\/|git@github\.com:|ssh:\/\/git@github\.com\/)([\w.-]+)\/([\w.-]+?)\/?$/i.exec(String(value || '').trim())
  if (!match) return ''
  const owner = match[1], name = match[2].replace(/\.git$/i, '')
  if (!owner || !name || /^\.+$/.test(owner) || /^\.+$/.test(name)) return ''
  return `https://github.com/${owner}/${name}`.toLowerCase()
}

export const projectOrigin = workspace => invoke('project_repository_origin', { workspace })
export const cloneProjectRepository = (remoteUrl, destination) =>
  invoke('project_repository_clone', { remoteUrl, destination })

export async function workspaceProjectCatalog(scopeIds) {
  const items = []
  do {
    const page = await queryGraph({ scopeIds, kinds: ['project'], offset: items.length, limit: 500 })
    if (!Array.isArray(page?.items)) return items
    items.push(...page.items)
    if (page.items.length < 500 || items.length >= page.total) break
  } while (true)
  return items
}

export function projectsForOrigin(projects, origin) {
  const url = githubRepository(origin)
  return url ? projects.filter(project => Array.isArray(project.repositories)
    && project.repositories.some(repository => githubRepository(repository) === url)) : []
}

export function publishProjectRepository(workspace, repository) {
  return invoke('project_repository_publish', { workspace, repository })
}
