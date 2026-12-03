import { projectChatLink } from '../services/projectChats.js'

// Only the item that owns focus can supply a project. A room can belong to
// a different project than the visible workspace. Ambiguous links stay empty.
export function focusedProject({ kind, workspace, config, projects, room, endpoint, subject, teamRoot, workspaceProject }) {
  const sharedKey = (id) => JSON.stringify(['team', teamRoot || '', id])
  if (kind === 'chat') {
    if (!room || !endpoint) return null
    const owners = projects.filter((project) => projectChatLink(project, endpoint) === room.toLowerCase())
    if (owners.length !== 1) return null
    return {
      key: sharedKey(owners[0].id),
      name: owners[0].title,
      subject: JSON.stringify([kind, endpoint, room]),
    }
  }
  if (!workspace || !subject || !['editor', 'agent', 'terminal', 'files'].includes(kind)) return null
  const name = workspace.split(/[/\\]/).filter(Boolean).at(-1)
  const shared = config?.project
  return {
    key: shared ? sharedKey(config.project) : JSON.stringify(['workspace', config?.id || workspace]),
    name: shared
      ? projects.find((project) => project.id === shared)?.title ||
        (workspaceProject?.id === shared && workspaceProject.title) || shared
      : name,
    subject: JSON.stringify([kind, subject]),
  }
}
