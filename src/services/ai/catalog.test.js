import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import registry from '../../../src-tauri/resources/ai-models.json'
import { createInlineAITransport } from './inlineTransport'
import { createSdkModel, buildProviderOptions, resolveModel } from './sdkAdapter'
import { resolveConcreteModel, ghostModels, modelMenuItems } from './modelControls'
import previousRegistry from '../../../src-tauri/tests/fixtures/mimir-home/v0.1.0/models.json'

const { bridgeFetch } = vi.hoisted(() => ({ bridgeFetch: vi.fn() }))
vi.mock('./bridgeFetch', () => ({ createAiBridgeFetch: () => bridgeFetch }))

beforeEach(() => {
  vi.spyOn(console, 'error').mockImplementation(() => {})
  // Stop at the HTTP boundary: use the installed SDKs without paid API calls.
  bridgeFetch.mockReset().mockResolvedValue(new Response(
    JSON.stringify({ type: 'error', error: { type: 'invalid_request_error', code: 400, status: 'INVALID_ARGUMENT', message: 'Request captured' } }),
    { status: 400, headers: { 'content-type': 'application/json' } },
  ))
})

afterEach(() => vi.restoreAllMocks())

describe('embedded AI catalog', () => {
  it.each([
    ['anthropic', 'claude-sonnet-5-5', 'claude-haiku-5-5'],
    ['google', 'gemini-4-hydrogen', 'gemini-3.5-flash-lite'],
    ['openai', 'gpt-6.2-sol', 'gpt-6-luna'],
  ])('selects %s defaults when only that provider has a key', (provider, inline, ghost) => {
    const keys = [{ provider, configured: true }]
    expect(resolveConcreteModel(registry, keys, 'auto', 'rewrite')?.id).toBe(inline)
    expect(resolveConcreteModel(registry, keys, 'auto', 'ghost')?.id).toBe(ghost)
    expect(ghostModels(registry).find(model => model.provider === provider)?.id).toBe(ghost)
  })

  it('offers the expected visible Rewrite and Ghost model lineups', () => {
    const keys = ['anthropic', 'google', 'openai'].map(provider => ({ provider, configured: true }))
    expect(modelMenuItems(registry, keys).map(model => model.id)).toEqual([
      'claude-fable-5-2',
      'claude-opus-5-5',
      'claude-sonnet-5-5',
      'claude-haiku-5-5',
      'gemini-4-carbon',
      'gemini-4-neon',
      'gemini-4-hydrogen',
      'gemini-3.8-flash',
      'gemini-3.5-flash-lite',
      'gpt-6.3-astra',
      'gpt-6.2-sol',
      'gpt-6.1-terra',
      'gpt-6-luna',
    ])
    expect(ghostModels(registry).map(model => model.id)).toEqual([
      'claude-haiku-5-5',
      'gemini-3.5-flash-lite',
      'gpt-6-luna',
      'claude-sonnet-5-5',
      'gemini-4-hydrogen',
      'gpt-6.1-terra',
    ])
  })

  it('resolves all saved model IDs before creating an SDK model', () => {
    for (const [oldId, currentId] of Object.entries(registry.legacyIds)) {
      expect(resolveModel(registry, 'rewrite', oldId).id).toBe(currentId)
    }
    expect(resolveModel(registry, 'rewrite', 'auto').id).toBe(registry.defaults.rewrite[0])
  })

  it('keeps saved models available while menus offer current choices', () => {
    const keys = ['anthropic', 'google', 'openai'].map(provider => ({ provider, configured: true }))
    const menu = modelMenuItems(registry, keys)
    expect(menu.some(model => model.hidden || model.id === 'chat-latest')).toBe(false)
    for (const old of previousRegistry.models) {
      for (const feature of ['rewrite', 'ghost']) {
        const selected = resolveConcreteModel(registry, keys, old.id, feature)
        expect(selected).toMatchObject({ id: old.id, model: old.model, provider: old.provider, hidden: true })
      }
      expect(menu.some(model => model.id === old.id)).toBe(false)
      expect(ghostModels(registry).some(model => model.id === old.id)).toBe(false)
    }
    expect(resolveConcreteModel(registry, keys, 'unknown-model', 'rewrite')).toBeNull()
    expect(() => resolveModel(registry, 'rewrite', 'unknown-model')).toThrow('Unknown AI model')
  })

  it.each(registry.models.filter(model => model.hidden))('sends the exact saved API model for $id', async (modelConfig) => {
    const { model } = await createSdkModel({ registry, modelId: modelConfig.id })
    await expect(model.doStream({
      prompt: [{ role: 'user', content: [{ type: 'text', text: 'Edit this.' }] }],
      maxOutputTokens: 2000,
      providerOptions: buildProviderOptions(modelConfig),
    })).rejects.toThrow('Request captured')
    expect(bridgeFetch).toHaveBeenCalledTimes(1)
    const [url, init] = bridgeFetch.mock.calls[0]
    if (modelConfig.provider === 'google') {
      expect(url).toContain(`/models/${modelConfig.model}:streamGenerateContent`)
    } else {
      expect(JSON.parse(init.body).model).toBe(modelConfig.model)
    }
  })

  it.each(registry.models.filter(model => !model.hidden))('builds a Cmd+K tool request for $id with the installed SDK', async (model) => {
    const transport = createInlineAITransport(() => ({
      registry,
      modelId: model.id,
      system: 'Help edit the selection.',
      maxOutputTokens: 2000,
      temperature: 0.3,
    }))
    const stream = await transport.sendMessages({
      messages: [{ id: 'user-1', role: 'user', parts: [{ type: 'text', text: 'Make it shorter.' }] }],
    })
    const reader = stream.getReader()
    while (!(await reader.read()).done) { /* consume to start the request */ }

    expect(bridgeFetch).toHaveBeenCalledTimes(1)
    const [url, init] = bridgeFetch.mock.calls[0]
    const body = JSON.parse(init.body)
    if (model.provider === 'google') {
      expect(url).toContain(`/models/${model.model}:streamGenerateContent`)
      expect(body.generationConfig.maxOutputTokens).toBe(model.minOutputTokens || 2000)
      expect(body.generationConfig.thinkingConfig.thinkingLevel).toBe(model.control.default)
      expect(body.tools[0].functionDeclarations.map(tool => tool.name)).toContain('suggest_edit')
      if (model.capabilities.temperature === false) expect(body.generationConfig).not.toHaveProperty('temperature')
    } else {
      expect(body.model).toBe(model.model)
      expect(body.tools.map(tool => tool.name)).toContain('suggest_edit')
      if (model.provider === 'anthropic') {
        expect(body).not.toHaveProperty('temperature')
        expect(body.max_tokens).toBe(2000)
        expect(body.thinking.type).toBe(model.control.default === 'none' ? 'disabled' : 'adaptive')
        if (model.control.default !== 'none') expect(body.output_config.effort).toBe(model.control.default)
      } else {
        expect(url).toMatch(/\/responses$/)
        expect(body.max_output_tokens).toBe(2000)
        expect(body.store).toBe(false)
        if (model.capabilities.reasoning) {
          expect(body).not.toHaveProperty('temperature')
          expect(body.reasoning.effort).toBe(model.control.default)
          expect(body.include).toContain('reasoning.encrypted_content')
        } else {
          expect(body).not.toHaveProperty('reasoning')
          expect(body.temperature).toBe(0.3)
        }
      }
    }
  })

  it.each(registry.models.filter(model => model.control?.options.some(option => option.id === 'max')))(
    'preserves the max effort option for $id', async (modelConfig) => {
      const { model } = await createSdkModel({ registry, modelId: modelConfig.id })
      await expect(model.doStream({
        prompt: [{ role: 'user', content: [{ type: 'text', text: 'Edit this.' }] }],
        maxOutputTokens: 2000,
        providerOptions: buildProviderOptions(modelConfig, 'max'),
      })).rejects.toThrow('Request captured')
      const body = JSON.parse(bridgeFetch.mock.calls[0][1].body)
      expect(modelConfig.provider === 'openai' ? body.reasoning.effort : body.output_config.effort).toBe('max')
    },
  )
})
