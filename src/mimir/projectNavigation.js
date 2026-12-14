import { basename, parentPath } from '../shared/utils/path.js'

// Provided by the workbench, which owns both the native workspace and Graph.
export const projectNavigationKey = Symbol('projectNavigation')

export function projectSwitcherRow({ name, path, project, linkedProject = project, missing }) {
  const title = name || basename(path)
  const scopeId = linkedProject?.scopeId || linkedProject?.provenance?.scopeId
  // A project title need not match its folder name. Only plain folder rows
  // already show the last path component as their title.
  const location = project ? path : parentPath(path?.replace(/[/\\]+$/, '')) || '/'
  return {
    key: `project:${project?.id || path}`,
    title: missing ? `${title} - not found` : title,
    path,
    meta: location || 'No local folder',
    projectScope: linkedProject ? scopeId?.split(':')[0] || 'linked' : 'none',
  }
}
