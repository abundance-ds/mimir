import { flushPromises, mount } from '@vue/test-utils'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { createPinia, setActivePinia } from 'pinia'
import { nextTick } from 'vue'

vi.mock('../../../services/ai/client.js', () => ({
  getAiKeyStatus: vi.fn(),
  getModelRegistry: vi.fn(),
  setAiApiKey: vi.fn(),
}))

import { getAiKeyStatus, getModelRegistry, setAiApiKey } from '../../../services/ai/client.js'
import { useSettingsStore } from '../../../stores/settings.js'
import AISection from './AISection.vue'
import catalog from '../../../../src-tauri/resources/ai-models.json'

const registry = {
  defaults: {
    ghost: ['gpt-mini', 'claude-haiku-5-5', 'claude-fast'],
    rewrite: ['claude-sonnet-5-5', 'gpt-main-test'],
  },
  models: [
    { id: 'gpt-mini', provider: 'openai', displayName: 'GPT Mini', shortLabel: 'Mini', capabilities: { streaming: true, tools: true } },
    { id: 'gpt-main-test', provider: 'openai', displayName: 'GPT Main', capabilities: { streaming: true, tools: true } },
    { id: 'claude-sonnet-5-5', provider: 'anthropic', displayName: 'Claude Sonnet 5.5', shortLabel: 'Sonnet 5.5', capabilities: { streaming: true, tools: true } },
    { id: 'claude-haiku-5-5', provider: 'anthropic', displayName: 'Claude Haiku 5.5', shortLabel: 'Haiku 5.5', capabilities: { streaming: true, tools: true } },
    { id: 'claude-fast', provider: 'anthropic', displayName: 'Claude Fast', shortLabel: 'Fast', capabilities: { streaming: true, tools: true } },
  ],
}

function statuses(overrides = {}) {
  return [
    { provider: 'anthropic', configured: true, maskedPreview: 'sk-ant-…4f2' },
    { provider: 'openai', configured: false },
    { provider: 'google', configured: true },
  ].map((status) => ({ ...status, ...(overrides[status.provider] || {}) }))
}

// happy-dom localStorage is incomplete — provide a working mock (mirrors settings.test.js)
const storage = new Map()
const localStorageMock = {
  getItem: (key) => storage.get(key) ?? null,
  setItem: (key, val) => storage.set(key, String(val)),
  removeItem: (key) => storage.delete(key),
  clear: () => storage.clear(),
}

