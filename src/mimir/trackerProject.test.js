import { describe, it, expect } from 'vitest'
import { focusedProject } from './trackerProject.js'

const project = { id: 'alpha', title: 'Alpha', properties: { chatChannel: '#design', chatEndpoint: 'team' } }
const base = {
  workspace: '/A',
  config: { project: 'alpha', graphScope: 'workspace' },
  projects: [project],
  teamRoot: '/shared',
  endpoint: 'team',
}

describe('Tracker project ownership', () => {
  it('unifies a document and its linked room even with a different workspace selected', () => {
    const file = focusedProject({ ...base, kind: 'editor', subject: '/A/notes.md' })
    const chat = focusedProject({
      ...base,
      kind: 'chat',
      room: '#design',
      workspace: '/B',
      config: { project: 'beta' },
    })
    expect(chat.key).toBe(file.key)
    expect(chat.subject).not.toBe(file.subject)
    expect(chat.name).toBe('Alpha')
    const withoutChat = focusedProject({ ...base, projects: [], workspaceProject: project, kind: 'editor', subject: '/A/notes.md' })
    expect(withoutChat).toEqual(file)
  })
  it('does not assign global tools, DMs, other endpoints, or ambiguous channels', () => {
    for (const input of [
      { kind: 'tracker' },
      { kind: 'chat', room: 'bob' },
      { kind: 'chat', room: '#design', endpoint: 'elsewhere' },
      { kind: 'chat', room: '#design', projects: [project, { ...project, id: 'beta' }] },
    ]) {
      expect(focusedProject({ ...base, subject: 'item', ...input })).toBeNull()
    }
  })
  it('keeps same-named local workspaces distinct and uses durable workspace IDs when present', () => {
    const doc = { ...base, subject: 'draft', kind: 'editor', config: null }
    expect(focusedProject({ ...doc, workspace: '/one/report' }).key).not.toBe(
      focusedProject({ ...doc, workspace: '/two/report' }).key,
    )
    expect(focusedProject({ ...doc, workspace: '/new/A', config: { id: 'w1' } }).key).toBe(
      focusedProject({ ...doc, config: { id: 'w1' } }).key,
    )
  })
})
