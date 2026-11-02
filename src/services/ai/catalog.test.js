import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import registry from '../../../src-tauri/resources/ai-models.json'
import { createInlineAITransport } from './inlineTransport'
import { createSdkModel, buildProviderOptions, resolveModel } from './sdkAdapter'
import { resolveConcreteModel, ghostModels } from './modelControls'

const { bridgeFetch } = vi.hoisted(() => ({ bridgeFetch: vi.fn() }))
vi.mock('./bridgeFetch', () => ({ createAiBridgeFetch: () => bridgeFetch }))

beforeEach(() => {
  vi.spyOn(console, 'error').mockImplementation(() => {})
  // Stop at the HTTP boundary: use the installed SDKs without paid API calls.
  bridgeFetch.mockReset().mockResolvedValue(new Response(
    JSON.stringify({ type: 'error', error: { type: 'invalid_request_error', message: 'Request captured' } }),
    { status: 400, headers: { 'content-type': 'application/json' } },
  ))
})

afterEach(() => vi.restoreAllMocks())

describe('embedded AI catalog', () => {
  it.each([
    ['anthropic', 'claude-sonnet-5-5', 'claude-haiku-5-5'],
    ['google', 'gemini-flash-latest', 'gemini-flash-lite-latest'],
    ['openai', 'gpt-6.1-sol', 'gpt-6-luna'],
  ])('selects %s defaults when only that provider has a key', (provider, inline, ghost) => {
    const keys = [{ provider, configured: true }]
    expect(resolveConcreteModel(registry, keys, 'auto', 'rewrite')?.id).toBe(inline)
    expect(resolveConcreteModel(registry, keys, 'auto', 'ghost')?.id).toBe(ghost)
    expect(ghostModels(registry).find(model => model.provider === provider)?.id).toBe(ghost)
  })

  it('keeps fixed Google choices beside the moving aliases', () => {
    const keys = [{ provider: 'google', configured: true }]
    for (const id of ['gemini-3.8-flash', 'gemini-3.5-flash-lite']) {
      expect(resolveConcreteModel(registry, keys, id, 'rewrite')?.id).toBe(id)
    }
    expect(ghostModels(registry).filter(model => model.provider === 'google').map(model => model.id))
      .toEqual(['gemini-flash-lite-latest', 'gemini-3.5-flash-lite'])
  })

  it('resolves all saved model IDs before creating an SDK model', () => {
    for (const [oldId, currentId] of Object.entries(registry.legacyIds)) {
      expect(resolveModel(registry, 'rewrite', oldId).id).toBe(currentId)
    }
    expect(resolveModel(registry, 'rewrite', 'auto').id).toBe(registry.defaults.rewrite[0])
  })

  it.each(registry.models)('builds a Cmd+K tool request for $id with the installed SDK', async (model) => {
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
      expect(body.generationConfig.maxOutputTokens).toBe(model.id === 'gemini-4-argon' ? 32768 : 2000)
      expect(body.generationConfig.thinkingConfig.thinkingLevel).toBe(model.control.default)
      expect(body.tools[0].functionDeclarations.map(tool => tool.name)).toContain('suggest_edit')
      if (model.id === 'gemini-4-argon') expect(body.generationConfig).not.toHaveProperty('temperature')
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
