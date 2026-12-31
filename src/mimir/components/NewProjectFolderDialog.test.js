import { mount, flushPromises } from '@vue/test-utils'
import { invoke } from '@tauri-apps/api/core'
import { beforeEach, it, expect, vi } from 'vitest'
import { githubSignInHint } from '../../services/managedRepositories.js'
import NewProjectFolderDialog from './NewProjectFolderDialog.vue'

vi.mock('@tauri-apps/api/path', () => ({ homeDir: vi.fn(async () => '/home/me') }))
const url = 'https://github.com/company/acme'
let project, config, syncFailure, activate
beforeEach(() => {
  localStorage.clear()
  project = config = null
  syncFailure = false
  activate = vi.fn(async () => {})
  vi.mocked(invoke).mockReset().mockImplementation(async (cmd, args) => {
    if (cmd === 'github_connection_status') return { connected: true, login: 'alice' }
    if (cmd === 'team_repository_status') return { remoteUrl: 'git@github.com:company/team.git' }
    if (cmd === 'graph_get') return project
    if (cmd === 'graph_create') {
      project = { ...args.create, provenance: { scopeId: args.create.scopeId, sourceRevision: '1', sourcePath: '/graph/project.md' } }
      return project
    }
    if (cmd === 'graph_update') return { ...project, properties: args.patch.setProperties }
    if (cmd === 'workspace_config_load') return config
    if (cmd === 'workspace_config_save') return (config = args.config)
    if (cmd === 'project_repository_origin') return config && calls('project_repository_publish').length ? url : null
    if (cmd === 'project_repository_publish') return url
    if (cmd === 'managed_project_sync' && syncFailure) throw new Error('Offline')
    return null
  })
})
function render(team = true) {
  return mount(NewProjectFolderDialog, { props: { team, workspace: '/work/previous', activate },
    global: { stubs: { teleport: true } } })
}
const calls = cmd => invoke.mock.calls.filter(([name]) => name === cmd)
it('shows one loading message and only names the current step after ten seconds', async () => {
  const view = render()
  try {
    await flushPromises()
    const sync = Promise.withResolvers()
    const original = invoke.getMockImplementation()
    invoke.mockImplementation((cmd, args) => cmd === 'managed_project_sync' ? sync.promise : original(cmd, args))
    await view.get('input[autofocus]').setValue('Acme')
    vi.useFakeTimers({ toFake: ['setTimeout', 'clearTimeout'] })
    await view.get('form').trigger('submit')
    await flushPromises()
    expect(view.get('fieldset').classes()).toContain('invisible')
    expect(view.get('footer').classes()).toContain('invisible')
    expect(view.get('[role=status] .working-indicator').attributes('aria-hidden')).toBe('true')
    expect(view.get('[role=status]').text()).toBe('Creating Acme…')
    await vi.advanceTimersByTimeAsync(9999)
    expect(view.get('[role=status]').text()).toBe('Creating Acme…')
    await vi.advanceTimersByTimeAsync(1)
    expect(view.get('[role=status]').text()).toBe('Syncing files with GitHub…')
    expect(activate).not.toHaveBeenCalled()
    sync.resolve()
    await flushPromises()
    expect(activate).toHaveBeenCalledOnce()
    expect(view.emitted('close')).toHaveLength(1)
  } finally { view.unmount(); vi.useRealTimers() }
})

it('keeps the sign-in instructions visible instead of showing project creation', async () => {
  const signIn = Promise.withResolvers()
  const original = invoke.getMockImplementation()
  invoke.mockImplementation((cmd, args) => {
    if (cmd === 'github_connection_status') return { connected: false }
    if (cmd === 'github_connect') return signIn.promise
    return original(cmd, args)
  })
  const view = render()
  try {
    await flushPromises()
    await view.get('fieldset > button').trigger('click')
    expect(view.get('[role=status]').text()).toBe(githubSignInHint)
    expect(view.find('.working-indicator').exists()).toBe(false)
    signIn.resolve({ connected: true, login: 'alice' })
    await flushPromises()
    expect(view.find('[role=status]').exists()).toBe(false)
  } finally { view.unmount() }
})

it('switches defaults with scope and creates a private local folder without contacting GitHub for publication', async () => {
  const view = render()
  try {
    await flushPromises()
    await view.get('input[autofocus]').setValue('Acme')
    expect(view.get('#new-project-folder').element.value).toBe('/work/Acme')
    expect(view.get('input[type=checkbox]').element.checked).toBe(true)
    expect(view.get('[placeholder="owner/repository"]').element.value).toBe('company/Acme')
    await view.get('[role="combobox"][aria-label="Project visibility"]').trigger('click')
    await view.get('[data-graph-select-option="private:local"]').trigger('click')
    expect(view.get('input[type=checkbox]').element.checked).toBe(false)
    await view.get('form').trigger('submit')
    await flushPromises()
    expect(calls('project_repository_check')).toHaveLength(0)
    expect(calls('project_repository_publish')).toHaveLength(0)
    expect(calls('managed_project_sync')).toHaveLength(0)
    expect(project.scopeId).toBe('private:local')
    expect(config.project).toBe(project.id)
    expect(activate).toHaveBeenCalledWith('/work/Acme', project)
  } finally { view.unmount() }
})
it('can resume a published project after a failed push and preserves its graph and folder identity', async () => {
  let view = render()
  try {
    await flushPromises()
    await view.get('input[autofocus]').setValue('Acme')
    syncFailure = true
    await view.get('form').trigger('submit')
    await flushPromises()
    expect(view.get('[role=alert]').text()).toContain('Offline')
    expect(view.find('[role=status]').exists()).toBe(false)
    expect(view.get('fieldset').classes()).not.toContain('invisible')
    expect(view.get('footer').classes()).not.toContain('invisible')
    expect(activate).not.toHaveBeenCalled()
    const originalId = project.id
    view.unmount()
    view = render()
    syncFailure = false
    await view.get('form').trigger('submit')
    await flushPromises()
    expect(calls('graph_create')).toHaveLength(1)
    expect(calls('workspace_config_save')).toHaveLength(1)
    expect(calls('project_repository_check')).toHaveLength(1)
    expect(calls('project_repository_publish')).toHaveLength(1)
    expect(calls('project_folder_prepare').every(([, args]) => args.projectId === originalId)).toBe(true)
    expect(calls('graph_update')[0][1].patch.setProperties).toEqual({ repositories: [url], repositoryModes: { [url]: 'github' } })
    expect(activate).toHaveBeenCalledOnce()
  } finally { view.unmount() }
})

it('keeps the name editable after a collision and leaves the folder and graph untouched', async () => {
  const view = render()
  try {
    await flushPromises()
    const original = invoke.getMockImplementation()
    invoke.mockImplementation((cmd, args) => {
      if (cmd === 'project_repository_check') throw new Error('company/Acme already exists.')
      return original(cmd, args)
    })
    await view.get('input[autofocus]').setValue('Acme')
    await view.get('form').trigger('submit')
    await flushPromises()
    expect(view.get('[role=alert]').text()).toContain('already exists')
    expect(view.get('[placeholder="owner/repository"]').element.disabled).toBe(false)
    expect(calls('project_folder_prepare')).toHaveLength(0)
    expect(calls('graph_create')).toHaveLength(0)
  } finally { view.unmount() }
})
