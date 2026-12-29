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

async function openManualFolder(remoteUrl) {
  const status = { mode: 'manual', branch: 'main', remoteUrl }
  vi.mocked(invoke).mockReset().mockImplementation(async cmd => cmd === 'managed_project_status' ? status : null)
  const view = mount(FolderGitControl, { props: { workspace: '/acme', status }, global: { stubs: { teleport: true } } })
  await view.get('[data-files-git-mode]').trigger('click')
  await flushPromises()
  return view
}

it.each([
  'https://github.com/company/acme.git',
  'git@github.com:company/acme.git',
  'ssh://git@github.com/company/acme.git',
])('links the displayed origin %s to the GitHub repository in the browser', async remoteUrl => {
  const view = await openManualFolder(remoteUrl)
  try {
    const link = view.get('a')
    expect(link.text()).toBe(remoteUrl)
    expect(link.attributes()).toMatchObject({ href: 'https://github.com/company/acme', target: '_blank', rel: 'noopener noreferrer' })
  } finally { view.unmount() }
})

it('keeps a local origin visible as plain text', async () => {
  const view = await openManualFolder('/repos/acme.git')
  try {
    expect(view.text()).toContain('/repos/acme.git')
    expect(view.find('a').exists()).toBe(false)
  } finally { view.unmount() }
})

it('requires Apply before enabling GitHub sync and binds the change to the displayed origin', async () => {
  const url = 'https://github.com/company/acme'
  const view = await openManualFolder(url)
  try {
    await view.get('[role="combobox"][aria-label="Git mode on this computer"]').trigger('click')
    await view.get('[data-graph-select-option="github"]').trigger('click')
    expect(invoke.mock.calls.some(([cmd]) => cmd === 'managed_project_sync')).toBe(false)
    await view.get('form').trigger('submit')
    await flushPromises()
    expect(invoke).toHaveBeenCalledWith('managed_project_set_mode', { workspace: '/acme', mode: 'github', initialize: false, expectedOrigin: url })
    expect(invoke).toHaveBeenCalledWith('managed_project_sync', { workspace: '/acme' })
  } finally { view.unmount() }
})
