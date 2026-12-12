import { flushPromises, mount } from '@vue/test-utils'
import { describe, expect, it } from 'vitest'
import SettingsDialog from './SettingsDialog.vue'

describe('SettingsDialog', () => {
  function render(initialSection, attachTo = null) {
    return mount(SettingsDialog, {
      props: { open: true, initialSection },
      attachTo,
      global: {
        stubs: {
          Teleport: true,
          Transition: false,
          AppearanceSection: true,
          IdentitySettingsSection: true,
          EditorSection: true,
          AISection: true,
          ConnectionsSettingsSection: true,
          TrackerSettingsPanel: {
            template: '<div data-tracker-settings-stub>Tracker controls</div>',
          },
          LaunchersSection: true,
          ShortcutsSection: true,
          AboutSection: true,
        },
      },
    })
  }

  it('groups the sidebar pages and opens Appearance by default', async () => {
    const wrapper = render()
    await flushPromises()

    const nav = wrapper.get('nav')
    const rows = nav.findAll('button, [role="separator"]')
    expect(rows.map(row => row.text() || '—')).toEqual([
      'Identity', 'Appearance', 'Editor',
      '—', 'Agents', 'Models', 'Connections',
      '—', 'Graph', 'Chats', 'Scribe', 'Tracker',
      '—', 'Shortcuts', 'Updates', 'About',
    ])
    expect(nav.get('[aria-current="page"]').text()).toBe('Appearance')
    wrapper.unmount()
  })

  it('does not expose the deferred local-app manager', async () => {
    const wrapper = render('apps', document.body)
    await flushPromises()

    expect(wrapper.find('[data-settings-section="apps"]').exists()).toBe(false)
    expect(wrapper.get('[data-settings-section="appearance"]').attributes('aria-current')).toBe('page')
    expect(document.activeElement).toBe(wrapper.get('[data-settings-section="appearance"]').element)
    wrapper.unmount()
  })

  it('owns Tracker as a direct Settings section', async () => {
    const wrapper = render('tracker')
    await flushPromises()

    expect(wrapper.get('[data-settings-section="tracker"]').attributes('aria-current')).toBe('page')
    expect(wrapper.get('[data-tracker-settings-stub]').exists()).toBe(true)
    wrapper.unmount()
  })

  it('moves through section navigation with arrows and keeps focus inside the modal', async () => {
    const wrapper = render('appearance', document.body)
    await flushPromises()
    const appearance = wrapper.get('[data-settings-section="appearance"]')
    expect(document.activeElement).toBe(appearance.element)

    await appearance.trigger('keydown', { key: 'ArrowDown' })
    const editor = wrapper.get('[data-settings-section="editor"]')
    expect(document.activeElement).toBe(editor.element)
    expect(editor.attributes('aria-current')).toBe('page')

    await editor.trigger('keydown', { key: 'ArrowDown' })
    const agents = wrapper.get('[data-settings-section="launchers"]')
    expect(document.activeElement).toBe(agents.element)
    expect(wrapper.get('#settings-dialog-title').text()).toBe('Agents')
    await agents.trigger('keydown', { key: 'ArrowDown' })
    expect(document.activeElement).toBe(wrapper.get('[data-settings-section="ai"]').element)
    expect(wrapper.get('#settings-dialog-title').text()).toBe('Models')

    const close = wrapper.get('[aria-label="Close settings"]')
    close.element.focus()
    await close.trigger('keydown', { key: 'Tab' })
    expect(document.activeElement).toBe(wrapper.get('[data-settings-section="identity"]').element)
    wrapper.unmount()
  })

  it('restores the invoker after closing', async () => {
    const invoker = document.createElement('button')
    document.body.append(invoker)
    invoker.focus()
    const wrapper = render('appearance', document.body)
    await flushPromises()

    await wrapper.setProps({ open: false })
    await flushPromises()

    expect(document.activeElement).toBe(invoker)
    wrapper.unmount()
    invoker.remove()
  })
})
