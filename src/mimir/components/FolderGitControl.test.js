import { mount, flushPromises } from '@vue/test-utils'
import { invoke } from '@tauri-apps/api/core'
import { expect, it, vi } from 'vitest'
import FolderGitControl from './FolderGitControl.vue'

it('can initialize local auto-commit and switch to manual Git without a GitHub request', async () => {
  let status = { mode: 'none', state: 'notRepository', root: '/acme' }
  vi.mocked(invoke).mockReset().mockImplementation(async (cmd, args) => {
    if (cmd === 'managed_project_set_mode') status = { mode: args.mode, state: 'synced', root: '/acme' }
    if (cmd === 'managed_project_status' || cmd === 'managed_project_set_mode') return status
    return null
  })
  const view = mount(FolderGitControl, { props: { workspace: '/acme', status }, global: { stubs: { teleport: true } } })
  try {
    await view.get('[data-files-git-mode]').trigger('click')
    await flushPromises()
    expect(view.get('button[type=submit]').text()).toBe('Initialize Git')
    await view.get('form').trigger('submit')
    await flushPromises()
    expect(invoke).toHaveBeenCalledWith('managed_project_set_mode', { workspace: '/acme', mode: 'local', initialize: true })
    await view.setProps({ status })
    expect(view.get('[data-files-git-mode]').attributes('title')).toBe('Auto-commit locally')
    await view.get('[data-files-git-mode]').trigger('click')
    await flushPromises()
    await view.get('[role="combobox"][aria-label="Git mode on this computer"]').trigger('click')
    await view.get('[data-graph-select-option="manual"]').trigger('click')
    await view.get('form').trigger('submit')
    await flushPromises()
    expect(invoke).toHaveBeenCalledWith('managed_project_set_mode', { workspace: '/acme', mode: 'manual', initialize: false })
    expect(invoke.mock.calls.some(([cmd]) => /github|publish|project_sync/.test(cmd))).toBe(false)
  } finally { view.unmount() }
})

it('requires Apply before enabling GitHub sync and binds the change to the displayed origin', async () => {
  const url = 'https://github.com/company/acme'
  const status = { mode: 'manual', branch: 'main', remoteUrl: url }
  vi.mocked(invoke).mockReset().mockImplementation(async cmd => cmd === 'managed_project_status' ? status : null)
  const view = mount(FolderGitControl, { props: { workspace: '/acme', status }, global: { stubs: { teleport: true } } })
  try {
    await view.get('[data-files-git-mode]').trigger('click')
    await flushPromises()
    await view.get('[role="combobox"][aria-label="Git mode on this computer"]').trigger('click')
    await view.get('[data-graph-select-option="github"]').trigger('click')
    expect(invoke.mock.calls.some(([cmd]) => cmd === 'managed_project_sync')).toBe(false)
    await view.get('form').trigger('submit')
    await flushPromises()
    expect(invoke).toHaveBeenCalledWith('managed_project_set_mode', { workspace: '/acme', mode: 'github', initialize: false, expectedOrigin: url })
    expect(invoke).toHaveBeenCalledWith('managed_project_sync', { workspace: '/acme' })
  } finally { view.unmount() }
})
