import { beforeEach, describe, expect, it } from 'vitest'
import { mount } from '@vue/test-utils'
import { createPinia, setActivePinia } from 'pinia'
import { useWorkbenchStore } from '../../../stores/workbench.js'
import AppHeader from './AppHeader.vue'

describe('embedded editor header', () => {
  beforeEach(() => {
    setActivePinia(createPinia())
  })

  function render() {
    const pinia = createPinia()
    setActivePinia(pinia)
    return mount(AppHeader, {
      props: {
        embedded: true,
        hideSidebar: true,
        tabs: [],
      },
      global: { plugins: [pinia] },
    })
  }

  it.each(['expanded', 'rail'])('leaves Main restore in its rail when Sidebar is %s', async (sidebar) => {
    const wrapper = render()
    const workbench = useWorkbenchStore()
    workbench.setPaneState('sidebar', sidebar)
    workbench.setPaneState('activity', 'rail')
    await wrapper.vm.$nextTick()
    expect(wrapper.classes()).toContain('pane-header')
    expect(wrapper.find('[data-editor-restore-cluster]').exists()).toBe(false)
    expect(wrapper.find('[data-editor-action="restore-activity"]').exists()).toBe(false)
    expect(wrapper.find('[data-editor-action="restore-sidebar"]').exists()).toBe(false)
    expect(wrapper.get('[data-editor-action="expand"]').attributes('title')).toBe('Restore split')
  })

  it('keeps the generic drag spacer only in the standalone window header', () => {
    const pinia = createPinia()
    setActivePinia(pinia)
    const wrapper = mount(AppHeader, {
      props: { embedded: false, hideSidebar: true, tabs: [] },
      global: { plugins: [pinia] },
    })

    expect(wrapper.get('[data-header-drag-spacer]').exists()).toBe(true)
  })

  it('shows Render and external browser actions for source, and Refresh for rendered HTML', async () => {
    const wrapper = render()
    expect(wrapper.find('[data-editor-action="render-html"]').exists()).toBe(false)
    expect(wrapper.find('[data-editor-action="open-in-browser"]').exists()).toBe(false)

    await wrapper.setProps({ htmlAction: 'render' })
    const action = wrapper.get('[data-editor-action="render-html"]')
    const cluster = wrapper.get('[data-editor-html-cluster]')
    expect(action.attributes('title')).toBe('Render HTML')
    expect(action.attributes('aria-label')).toBe('Render HTML')
    expect(cluster.classes()).toEqual(expect.arrayContaining(['border-r', 'border-rule']))
    expect(cluster.element.nextElementSibling?.querySelector('button')?.getAttribute('data-editor-action')).toBe('expand')

    await action.trigger('click')
    expect(wrapper.emitted('html-action')).toHaveLength(1)
    const external = wrapper.get('[data-editor-action="open-in-browser"]')
    expect(external.attributes('aria-label')).toBe('Open in default browser')
    expect(action.element.nextElementSibling).toBe(external.element)
    await external.trigger('click')
    expect(wrapper.emitted('open-in-browser')).toHaveLength(1)
    await wrapper.setProps({ browserOpening: true })
    expect(external.element.disabled).toBe(true)
    expect(action.element.disabled).toBe(false)
    const slot = cluster.element
    await wrapper.setProps({ htmlAction: 'refresh' })
    expect(wrapper.get('[data-editor-html-cluster]').element).toBe(slot)
    expect(wrapper.get('[data-editor-action="refresh-html"]').attributes('aria-label')).toBe('Refresh')
    expect(wrapper.find('[data-editor-action="open-in-browser"]').exists()).toBe(false)
  })

  it('forwards the clicked tab id and action to the Editor owner', async () => {
    const pinia = createPinia()
    setActivePinia(pinia)
    const wrapper = mount(AppHeader, {
      props: {
        embedded: true,
        hideSidebar: true,
        tabs: [{
          id: 'temp-tab',
          name: 'temp-note.md',
          path: '/work/temp-note.md',
        }],
      },
      global: {
        plugins: [pinia],
        stubs: { Teleport: true, Transition: false },
      },
    })

    await wrapper.get('button.file-tab').trigger('contextmenu', { clientX: 20, clientY: 20 })
    await wrapper.get('[role=menuitem]').trigger('click')

    expect(wrapper.emitted('tab-action')).toEqual([[{ id: 'temp-tab', action: 'copy-path' }]])
    wrapper.unmount()
  })

  it('offers the default action beside pane controls without moving editor focus', async () => {
    const wrapper = render()
    expect(wrapper.find('[data-editor-action="agents-default"]').exists()).toBe(false)
    await wrapper.setProps({ agentsDefaultAction: 'Insert default' })
    const button = wrapper.get('[data-editor-action="agents-default"]')
    expect(button.text()).toBe('')
    expect(button.attributes('title')).toBe('Insert default')
    expect(button.attributes('aria-label')).toBe('Insert default')
    expect(button.find('.tabler-icon-plus').exists()).toBe(true)
    const press = new MouseEvent('mousedown', { bubbles: true, cancelable: true })
    button.element.dispatchEvent(press)
    expect(press.defaultPrevented).toBe(true)
    await button.trigger('click')
    expect(wrapper.emitted('agents-default')).toHaveLength(1)
    await wrapper.setProps({ agentsDefaultAction: 'Reset to default', agentsDefaultBusy: true })
    expect(button.text()).toBe('')
    expect(button.attributes('title')).toBe('Reset to default')
    expect(button.attributes('aria-label')).toBe('Reset to default')
    expect(button.find('.tabler-icon-restore').exists()).toBe(true)
    expect(button.element.disabled).toBe(true)
    wrapper.unmount()
  })

  it('expands Editor into focus, restores the split, and keeps collapse separate', async () => {
    const wrapper = render()
    const workbench = useWorkbenchStore()

    await wrapper.get('[data-editor-action="expand"]').trigger('click')
    expect(workbench.paneLayout.activity.state).toBe('rail')
    expect(workbench.paneLayout.editor.state).toBe('expanded')
    expect(wrapper.get('[data-editor-action="expand"]').attributes('title')).toBe('Restore split')

    await wrapper.get('[data-editor-action="expand"]').trigger('click')
    await wrapper.vm.$nextTick()
    expect(wrapper.find('[data-editor-action="expand"]').exists()).toBe(true)
    expect(workbench.paneLayout.activity.state).toBe('expanded')
    expect(workbench.paneLayout.editor.state).toBe('expanded')

    await wrapper.get('[data-editor-action="collapse"]').trigger('click')
    expect(workbench.paneLayout.editor.state).toBe('rail')
  })

  it('hands focus to the Editor rail after collapse', async () => {
    const editorRail = document.createElement('button')
    editorRail.dataset.paneRestore = 'editor'
    document.body.append(editorRail)
    const wrapper = render()
    await wrapper.get('[data-editor-action="collapse"]').trigger('click')
    await wrapper.vm.$nextTick()
    expect(document.activeElement).toBe(editorRail)
    wrapper.unmount()
    editorRail.remove()
  })
})
