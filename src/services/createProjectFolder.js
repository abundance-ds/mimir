import { invoke } from '@tauri-apps/api/core'
import { createGraphNode, getGraphNode } from './businessGraph.js'
import { githubRepository, projectOrigin, publishProjectRepository, saveRepositoryMode } from './projectRepositories.js'
import { loadWorkspaceConfig, saveWorkspaceConfig } from './workspaceConfig.js'
import { syncManagedProject } from './managedRepositories.js'

// The dialog keeps this draft across restarts. The native folder reservation and
// the explicit graph ID let each step safely resume after a partial success.
export async function createProjectFolder(draft, checkpoint, report = () => {}) {
  const { id, title, path, scopeId, repository, sync } = draft
  if (sync && !draft.prepared) {
    report('Checking the GitHub repository name…')
    await invoke('project_repository_check', { repository })
  }
  report('Setting up the local project…')
  await invoke('project_folder_prepare', { workspace: path, projectId: id })
  checkpoint({ prepared: true })
  let project = await getGraphNode(id)
  if (project && (project.kind !== 'project' || project.provenance.scopeId !== scopeId)) {
    throw new Error('The project record has changed. Open the project from the switcher.')
  }
  if (!project) project = await createGraphNode({ id, kind: 'project', title, scopeId })
  const config = await loadWorkspaceConfig(path)
  if (config?.project && config.project !== id) throw new Error('The folder now belongs to another project.')
  if (!config?.project) {
    await saveWorkspaceConfig(path, { id: config?.id, project: id, graphScope: scopeId === 'team:main' ? 'team' : 'workspace' })
  }
  if (sync) {
    const expected = githubRepository('https://github.com/' + repository)
    let url
    if (draft.published) {
      report('Checking the GitHub repository…')
      url = githubRepository(await projectOrigin(path))
      if (!url || url !== expected) throw new Error('The published repository changed. Open the folder to review its Git settings.')
    } else {
      report('Creating the private GitHub repository…')
      url = await publishProjectRepository(path, repository, id)
      checkpoint({ published: true })
    }
    report('Syncing files with GitHub…')
    await syncManagedProject(path)
    report('Saving the repository link…')
    project = await saveRepositoryMode(project, url, 'github', { link: true })
  } else if (githubRepository(await projectOrigin(path))) {
    throw new Error('This folder already has a GitHub origin. Finish setup with sync enabled.')
  }
  return project
}
