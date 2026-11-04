import { beforeEach, describe, expect, it, vi } from 'vitest'
import { flushPromises, mount } from '@vue/test-utils'
import { createPinia, setActivePinia } from 'pinia'

vi.mock('../../../services/launchers.js', () => ({
  detectAgents: vi.fn(),
  listPiModels: vi.fn(),
  loadLauncherConfig: vi.fn(),
  saveLauncherConfig: vi.fn(),
}))

import {
  detectAgents,
  listPiModels,
  loadLauncherConfig,
  saveLauncherConfig,
} from '../../../services/launchers.js'
import LaunchersSection from './LaunchersSection.vue'

const terminalPreset = {
  id: 'terminal',
  title: 'Terminal',
  kind: 'terminal',
  enabled: true,
  args: [],
  env: {},
  cwd: { mode: 'workspace' },
}

describe('CLI tool settings', () => {
  beforeEach(() => {
    vi.resetAllMocks()
    listPiModels.mockResolvedValue({
      models: [
        { provider: 'google', model: 'gemini-3.1-pro-preview', context: '1.0M', maxOut: '65.5K', thinking: true, images: true },
        { provider: 'openai-codex', model: 'gpt-5.4', context: '400K', maxOut: '128K', thinking: true, images: true },
      ],
      diagnostic: null,
    })
    detectAgents.mockResolvedValue([
      {
        id: 'codex',
        title: 'Codex',
        installed: true,
        binaryPath: '/bin/codex',
        version: '0.145.0',
      },
      {
        id: 'claude',
        title: 'Claude',
        installed: false,
        binaryPath: null,
      },
      {
        id: 'pi',
        title: 'Pi',
        installed: true,
        binaryPath: '/bin/pi',
      },
      {
        id: 'antigravity',
        title: 'Antigravity',
        installed: true,
        binaryPath: '/home/me/.local/bin/agy',
      },
    ])
    loadLauncherConfig.mockResolvedValue({
      path: '/home/me/.mimir/launchers.json',
      presets: [{
        id: 'codex',
        title: 'Codex',
        kind: 'agent',
        agentId: 'codex',
        enabled: true,
        args: ['--full-auto'],
        env: {},
        cwd: { mode: 'workspace' },
      }, terminalPreset],
      diagnostic: null,
    })
  })

  function render(attach = false) {
    const pinia = createPinia()
    setActivePinia(pinia)
    return mount(LaunchersSection, {
      ...(attach ? { attachTo: document.body } : {}),
      global: { plugins: [pinia] },
    })
  }

  async function customise(wrapper, id) {
    await wrapper.get(`[data-launcher-customize="${id}"]`).trigger('click')
  }

  async function openAdvanced(wrapper, id) {
    await wrapper.get(`[data-launcher-advanced="${id}"]`).trigger('click')
  }

  it('uses compact detected-agent rows and no native selector maze', async () => {
    const wrapper = render()
    await flushPromises()

    expect(wrapper.findAll('[data-launcher-preset]')).toHaveLength(2)
    expect(wrapper.text()).toContain('/bin/codex')
    expect(wrapper.text()).toContain('0.145.0')
    expect(wrapper.text()).toContain('/home/me/.mimir/launchers.json')
    expect(wrapper.find('select').exists()).toBe(false)
    expect(wrapper.find('[data-launcher-args]').exists()).toBe(false)

    await customise(wrapper, 'codex')
    expect(wrapper.get('[data-launcher-args]').element.value).toBe('--full-auto')
    expect(wrapper.find('[data-launcher-binary]').exists()).toBe(false)
    await openAdvanced(wrapper, 'codex')
    expect(wrapper.get('[data-launcher-binary]').attributes('placeholder')).toContain('detected')
  })

  it('saves familiar quoted CLI flags as exact argv plus advanced environment', async () => {
    const wrapper = render()
    await flushPromises()
    await customise(wrapper, 'terminal')
    await wrapper.get('[data-launcher-args]').setValue('--model "gpt 5" --label=hello\\ world \'\'')
    await openAdvanced(wrapper, 'terminal')
    await wrapper.get('[data-launcher-env]').setValue('MIMIR_MODE=fast\nLABEL= hello world ')
    await wrapper.get('[data-launcher-save]').trigger('click')
    await flushPromises()

    expect(saveLauncherConfig).toHaveBeenCalledWith([
      expect.objectContaining({
        id: 'codex',
        enabled: true,
        args: ['--full-auto'],
      }),
      {
        id: 'terminal',
        title: 'Terminal',
        kind: 'terminal',
        enabled: true,
        args: ['--model', 'gpt 5', '--label=hello world', ''],
        env: { MIMIR_MODE: 'fast', LABEL: ' hello world ' },
        cwd: { mode: 'workspace' },
      },
    ])
    expect(wrapper.text()).toContain('CLI presets saved')
  })

  it('keeps invalid advanced edits local and reports the precise error', async () => {
    const wrapper = render()
    await flushPromises()
    await customise(wrapper, 'terminal')
    await openAdvanced(wrapper, 'terminal')
    await wrapper.get('[data-launcher-id]').setValue('Not Valid')
    await wrapper.get('[data-launcher-save]').trigger('click')

    expect(saveLauncherConfig).not.toHaveBeenCalled()
    expect(wrapper.get('[role="alert"]').text()).toContain('lowercase letters')
  })

  it('toggles sidebar visibility and adds a specific agent without kind dropdowns', async () => {
    const wrapper = render()
    await flushPromises()

    await wrapper.get('[data-launcher-enabled="codex"]').trigger('click')
    await wrapper.get('[data-launcher-add]').trigger('click')
    const claude = wrapper.get('[data-launcher-add-menu]')
      .findAll('[data-launcher-add-option]')
      .find(option => option.text().includes('Claude'))
    await claude.trigger('click')
    await wrapper.get('[data-launcher-save]').trigger('click')
    await flushPromises()

    expect(saveLauncherConfig).toHaveBeenCalledWith(expect.arrayContaining([
      expect.objectContaining({ id: 'codex', enabled: false }),
      expect.objectContaining({
        id: 'claude',
        title: 'Claude',
        kind: 'agent',
        agentId: 'claude',
        enabled: true,
      }),
    ]))
    expect(wrapper.find('select').exists()).toBe(false)
  })

  it('opens the add menu from the keyboard and restores focus on Escape', async () => {
    const wrapper = render(true)
    await flushPromises()
    const add = wrapper.get('[data-launcher-add]')
    add.element.focus()
    await add.trigger('keydown', { key: 'ArrowDown' })
    expect(document.activeElement).toBe(
      wrapper.get('[data-launcher-add-menu] [data-launcher-add-option]').element,
    )
    await wrapper.get('[data-launcher-add-menu]').trigger('keydown', { key: 'Escape' })
    expect(wrapper.find('[data-launcher-add-menu]').exists()).toBe(false)
    expect(document.activeElement).toBe(add.element)
    wrapper.unmount()
  })

  it('adds Antigravity to an existing configuration and saves its exact flags', async () => {
    const wrapper = render()
    await flushPromises()
    await wrapper.get('[data-launcher-add]').trigger('click')
    const option = wrapper.get('[data-launcher-add-menu]').findAll('[data-launcher-add-option]')
      .find(button => button.text().includes('Antigravity'))
    await option.trigger('click')
    expect(wrapper.text()).toContain('/home/me/.local/bin/agy')
    await wrapper.get('[data-launcher-args]').setValue('--effort high')
    await wrapper.get('[data-launcher-save]').trigger('click')
    await flushPromises()
    expect(saveLauncherConfig).toHaveBeenCalledWith(expect.arrayContaining([
      expect.objectContaining({ id: 'codex', args: ['--full-auto'] }),
      expect.objectContaining({
        id: 'antigravity', title: 'Antigravity', agentId: 'antigravity', kind: 'agent',
        enabled: true, args: ['--effort', 'high'], cwd: { mode: 'workspace' },
      }),
    ]))
  })

  it('saves two named Pi presets with independent models, thinking, and environment', async () => {
    const wrapper = render()
    await flushPromises()
    async function addPi() {
      await wrapper.get('[data-launcher-add]').trigger('click')
      await wrapper.get('[data-launcher-add-menu]').findAll('[data-launcher-add-option]')
        .find(button => button.text().startsWith('Pi')).trigger('click')
    }
    await addPi()
    await wrapper.get('[data-launcher-name]').setValue('Pi · Review')
    await wrapper.get('[data-pi-model]').setValue('review-model')
    await wrapper.get('[data-pi-provider]').setValue('custom-provider')
    await wrapper.get('[data-pi-thinking]').trigger('click')
    document.querySelector('[data-graph-select-option="high"]').click()
    await flushPromises()
    await openAdvanced(wrapper, 'pi')
    await wrapper.get('[data-launcher-env]').setValue('PI_OFFLINE=1')
    await addPi()
    await wrapper.get('[data-launcher-name]').setValue('Pi · Draft')
    await wrapper.get('[data-pi-model]').setValue('provider/draft-model')
    await wrapper.get('[data-launcher-save]').trigger('click')
    await flushPromises()
    expect(saveLauncherConfig).toHaveBeenCalledWith(expect.arrayContaining([
      expect.objectContaining({
        id: 'pi', title: 'Pi · Review', agentId: 'pi',
        args: ['--model', 'review-model', '--provider', 'custom-provider', '--thinking', 'high'],
        env: { PI_OFFLINE: '1' },
      }),
      expect.objectContaining({
        id: 'pi-2', title: 'Pi · Draft', agentId: 'pi',
        args: ['--model', 'provider/draft-model'], env: {},
      }),
    ]))
    wrapper.unmount()
  })

  it('keeps existing Pi args and environment when only its name changes', async () => {
    const args = ['--extension', '/tmp/my extension.ts', '--model', 'custom/model:high', '--verbose', '--', 'a prompt']
    loadLauncherConfig.mockResolvedValue({ presets: [{
      ...terminalPreset, id: 'pi', title: 'Pi', kind: 'agent', agentId: 'pi', args,
      env: { PI_OFFLINE: '1' },
    }] })
    const wrapper = render()
    await flushPromises()
    await customise(wrapper, 'pi')
    expect(wrapper.get('[data-pi-model]').element.value).toBe('custom/model:high')
    await wrapper.get('[data-launcher-name]').setValue('Pi · Work')
    await wrapper.get('[data-launcher-save]').trigger('click')
    await flushPromises()
    expect(saveLauncherConfig).toHaveBeenCalledWith([expect.objectContaining({
      id: 'pi', title: 'Pi · Work', args, env: { PI_OFFLINE: '1' },
    })])
    wrapper.unmount()
  })

  it('blocks saving a Pi provider without a model', async () => {
    loadLauncherConfig.mockResolvedValue({ presets: [{
      ...terminalPreset, id: 'pi', title: 'Pi', kind: 'agent', agentId: 'pi',
    }] })
    const wrapper = render()
    await flushPromises()
    await customise(wrapper, 'pi')
    await wrapper.get('[data-pi-provider]').setValue('openai')
    await wrapper.get('[data-launcher-save]').trigger('click')
    await flushPromises()
    expect(saveLauncherConfig).not.toHaveBeenCalled()
    expect(wrapper.get('[role="alert"]').text()).toContain('Pi needs a model')
    await wrapper.get('[data-launcher-args]').setValue('--model "unfinished')
    expect(wrapper.get('[data-pi-model]').attributes('disabled')).toBeDefined()
    expect(wrapper.get('[data-pi-thinking]').attributes('disabled')).toBeDefined()
    wrapper.unmount()
  })

  it('picks discovered Pi providers and models, auto-names new presets, and reorders agents before terminals', async () => {
    const wrapper = render()
    await flushPromises()

    await wrapper.get('[data-launcher-add]').trigger('click')
    await wrapper.get('[data-launcher-add-menu]').findAll('[data-launcher-add-option]')
      .find(button => button.text().startsWith('Pi')).trigger('click')

    // Selecting a discovered model sets both --provider and --model and auto-names the untouched preset.
    await wrapper.get('[data-pi-model]').trigger('focus')
    await wrapper.get('[data-pi-model-option="openai-codex/gpt-5.4"]').trigger('mousedown')
    expect(wrapper.get('[data-launcher-name]').element.value).toBe('Pi · gpt-5.4')
    expect(wrapper.get('[data-pi-provider]').element.value).toBe('openai-codex')
    expect(wrapper.get('[data-pi-model]').element.value).toBe('gpt-5.4')
    expect(wrapper.get('[data-pi-model-caption]').text()).toContain('400K ctx')

    // Selecting another discovered provider switches to its default model and updates the auto-name.
    await wrapper.get('[data-pi-provider]').trigger('focus')
    await wrapper.get('[data-pi-provider-option="google"]').trigger('mousedown')
    expect(wrapper.get('[data-launcher-name]').element.value).toBe('Pi · gemini-3.1-pro-preview')
    expect(wrapper.get('[data-pi-provider]').element.value).toBe('google')
    expect(wrapper.get('[data-pi-model]').element.value).toBe('gemini-3.1-pro-preview')

    // Move the new Pi preset above Codex so it becomes the first agent (Go to chord 1).
    await wrapper.get('[data-launcher-move-up="pi"]').trigger('click')
    await wrapper.get('[data-launcher-save]').trigger('click')
    await flushPromises()

    expect(saveLauncherConfig).toHaveBeenCalledWith([
      expect.objectContaining({
        id: 'pi',
        title: 'Pi · gemini-3.1-pro-preview',
        kind: 'agent',
        agentId: 'pi',
        args: ['--provider', 'google', '--model', 'gemini-3.1-pro-preview'],
      }),
      expect.objectContaining({
        id: 'codex',
        title: 'Codex',
        kind: 'agent',
        agentId: 'codex',
      }),
      expect.objectContaining({
        id: 'terminal',
        kind: 'terminal',
      }),
    ])
    wrapper.unmount()
  })
})
