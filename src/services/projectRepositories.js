import { invoke } from '@tauri-apps/api/core'
import { queryGraph, getGraphNode, updateGraphNode } from './businessGraph.js'
import { projectWorkspacePaths } from './workspaceConfig.js'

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

// Home reads a Graph node. Navigation reads the corresponding summary.
export function projectRepositoryUrls(project) {
  const links = project?.properties?.repositories ?? project?.repositories
  return Array.isArray(links) ? [...new Set(links.map(githubRepository).filter(Boolean))] : []
}

export async function projectFoldersByOrigin(projectId) {
  const folders = await projectWorkspacePaths(projectId)
  const entries = await Promise.all((folders || []).map(async ({ path }) => [githubRepository(await projectOrigin(path)), path]))
  return Object.fromEntries(entries.filter(([url]) => url))
}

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
  return url ? projects.filter(project => projectRepositoryUrls(project).includes(url)) : []
}

export function publishProjectRepository(workspace, repository, expectedProjectId) {
  return invoke('project_repository_publish', { workspace, repository, ...(expectedProjectId ? { expectedProjectId } : {}) })
}

export function checkoutMode(project, url) {
  const mode = project?.properties?.repositoryModes?.[githubRepository(url)]
  return ['github', 'local'].includes(mode) ? mode : 'manual'
}

export async function saveRepositoryMode(project, url, mode, { link = false } = {}) {
  const repository = githubRepository(url)
  const current = await getGraphNode(project.id)
  if (!repository || current?.kind !== 'project' || current.provenance.sourcePath !== project.provenance.sourcePath) {
    throw new Error('The project has changed. Open it again.')
  }
  const repositories = projectRepositoryUrls(current)
  if (!repositories.includes(repository) && !link) throw new Error('This repository is no longer linked to the project.')
  if (repositories.includes(repository) && checkoutMode(current, repository) === mode) return current
  return updateGraphNode({
    id: current.id, expectedSourcePath: current.provenance.sourcePath, expectedRevision: current.provenance.sourceRevision,
    setProperties: {
      ...(repositories.includes(repository) ? {} : { repositories: [...repositories, repository] }),
      repositoryModes: { ...current.properties?.repositoryModes, [repository]: mode },
    },
  })
}
