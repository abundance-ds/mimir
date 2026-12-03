import { flushPromises, mount } from '@vue/test-utils'
import { createPinia } from 'pinia'
import { invoke } from '@tauri-apps/api/core'
import { describe, expect, it, vi } from 'vitest'
import ProjectFolders from './ProjectFolders.vue'
import { projectNavigationKey } from '../../projectNavigation.js'

const project = { id: 'review', title: 'Review', kind: 'project', properties: {}, provenance: {
  scopeId: 'team:main', sourcePath: '/team/graph/review.md', sourceRevision: 'v1',
} }

async function openFolder(origin, publishError) {
  vi.mocked(invoke).mockReset().mockImplementation(async (cmd, args) => {
    if (cmd === 'project_repository_origin') return origin
    if (cmd === 'workspace_project_paths') return []
    if (cmd === 'team_repository_status') return { remoteUrl: 'git@github.com:company/team.git' }
    if (cmd === 'graph_update') return { ...project, properties: args.patch.setProperties }
    if (cmd === 'project_repository_publish') {
      if (publishError) throw new Error(publishError)
      return 'https://github.com/company/review'
    }
    return null
  })
  const wrapper = mount(ProjectFolders, { props: { project, workspace: '/local/review', linked: true },
    global: { plugins: [createPinia()], provide: { [projectNavigationKey]: { attach: vi.fn() } } } })
  await flushPromises()
  return wrapper
}
const click = (wrapper, text) => wrapper.findAll('button').find(item => item.text() === text).trigger('click')

describe('Project repository actions', () => {
  it('prefills a detected origin and saves only the shared URL at the displayed revision', async () => {
    const view = await openFolder('git@github.com:Company/Review.git')
    await click(view, 'Link repository…')
    expect(view.get('input').element.value).toBe('https://github.com/company/review')
    expect(invoke.mock.calls.some(([cmd]) => cmd === 'graph_update')).toBe(false)
    await view.get('form').trigger('submit')
    await flushPromises()
    expect(invoke).toHaveBeenCalledWith('graph_update', expect.objectContaining({ patch: {
      id: 'review', expectedRevision: 'v1', expectedSourcePath: '/team/graph/review.md',
      setProperties: { repositories: ['https://github.com/company/review'] },
    } }))
    expect(invoke.mock.calls.some(([cmd]) => cmd === 'project_repository_publish')).toBe(false)
    view.unmount()
  })

  it('saves the new repository to the Project and syncs the selected folder after confirmation', async () => {
    const view = await openFolder('')
    await click(view, 'Share folder…')
    await flushPromises()
    await view.get('form').trigger('submit')
    await flushPromises()
    const commands = invoke.mock.calls.map(([command]) => command)
    expect(commands.filter(cmd => ['project_repository_publish', 'graph_update', 'managed_project_sync'].includes(cmd)))
      .toEqual(['project_repository_publish', 'graph_update', 'managed_project_sync'])
    expect(invoke).toHaveBeenCalledWith('managed_project_sync', { workspace: '/local/review' })
    expect(view.find('[role="alert"]').exists()).toBe(false)
    view.unmount()
  })

  it('publishes only after explicit submission and keeps the owner editable after denial', async () => {
    const view = await openFolder('', 'GitHub denied repository creation.')
    await click(view, 'Share folder…')
    await flushPromises()
    expect(view.get('input').element.value).toBe('company/review')
    expect(invoke.mock.calls.some(([cmd]) => cmd === 'project_repository_publish')).toBe(false)
    await view.get('form').trigger('submit')
    await flushPromises()
    expect(invoke).toHaveBeenCalledWith('project_repository_publish', { workspace: '/local/review', repository: 'company/review' })
    expect(view.get('[role="alert"]').text()).toContain('denied')
    expect(view.get('input').element.value).toBe('company/review')
    expect(invoke.mock.calls.some(([cmd]) => cmd === 'graph_update' || cmd === 'managed_project_sync')).toBe(false)
    view.unmount()
  })
})
