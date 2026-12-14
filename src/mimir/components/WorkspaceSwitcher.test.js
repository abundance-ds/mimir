import { mount } from '@vue/test-utils'
import { afterEach, describe, expect, it, vi } from 'vitest'
import WorkspaceSwitcher from './WorkspaceSwitcher.vue'
import { projectNavigationKey } from '../projectNavigation.js'
import { SHORTCUTS, shortcutKeys } from '../../shared/shortcuts.js'

function render(props = {}, navigation = null) {
  return mount(WorkspaceSwitcher, {
    attachTo: document.body,
    global: { provide: { [projectNavigationKey]: navigation } },
    props: {
      workspaceName: 'mimir',
      workspacePath: '/work/mimir',
      recentWorkspaces: [
        { name: 'mimir', path: '/work/mimir', current: true },
        { name: 'other-project', path: '/work/other-project' },
      ],
      ...props,
    },
  })
}

afterEach(() => {
  document.body.innerHTML = ''
})

describe('WorkspaceSwitcher', () => {
  it.each([false, true])('shows the project shortcut with collapsed=%s', collapsed => {
    const wrapper = render({ collapsed })
    const keys = shortcutKeys(SHORTCUTS.find(binding => binding.id === 'switch-project')).join(' ')
    expect(wrapper.get('[data-sidebar-workspace]').attributes('title')).toBe(`Switch project (${keys})\n/work/mimir`)
    wrapper.unmount()
  })

  it('opens as a focused project filter without repeating current-project detail', async () => {
    const wrapper = render()
    await wrapper.get('[data-sidebar-workspace]').trigger('click')

    const popover = document.body.querySelector('[data-project-switcher-menu]')
    const input = popover.querySelector('[data-project-search]')
    expect(document.activeElement).toBe(input)
    expect(popover.textContent).not.toContain('Current project')
    expect(popover.textContent).not.toContain('Activities')
    expect(popover.textContent).toContain('other-project')
    expect(popover.textContent).toContain('/work')

    popover.querySelector('[data-project-path="/work/other-project"]').click()
    expect(wrapper.emitted('openWorkspace')).toEqual([['/work/other-project']])
    wrapper.unmount()
  })

  it('shows scope icons independently of the local folder path', async () => {
    const wrapper = render({
      recentWorkspaces: [
        { name: 'Atlas', path: '/work/repo', project: { id: 'a', scopeId: 'team:main' } },
        { name: 'Notes', project: { id: 'b', scopeId: 'private:me' } },
        { name: 'scratch', path: '/work/scratch' },
        { name: 'Repository', path: '/work/local', project: { id: 'c', scopeId: 'project:local' } },
      ],
    })
    await wrapper.get('[data-sidebar-workspace]').trigger('click')

    const menu = document.querySelector('[data-project-switcher-menu]')
    const icons = [...menu.querySelectorAll('[role="img"]')]
    expect(icons.map(icon => icon.getAttribute('aria-label'))).toEqual(['Team', 'Private', 'No project', 'Workspace'])
    for (const icon of icons) expect(icon.title).toBe(icon.getAttribute('aria-label'))
    const team = menu.querySelector('[data-project-path="/work/repo"]')
    expect(team.firstElementChild.textContent.trim()).toBe('Atlas')
    expect(team.lastElementChild).toBe(icons[0])
    expect(team.textContent).toContain('/work/repo')
    expect(team.textContent).not.toContain('Team')
    expect(menu.textContent).toContain('No local folder')
    expect(menu.textContent).toContain('/work/local')
    wrapper.unmount()
  })

  it('keeps the scope of a second linked folder but opens that folder by path', async () => {
    const wrapper = render({
      recentWorkspaces: [{ name: 'copy', path: '/work/copy', linkedProject: { id: 'a', scopeId: 'team:main' } }],
    })
    await wrapper.get('[data-sidebar-workspace]').trigger('click')
    const folder = document.querySelector('[data-project-path="/work/copy"]')
    expect(folder.querySelector('[aria-label="Team"]')).not.toBeNull()
    folder.click()
    expect(wrapper.emitted('openWorkspace')).toEqual([['/work/copy']])
    expect(wrapper.emitted('openProject')).toBeUndefined()
    wrapper.unmount()
  })

  it('keeps the GitHub action separate from switching, only for portable projects without folders', async () => {
    const url = 'https://github.com/company/work'
    const project = { id: 'atlas', scopeId: 'team:main', repositories: [url, 'git@github.com:Company/Work.git', 'https://example.com/a/b'] }
    const getFiles = vi.fn()
    const wrapper = render({ recentWorkspaces: [
      { name: 'Atlas', project },
      { name: 'Local', project: { ...project, id: 'local' }, path: '/work/local' },
      { name: 'Invalid', project: { ...project, id: 'invalid', repositories: ['not a URL'] } },
      { name: 'Workspace', project: { ...project, id: 'scoped', scopeId: 'project:local' } },
    ] }, { getFiles })
    const trigger = wrapper.get('[data-sidebar-workspace]')
    await trigger.trigger('click')
    expect(document.querySelectorAll('[data-project-get-files]')).toHaveLength(1)
    document.querySelector('[data-project-menu-item]').click()
    expect(wrapper.emitted('openProject')).toEqual([[project]])
    expect(getFiles).not.toHaveBeenCalled()
    await trigger.trigger('click')
    document.querySelector('[data-project-get-files="atlas"]').click()
    await wrapper.vm.$nextTick()
    expect(getFiles).toHaveBeenCalledExactlyOnceWith(project, url)
    expect(wrapper.emitted('openProject')).toHaveLength(1)
    expect(document.querySelector('[data-project-switcher-menu]')).toBeNull()
    wrapper.unmount()
  })

  it('lets the keyboard choose a repository and backs out without starting a download', async () => {
    const project = { id: 'notes', scopeId: 'private:local', repositories: ['https://github.com/me/one', 'https://github.com/me/two'] }
    const getFiles = vi.fn()
    const wrapper = render({ recentWorkspaces: [{ name: 'Notes', project }] }, { getFiles })
    await wrapper.get('[data-sidebar-workspace]').trigger('click')
    const input = document.querySelector('[data-project-search]')
    const press = async key => {
      input.dispatchEvent(new KeyboardEvent('keydown', { key, bubbles: true }))
      await wrapper.vm.$nextTick()
    }
    await press('ArrowDown')
    await press('Enter')
    expect(document.querySelectorAll('[data-project-repository]')).toHaveLength(2)
    await press('Escape')
    expect(document.querySelector('[data-project-repository]')).toBeNull()
    expect(getFiles).not.toHaveBeenCalled()
    await press('Enter')
    await press('ArrowDown')
    expect(document.getElementById(input.getAttribute('aria-activedescendant')).textContent).toContain('me/two')
    await press('Enter')
    expect(getFiles).toHaveBeenCalledExactlyOnceWith(project, project.repositories[1])
    expect(wrapper.emitted('openProject')).toBeUndefined()
    wrapper.unmount()
  })

  it('keeps projects selectable during a download, with no second download action', async () => {
    const project = { id: 'notes', scopeId: 'private:local', repositories: ['https://github.com/me/notes'] }
    const getFiles = vi.fn()
    const wrapper = render({ recentWorkspaces: [{ name: 'Notes', project }] }, { getFiles, gettingFiles: true })
    await wrapper.get('[data-sidebar-workspace]').trigger('click')
    expect(document.querySelector('[data-project-get-files]').disabled).toBe(true)
    document.querySelector('[data-project-menu-item]').click()
    expect(wrapper.emitted('openProject')).toEqual([[project]])
    expect(getFiles).not.toHaveBeenCalled()
    wrapper.unmount()
  })

  it('shows eight recent projects but filters the complete retained list', async () => {
    const projects = [
      { name: 'mimir', path: '/work/mimir', current: true },
      ...Array.from({ length: 10 }, (_, index) => ({
        name: index === 9 ? 'deep-archive' : `project-${index}`,
        path: `/work/${index === 9 ? 'deep-archive' : `project-${index}`}`,
      })),
    ]
    const wrapper = render({ recentWorkspaces: projects })
    await wrapper.get('[data-sidebar-workspace]').trigger('click')

    const popover = document.body.querySelector('[data-project-switcher-menu]')
    expect(popover.querySelectorAll('[data-project-path]')).toHaveLength(8)

    const input = popover.querySelector('[data-project-search]')
    input.value = 'archive'
    input.dispatchEvent(new Event('input', { bubbles: true }))
    await wrapper.vm.$nextTick()

    expect(popover.querySelectorAll('[data-project-path]')).toHaveLength(1)
    expect(popover.textContent).toContain('deep-archive')
    wrapper.unmount()
  })

  it('uses Arrow keys and Return across projects and actions', async () => {
    const wrapper = render()
    await wrapper.get('[data-sidebar-workspace]').trigger('click')
    const input = document.body.querySelector('[data-project-search]')

    input.dispatchEvent(new KeyboardEvent('keydown', { key: 'Enter', bubbles: true }))
    expect(wrapper.emitted('openWorkspace')).toEqual([['/work/other-project']])

    await wrapper.get('[data-sidebar-workspace]').trigger('click')
    const reopenedInput = document.body.querySelector('[data-project-search]')
    reopenedInput.dispatchEvent(new KeyboardEvent('keydown', { key: 'End', bubbles: true }))
    reopenedInput.dispatchEvent(new KeyboardEvent('keydown', { key: 'Enter', bubbles: true }))
    expect(wrapper.emitted('createWorkspace')).toHaveLength(1)
    wrapper.unmount()
  })

  it('offers open and create project actions', async () => {
    const wrapper = render()
    await wrapper.get('[data-sidebar-workspace]').trigger('click')
    document.body.querySelector('[data-project-open-folder]').click()
    expect(wrapper.emitted('chooseWorkspace')).toHaveLength(1)

    await wrapper.get('[data-sidebar-workspace]').trigger('click')
    document.body.querySelector('[data-project-create]').click()
    expect(wrapper.emitted('createWorkspace')).toHaveLength(1)
    wrapper.unmount()
  })

  it('shows a missing project once, then removes it on the next open', async () => {
    const wrapper = render({
      recentWorkspaces: [
        { name: 'mimir', path: '/work/mimir', current: true },
        { name: 'removed', path: '/work/removed', missing: true },
      ],
    })
    await wrapper.get('[data-sidebar-workspace]').trigger('click')

    expect(wrapper.emitted('reconcileWorkspaces')).toHaveLength(1)
    const missing = document.body.querySelector('[data-project-path="/work/removed"]')
    expect(missing).not.toBeNull()
    expect(missing.disabled).toBe(true)
    expect(missing.textContent).toContain('removed - not found')

    const input = document.body.querySelector('[data-project-search]')
    input.dispatchEvent(new KeyboardEvent('keydown', { key: 'Enter', bubbles: true }))
    expect(wrapper.emitted('openWorkspace')).toBeUndefined()
    expect(wrapper.emitted('chooseWorkspace')).toHaveLength(1)

    await wrapper.get('[data-sidebar-workspace]').trigger('click')
    expect(document.body.querySelector('[data-project-switcher-menu]')).not.toBeNull()
    expect(document.body.querySelector('[data-project-path="/work/removed"]')).toBeNull()
    expect(wrapper.emitted('dismissMissingWorkspaces')).toEqual([[['/work/removed']]])
    wrapper.unmount()
  })

  it('shows a project that becomes missing while the selector is open', async () => {
    const wrapper = render()
    await wrapper.get('[data-sidebar-workspace]').trigger('click')

    await wrapper.setProps({
      recentWorkspaces: [
        { name: 'mimir', path: '/work/mimir', current: true },
        { name: 'other-project', path: '/work/other-project', missing: true },
      ],
    })

    expect(document.body.querySelector('[data-project-path="/work/other-project"]')?.textContent)
      .toContain('other-project - not found')

    await wrapper.get('[data-sidebar-workspace]').trigger('click')
    await wrapper.get('[data-sidebar-workspace]').trigger('click')
    expect(document.body.querySelector('[data-project-path="/work/other-project"]')).toBeNull()
    wrapper.unmount()
  })

  it('closes without trapping Tab focus', async () => {
    const wrapper = render()
    await wrapper.get('[data-sidebar-workspace]').trigger('click')
    const input = document.body.querySelector('[data-project-search]')
    input.dispatchEvent(new KeyboardEvent('keydown', { key: 'Tab', bubbles: true }))
    await wrapper.vm.$nextTick()

    expect(document.body.querySelector('[data-project-switcher-menu]')).toBeNull()
    wrapper.unmount()
  })

  it('keeps the same switcher available in rail mode', async () => {
    const wrapper = render({ collapsed: true })
    expect(wrapper.get('[data-sidebar-workspace]').text()).toBe('MI')
    await wrapper.get('[data-sidebar-workspace]').trigger('click')
    expect(document.body.querySelector('[data-project-switcher-menu]')).not.toBeNull()
    wrapper.unmount()
  })

  it('marks the current workspace when its folder is missing', () => {
    const wrapper = render({ workspaceMissing: true })

    expect(wrapper.get('[data-sidebar-workspace]').attributes('aria-label'))
      .toBe('Workspace unavailable: mimir')
    expect(wrapper.get('[data-sidebar-workspace]').text()).toContain('mimir - not found')
    expect(wrapper.get('[data-sidebar-workspace]').text()).toContain('/work/mimir')
    wrapper.unmount()
  })
})
