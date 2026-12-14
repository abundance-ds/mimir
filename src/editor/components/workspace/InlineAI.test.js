import { beforeEach, describe, expect, it, vi } from 'vitest'
import { mount, flushPromises } from '@vue/test-utils'
import { createPinia, setActivePinia } from 'pinia'
import { defineComponent, nextTick, ref } from 'vue'
import { useSettingsStore } from '../../../stores/settings.js'
import InlineAI from './InlineAI.vue'
import ModelPicker from '../../../shared/ui/ModelPicker.vue'
import catalog from '../../../../src-tauri/resources/ai-models.json'

const mocks = vi.hoisted(() => ({
  registry: null,
  statuses: [],
  chats: [],
  getConfig: null,
  sendError: null,
}))

vi.mock('../../../services/ai/client.js', () => ({
  getModelRegistry: vi.fn(async () => mocks.registry),
  getAiKeyStatus: vi.fn(async () => mocks.statuses),
}))

vi.mock('../../../services/ai/inlineTransport.js', () => ({
  buildInlineSystemPrompt: vi.fn(() => 'system'),
  createInlineAITransport: vi.fn((getConfig) => {
    mocks.getConfig = getConfig
    return {}
  }),
}))

vi.mock('@ai-sdk/vue', () => ({
  Chat: class {
    constructor(options) {
      this.options = options
      this.state = {
        statusRef: ref('ready'),
        errorRef: ref(null),
        messagesRef: ref([]),
      }
      this.sendMessage = vi.fn(() => {
        if (mocks.sendError) throw mocks.sendError
        return Promise.resolve()
      })
      this.stop = vi.fn()
      mocks.chats.push(this)
    }
  },
}))

const ModelPickerStub = defineComponent({
  props: ['modelId', 'models', 'selectedModel'],
  emits: ['update:modelId'],
  template: '<button data-model-picker :data-model-id="modelId" @click="$emit(\'update:modelId\', models[0]?.id)">{{ modelId }}</button>',
})

function registry() {
  return {
    models: [
      { id: 'cheap', provider: 'openai', displayName: 'Cheap', capabilities: { streaming: true, tools: true } },
      { id: 'claude-sonnet-5-5', provider: 'anthropic', displayName: 'Claude Sonnet 5.5', capabilities: { streaming: true, tools: true } },
    ],
    defaults: { rewrite: ['claude-sonnet-5-5', 'cheap'] },
  }
}

function render(props = {}, modelPicker = ModelPickerStub) {
  const pinia = createPinia()
  setActivePinia(pinia)
  return mount(InlineAI, {
    props: {
      selection: {
        text: 'A short selection',
        from: 5,
        to: 22,
        contextBefore: 'Before',
        contextAfter: 'After',
      },
      ...props,
    },
    global: {
      plugins: [pinia],
      stubs: { ModelPicker: modelPicker },
    },
  })
}

async function enterInstruction(wrapper, text = 'Make this clearer') {
  await wrapper.get('textarea').setValue(text)
  await wrapper.get('form').trigger('submit')
  await nextTick()
}