describe('AISection', () => {
  beforeEach(() => {
    storage.clear()
    vi.stubGlobal('localStorage', localStorageMock)
    Object.defineProperty(window, '__TAURI_INTERNALS__', {
      configurable: true,
      value: {},
    })
    vi.mocked(getModelRegistry).mockReset().mockResolvedValue(registry)
    vi.mocked(getAiKeyStatus).mockReset().mockResolvedValue(statuses())
    vi.mocked(setAiApiKey).mockReset().mockResolvedValue(undefined)
  })

  afterEach(() => {
    delete window.__TAURI_INTERNALS__
    vi.unstubAllGlobals()
  })

  async function render() {
    const pinia = createPinia()
    setActivePinia(pinia)
    const wrapper = mount(AISection, { global: { plugins: [pinia] } })
    await flushPromises()
    return { wrapper, store: useSettingsStore() }
  }

  it('replaces key management with a notice in browser mode but keeps feature toggles', async () => {
    delete window.__TAURI_INTERNALS__
    const { wrapper } = await render()

    expect(wrapper.text()).toContain('API key management is not available in browser mode.')
    expect(wrapper.find('.key-input').exists()).toBe(false)
    expect(getModelRegistry).not.toHaveBeenCalled()
    expect(getAiKeyStatus).not.toHaveBeenCalled()
    expect(wrapper.findAll('.toggle-switch')).toHaveLength(2)
  })

  it('renders one row per provider with its distinct key-status state', async () => {
    const { wrapper } = await render()
    const rows = wrapper.findAll('.key-row')

    expect(rows).toHaveLength(3)
    expect(rows[0].text()).toContain('Anthropic')
    expect(rows[0].text()).toContain('ANTHROPIC_API_KEY')
    expect(rows[0].get('.key-preview').text()).toContain('sk-ant-…4f2')
    expect(rows[0].get('.key-dot').classes()).toContain('configured')

    expect(rows[1].text()).toContain('OPENAI_API_KEY')
    expect(rows[1].get('.key-preview').text()).toBe('Not configured')
    expect(rows[1].get('.key-dot').classes()).not.toContain('configured')

    // Configured but no masked preview falls back to the plain label.
    expect(rows[2].text()).toContain('GOOGLE_API_KEY')
    expect(rows[2].get('.key-preview').text()).toBe('Configured')
    expect(rows[2].get('.key-dot').classes()).toContain('configured')

    expect(wrapper.text()).toContain('Keys are stored securely in your system keychain.')
  })

  it('saves a trimmed key, clears the input, and refreshes the status dot', async () => {
    const { wrapper } = await render()
    const row = wrapper.findAll('.key-row')[1] // openai
    const input = row.get('.key-input')
    const save = row.get('.key-save-btn')

    expect(save.attributes('disabled')).toBeDefined()
    await input.setValue('   ')
    expect(save.attributes('disabled')).toBeDefined()

    await input.setValue('  sk-live-123  ')
    expect(save.attributes('disabled')).toBeUndefined()

    getAiKeyStatus.mockResolvedValue(
      statuses({ openai: { configured: true, maskedPreview: 'sk-…123' } }),
    )
    await save.trigger('click')
    await flushPromises()

    expect(setAiApiKey).toHaveBeenCalledWith('openai', 'sk-live-123')
    expect(input.element.value).toBe('')
    expect(row.get('.key-message').classes()).toContain('success')
    expect(row.get('.key-message').text()).toContain('Key saved successfully.')
    expect(row.get('.key-dot').classes()).toContain('configured')
    expect(row.get('.key-preview').text()).toContain('sk-…123')
  })

  it('saves on Enter from the key input', async () => {
    const { wrapper } = await render()
    const row = wrapper.findAll('.key-row')[0] // anthropic
    await row.get('.key-input').setValue('sk-ant-new')
    await row.get('.key-input').trigger('keydown.enter')
    await flushPromises()

    expect(setAiApiKey).toHaveBeenCalledWith('anthropic', 'sk-ant-new')
  })

  it('migrates legacy saved auto once to a concrete model for the configured provider', async () => {
    getAiKeyStatus.mockResolvedValue(statuses({
      anthropic: { configured: false },
      google: { configured: false },
      openai: { configured: true, keyEnv: 'PROVIDER_KEY_FROM_BACKEND' },
    }))
    const pinia = createPinia()
    setActivePinia(pinia)
    const store = useSettingsStore()
    store.set('aiGhostModel', 'auto')
    store.set('aiInlineModel', 'auto')

    const wrapper = mount(AISection, { global: { plugins: [pinia] } })
    await flushPromises()

    expect(store.aiGhostModel).toBe('gpt-mini')
    expect(store.aiInlineModel).toBe('gpt-main-test')
    expect(wrapper.get('.ghost-picker-trigger').text()).toBe('Mini')
    expect(wrapper.get('.ghost-picker-trigger').text()).not.toContain('Auto')
    expect(wrapper.get('[data-inline-model-picker] .picker-label').text()).toBe('GPT Main')
    expect(wrapper.findAll('.key-row')[1].get('.key-envvar').text()).toBe('PROVIDER_KEY_FROM_BACKEND')
    wrapper.unmount()
  })

  it('removes a configured key and refreshes provider availability', async () => {
    const { wrapper } = await render()
    const row = wrapper.findAll('.key-row')[0]
    expect(row.get('[data-ai-remove-key]').text()).toBe('Remove')

    getAiKeyStatus.mockResolvedValue(
      statuses({ anthropic: { configured: false, maskedPreview: null } }),
    )
    await row.get('[data-ai-remove-key]').trigger('click')
    await flushPromises()

    expect(setAiApiKey).toHaveBeenCalledWith('anthropic', '')
    expect(row.get('.key-preview').text()).toBe('Not configured')
    expect(row.find('[data-ai-remove-key]').exists()).toBe(false)
    expect(row.get('.key-message').text()).toContain('Key removed.')
  })

  it('surfaces save failures without clearing the input or refreshing status', async () => {
    const { wrapper } = await render()
    const row = wrapper.findAll('.key-row')[0]
    const input = row.get('.key-input')

    setAiApiKey.mockRejectedValueOnce(new Error('keychain locked'))
    await input.setValue('sk-bad')
    await row.get('.key-save-btn').trigger('click')
    await flushPromises()

    expect(row.get('.key-message').classes()).toContain('error')
    expect(row.get('.key-message').text()).toContain('keychain locked')
    expect(input.element.value).toBe('sk-bad')
    expect(getAiKeyStatus).toHaveBeenCalledTimes(1) // mount only, no refresh

    setAiApiKey.mockRejectedValueOnce('nope')
    await row.get('.key-save-btn').trigger('click')
    await flushPromises()
    expect(row.get('.key-message').text()).toContain('Failed to save key.')
  })

  it('shows concrete default model names without Auto', async () => {
    const { wrapper, store } = await render()

    expect(store.aiGhostModel).toBe('claude-haiku-5-5')
    expect(store.aiInlineModel).toBe('claude-sonnet-5-5')
    expect(wrapper.get('.ghost-picker-trigger').text()).toBe('Haiku 5.5')
    expect(wrapper.get('.ghost-picker-trigger').text()).not.toContain('Auto')
    expect(wrapper.get('[data-inline-model-picker] .picker-label').text()).toBe('Claude Sonnet 5.5')
    wrapper.unmount()
  })

  it('keeps an explicit ghost model choice that is still usable', async () => {
    const pinia = createPinia()
    setActivePinia(pinia)
    const store = useSettingsStore()
    store.set('aiGhostModel', 'claude-fast')

    const wrapper = mount(AISection, { global: { plugins: [pinia] } })
    await flushPromises()

    expect(store.aiGhostModel).toBe('claude-fast')
    expect(wrapper.get('.ghost-picker-trigger').text()).toContain('Fast')
    wrapper.unmount()
  })

  it('resolves an old app nickname without rewriting the saved choice', async () => {
    getModelRegistry.mockResolvedValue({
      ...registry,
      legacyIds: { 'old-claude-fast': 'claude-fast' },
    })
    const pinia = createPinia()
    setActivePinia(pinia)
    const store = useSettingsStore()
    store.set('aiGhostModel', 'old-claude-fast')

    const wrapper = mount(AISection, { global: { plugins: [pinia] } })
    await flushPromises()

    expect(store.aiGhostModel).toBe('old-claude-fast')
    expect(wrapper.get('.ghost-picker-trigger').text()).toContain('Fast')
    wrapper.unmount()
  })

  it('lists ghost models grouped by provider, disables unconfigured providers, and applies a selection', async () => {
    const { wrapper, store } = await render()

    await wrapper.get('.ghost-picker-trigger').trigger('click')
    const options = wrapper.findAll('.ghost-picker-option')
    expect(options).toHaveLength(3)
    const miniOption = options.find(option => option.text().includes('Mini'))
    const haikuOption = options.find(option => option.text().includes('Haiku 5.5'))
    const fastOption = options.find(option => option.text().includes('Fast'))
    expect(miniOption.attributes('disabled')).toBeDefined()
    expect(haikuOption.classes()).toContain('selected')
    expect(fastOption.attributes('disabled')).toBeUndefined()

    await miniOption.trigger('click')
    expect(store.aiGhostModel).toBe('claude-haiku-5-5') // disabled option is inert
    expect(wrapper.find('.ghost-picker-dropdown').exists()).toBe(true)

    await fastOption.trigger('click')
    expect(store.aiGhostModel).toBe('claude-fast')
    expect(wrapper.find('.ghost-picker-dropdown').exists()).toBe(false)
    expect(wrapper.get('.ghost-picker-trigger').text()).toContain('Fast')
    wrapper.unmount()
  })

  it.each([
    ['claude-haiku-4-5-20251001', 'anthropic', 'Haiku 4.5'],
    ['gemini-3.1-flash-lite', 'google', 'Flash-Lite'],
    ['gemini-flash-lite-latest', 'google', 'Flash-Lite Latest'],
    ['gpt-5.4-nano', 'openai', 'GPT-5.4 nano'],
  ])('keeps and shows only the active saved %s beside current choices until replaced', async (id, provider, label) => {
    getModelRegistry.mockResolvedValue(catalog)
    getAiKeyStatus.mockResolvedValue(statuses({ openai: { configured: true } }))
    const pinia = createPinia()
    setActivePinia(pinia)
    const store = useSettingsStore()
    store.set('aiGhostModel', id)
    const wrapper = mount(AISection, { global: { plugins: [pinia] } })
    await flushPromises()
    expect(store.aiGhostModel).toBe(id)
    expect(wrapper.get('.ghost-picker-trigger').text()).toContain(label)

    // Removing a key must not select a model from another provider.
    getAiKeyStatus.mockResolvedValue(statuses({ [provider]: { configured: false } }))
    const row = wrapper.findAll('.key-row')[['anthropic', 'openai', 'google'].indexOf(provider)]
    await row.get('[data-ai-remove-key]').trigger('click')
    await flushPromises()
    expect(store.aiGhostModel).toBe(id)
    expect(wrapper.get('.ghost-picker-trigger').text()).toContain(`${label} · No key configured`)

    await wrapper.get('.ghost-picker-trigger').trigger('click')
    const options = wrapper.findAll('.ghost-picker-option')
    expect(options[0].text()).toContain(label)
    expect(options[0].text()).toContain('Saved')
    // Only the active saved hidden model appears, not other hidden models.
    expect(options).toHaveLength(7)
    const available = options.find(option => option.attributes('disabled') === undefined)
    await available.trigger('click')
    expect(store.aiGhostModel).not.toBe(id)
    expect(catalog.models.find(model => model.id === store.aiGhostModel)?.hidden).not.toBe(true)

    // Re-opening after choosing a current model no longer shows the retired model.
    await wrapper.get('.ghost-picker-trigger').trigger('click')
    const refreshed = wrapper.findAll('.ghost-picker-option')
    expect(refreshed).toHaveLength(6)
    expect(refreshed.some(option => option.get('.ghost-option-name').text() === label)).toBe(false)
    expect(refreshed.some(option => option.text().includes('Saved'))).toBe(false)
    wrapper.unmount()
  })

  it('lets users select the AI rewrite model from Settings and shows an active saved old model until replaced', async () => {
    getModelRegistry.mockResolvedValue(catalog)
    getAiKeyStatus.mockResolvedValue(statuses({ openai: { configured: true } }))
    const pinia = createPinia()
    setActivePinia(pinia)
    const store = useSettingsStore()
    store.set('aiInlineModel', 'gpt-6.1-sol')

    const wrapper = mount(AISection, { global: { plugins: [pinia] } })
    await flushPromises()

    const trigger = wrapper.get('[data-inline-model-picker] .picker-trigger')
    expect(trigger.text()).toContain('GPT-6.1 Sol')

    await trigger.trigger('click')
    const options = wrapper.findAll('[data-inline-model-picker] .picker-option')
    expect(options[0].text()).toContain('GPT-6.1 Sol')
    expect(options[0].text()).toContain('Saved')
    expect(options).toHaveLength(14)

    const nextOption = options.find(option => option.text().includes('Gemini 4 Hydrogen'))
    await nextOption.trigger('click')
    await nextTick()
    expect(store.aiInlineModel).toBe('gemini-4-hydrogen')

    await trigger.trigger('click')
    const refreshed = wrapper.findAll('[data-inline-model-picker] .picker-option')
    expect(refreshed).toHaveLength(13)
    expect(refreshed.some(option => option.text().includes('GPT-6.1 Sol'))).toBe(false)
    wrapper.unmount()
  })

  it('keeps an unknown saved model and reports it as unavailable', async () => {
    const pinia = createPinia()
    setActivePinia(pinia)
    const store = useSettingsStore()
    store.set('aiGhostModel', 'unknown-model')
    const wrapper = mount(AISection, { global: { plugins: [pinia] } })
    await flushPromises()
    expect(store.aiGhostModel).toBe('unknown-model')
    expect(wrapper.get('.ghost-picker-trigger').text()).toContain('Saved model unavailable')
    wrapper.unmount()
  })

  it('closes the ghost model dropdown on an outside pointerdown', async () => {
    const { wrapper } = await render()

    await wrapper.get('.ghost-picker-trigger').trigger('click')
    expect(wrapper.find('.ghost-picker-dropdown').exists()).toBe(true)

    document.dispatchEvent(new Event('pointerdown'))
    await nextTick()
    expect(wrapper.find('.ghost-picker-dropdown').exists()).toBe(false)
  })

  it('toggles ghost suggestions and inline rewrite through the store', async () => {
    const { wrapper, store } = await render()

    expect(store.aiGhostSuggestions).toBe(true)
    const ghostToggle = wrapper.findAll('.toggle-switch')[0]
    expect(ghostToggle.classes()).toContain('toggle-on')
    expect(wrapper.find('.ghost-picker-trigger').exists()).toBe(true)

    await ghostToggle.trigger('click')
    expect(store.aiGhostSuggestions).toBe(false)
    expect(ghostToggle.classes()).not.toContain('toggle-on')
    expect(wrapper.find('.ghost-picker-trigger').exists()).toBe(false)

    const rewriteToggle = wrapper.findAll('.toggle-switch')[1]
    expect(store.aiInlineRewrite).toBe(true)
    expect(wrapper.find('[data-inline-model-picker]').exists()).toBe(true)
    await rewriteToggle.trigger('click')
    expect(store.aiInlineRewrite).toBe(false)
    expect(wrapper.find('[data-inline-model-picker]').exists()).toBe(false)
    await rewriteToggle.trigger('click')
    expect(store.aiInlineRewrite).toBe(true)
    expect(wrapper.find('[data-inline-model-picker]').exists()).toBe(true)
  })
})