describe('InlineAI', () => {
  beforeEach(() => {
    mocks.registry = registry()
    mocks.statuses = [
      { provider: 'openai', configured: true },
      { provider: 'anthropic', configured: true },
    ]
    mocks.chats.length = 0
    mocks.getConfig = null
    mocks.sendError = null
  })

  it('uses the explicit default model without storing auto', async () => {
    const wrapper = render()
    const settings = useSettingsStore()
    await flushPromises()

    expect(settings.aiInlineModel).toBe('claude-sonnet-5-5')
    expect(wrapper.get('[data-model-picker]').attributes('data-model-id')).toBe('claude-sonnet-5-5')
    expect(wrapper.get('[data-inline-ai-scope]').text()).toBe('3 words')

    await enterInstruction(wrapper)
    expect(mocks.chats[0].sendMessage).toHaveBeenCalledWith({ text: 'Make this clearer' })
    expect(mocks.getConfig().modelId).toBe('claude-sonnet-5-5')
    expect(settings.aiInlineModel).toBe('claude-sonnet-5-5')
  })

  it('migrates legacy saved auto once to a concrete model for the configured provider', async () => {
    mocks.statuses = [
      { provider: 'openai', configured: true },
      { provider: 'anthropic', configured: false },
    ]
    const wrapper = render()
    const settings = useSettingsStore()
    settings.set('aiInlineModel', 'auto')
    await flushPromises()

    expect(settings.aiInlineModel).toBe('cheap')
    expect(wrapper.get('[data-model-picker]').attributes('data-model-id')).toBe('cheap')
    wrapper.unmount()
  })

  it('keeps an explicit default when its provider has no key and another provider does', async () => {
    mocks.statuses = [
      { provider: 'openai', configured: true },
      { provider: 'anthropic', configured: false },
    ]
    const wrapper = render()
    const settings = useSettingsStore()
    await flushPromises()

    expect(settings.aiInlineModel).toBe('claude-sonnet-5-5')
    expect(wrapper.text()).toContain('Anthropic API key is not configured.')
    await wrapper.get('textarea').setValue('Rewrite')
    expect(wrapper.get('button[type="submit"]').attributes()).toHaveProperty('disabled')
    wrapper.unmount()
  })

  it('disables Send and presents a direct configuration action with no usable provider', async () => {
    mocks.statuses = [
      { provider: 'openai', configured: false },
      { provider: 'anthropic', configured: false },
    ]
    const wrapper = render()
    await flushPromises()
    await wrapper.get('textarea').setValue('Rewrite')

    expect(wrapper.get('button[type="submit"]').attributes()).toHaveProperty('disabled')
    expect(wrapper.text()).toContain('Configure an AI provider key')
    const configure = wrapper.findAll('button').find(button => button.text() === 'Configure AI')
    await configure.trigger('click')
    expect(wrapper.emitted('configure-models')).toHaveLength(1)
    expect(mocks.chats).toHaveLength(0)
  })

  it('shows only the active saved old model beside current catalog choices until replaced', async () => {
    mocks.registry = catalog
    mocks.statuses = ['anthropic', 'google', 'openai'].map(provider => ({ provider, configured: true }))
    const wrapper = render({}, false)
    const settings = useSettingsStore()
    settings.set('aiInlineModel', 'gpt-5.4')
    await flushPromises()

    const picker = wrapper.findComponent(ModelPicker)
    expect(picker.props('modelId')).toBe('gpt-5.4')
    expect(picker.props('selectedModel').displayName).toBe('GPT-5.4')
    expect(picker.props('models').filter(model => model.hidden).map(model => model.id)).toEqual(['gpt-5.4'])
    expect(picker.get('.picker-label').text()).toBe('GPT-5.4')
    await enterInstruction(wrapper)
    expect(mocks.getConfig().modelId).toBe('gpt-5.4')
    expect(settings.aiInlineModel).toBe('gpt-5.4')

    await picker.get('.picker-trigger').trigger('click')
    const options = picker.findAll('.picker-option')
    expect(options[0].text()).toContain('GPT-5.4')
    expect(options[0].text()).toContain('Saved')
    expect(options.some(option => option.text().includes('GPT-5.5'))).toBe(false)
    expect(options.some(option => option.text().includes('Gemini Flash Latest'))).toBe(false)
    const nextModel = catalog.models.find(model => model.id === 'gemini-4-hydrogen')
    await options.find(option => option.text().includes(nextModel.displayName)).trigger('click')
    await nextTick()
    expect(settings.aiInlineModel).toBe('gemini-4-hydrogen')
    expect(mocks.getConfig().modelId).toBe('gemini-4-hydrogen')

    // Re-opening after choosing a current model no longer shows the retired model.
    await picker.get('.picker-trigger').trigger('click')
    const refreshed = picker.findAll('.picker-option')
    expect(refreshed.some(option => option.text().includes('GPT-5.4'))).toBe(false)
    wrapper.unmount()
  })

  it('does not replace an unknown saved model with the default', async () => {
    const wrapper = render()
    const settings = useSettingsStore()
    settings.set('aiInlineModel', 'unknown-model')
    await flushPromises()
    await wrapper.get('textarea').setValue('Rewrite')
    expect(wrapper.get('button[type="submit"]').attributes()).toHaveProperty('disabled')
    expect(wrapper.text()).toContain('The saved model is not available. Select another model.')
    expect(settings.aiInlineModel).toBe('unknown-model')
    expect(mocks.chats).toHaveLength(0)
    wrapper.unmount()
  })

  it('keeps accept/reject controls visible when a tool proposes an edit without prose', async () => {
    const wrapper = render()
    await flushPromises()
    await enterInstruction(wrapper)

    mocks.getConfig().onEdit({ replacement: 'Clearer text' })
    await nextTick()

    expect(wrapper.text()).toContain('Review the proposed edit.')
    await wrapper.get('button[aria-label="Accept AI edit"]').trigger('click')
    expect(wrapper.emitted('apply')[0]).toEqual(['Clearer text', 5, 22])
  })

  it('reports synchronous send failures and retries the exact instruction', async () => {
    mocks.sendError = new Error('Provider unavailable')
    const wrapper = render()
    await flushPromises()
    await enterInstruction(wrapper, 'Keep this exact')

    expect(wrapper.text()).toContain('Provider unavailable')
    mocks.sendError = null
    const retry = wrapper.findAll('button').find(button => button.text() === 'Retry')
    await retry.trigger('click')
    await flushPromises()
    expect(mocks.chats[0].sendMessage).toHaveBeenLastCalledWith({ text: 'Keep this exact' })
  })

  it('keeps the same conversation through refinement and an answer without an edit', async () => {
    const wrapper = render({ reviewActive: true })
    await flushPromises()
    await enterInstruction(wrapper)
    mocks.getConfig().onEdit({ replacement: 'First suggestion' })
    await nextTick()
    await wrapper.findAll('button').find(button => button.text() === 'Refine').trigger('click')
    await enterInstruction(wrapper, 'Explain first')
    expect(wrapper.find('button[aria-label="Accept AI edit"]').exists()).toBe(false)
    await enterInstruction(wrapper, 'Make another suggestion')
    mocks.getConfig().onEdit({ replacement: 'Second suggestion' })
    await nextTick()

    expect(mocks.chats).toHaveLength(1)
    expect(mocks.chats[0].sendMessage.mock.calls.map(([message]) => message.text))
      .toEqual(['Make this clearer', 'Explain first', 'Make another suggestion'])
    expect(wrapper.emitted('activate-diff').at(-1)).toEqual([{ from: 5, to: 22, replacement: 'Second suggestion' }])
    expect(wrapper.emitted('close')).toBeUndefined()
    wrapper.unmount()
  })

  it('cancels streaming and respects a higher modal before handling Escape', async () => {
    const wrapper = render({ escapeBlocked: true })
    await flushPromises()
    await enterInstruction(wrapper)
    const chat = mocks.chats[0]
    chat.state.statusRef.value = 'streaming'
    await nextTick()

    document.dispatchEvent(new KeyboardEvent('keydown', { key: 'Escape', bubbles: true }))
    expect(chat.stop).not.toHaveBeenCalled()
    expect(wrapper.emitted('close')).toBeFalsy()

    await wrapper.setProps({ escapeBlocked: false })
    document.dispatchEvent(new KeyboardEvent('keydown', { key: 'Escape', bubbles: true }))
    expect(chat.stop).toHaveBeenCalledTimes(1)
    expect(wrapper.emitted('close')).toBeFalsy()
  })

  it('accepts a pending edit with the primary-modifier Enter shortcut', async () => {
    const wrapper = render()
    await flushPromises()
    await enterInstruction(wrapper)
    mocks.getConfig().onEdit({ replacement: 'Accepted by key' })
    await nextTick()

    await wrapper.get('textarea').trigger('keydown', { key: 'Enter', metaKey: true })
    expect(wrapper.emitted('apply').at(-1)).toEqual(['Accepted by key', 5, 22])
  })
  it('accepts remaining changes in the shared review without replacing partial decisions', async () => {
    const wrapper = render()
    await wrapper.setProps({ reviewActive: true })
    await flushPromises()
    await enterInstruction(wrapper)
    mocks.getConfig().onEdit({ replacement: 'Original suggestion' })
    await nextTick()
    expect(wrapper.find('[aria-label="Accept AI edit"]').exists()).toBe(false)
    expect(wrapper.text()).toContain('Refine')
    await wrapper.get('textarea').trigger('keydown', { key: 'Enter', metaKey: true })
    expect(wrapper.emitted('apply')).toBeUndefined()
    expect(wrapper.emitted('accept-review')).toHaveLength(1)
    expect(wrapper.emitted('apply')).toBeUndefined()
  })

})
