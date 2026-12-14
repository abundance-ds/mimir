import { describe, it, expect } from 'vitest'
import {
  findModel,
  ghostMenuItems,
  ghostModels,
  isLegacyAutoModel,
  modelMenuItems,
  providerConfigured,
  resolveConcreteModel,
  resolveFeatureDefault,
  resolveGhostDefault,
  resolveLegacyAutoModel,
} from './modelControls'

// Minimal registry entries for ghost model tests
const haiku = { id: 'claude-haiku-4-5-20251001', name: 'Haiku 4.5', shortLabel: 'Haiku 4.5', provider: 'anthropic' }
const flashLite = { id: 'gemini-3.1-flash-lite', name: 'Flash Lite', shortLabel: 'Flash-Lite', provider: 'google' }
const nano = { id: 'gpt-5.4-nano', name: 'GPT-5.4 nano', shortLabel: 'GPT-5.4 nano', provider: 'openai' }
const sonnet = { id: 'claude-sonnet-4-6', name: 'Sonnet 4.6', provider: 'anthropic' }

const ghostOrder = ['claude-haiku-4-5-20251001', 'gemini-3.1-flash-lite', 'gpt-5.4-nano']

const fullRegistry = {
  models: [sonnet, haiku, flashLite, nano],
  defaults: { ghost: ghostOrder },
}

describe('saved model identity', () => {
  it('gives an exact saved ID priority over a nickname and a matching API model', () => {
    const registry = {
      models: [
        { id: 'custom', model: 'old', provider: 'openai' },
        { id: 'old', model: 'exact-api-model', provider: 'openai', hidden: true },
        { id: 'new', model: 'new-api-model', provider: 'openai' },
      ],
      legacyIds: { old: 'new' },
    }
    expect(findModel(registry, 'old')?.model).toBe('exact-api-model')
    expect(resolveConcreteModel(registry, [{ provider: 'openai', configured: true }], 'old')?.model)
      .toBe('exact-api-model')
    expect(resolveConcreteModel(registry, [], 'old')).toBeNull()
  })

  it('excludes hidden entries from menus and all Auto fallbacks', () => {
    const registry = { models: [{ ...haiku, hidden: true }], defaults: { ghost: [haiku.id], chat: [haiku.id] } }
    const keys = [{ provider: 'anthropic', configured: true }]
    expect(modelMenuItems(registry, keys)).toEqual([])
    expect(ghostModels(registry)).toEqual([])
    expect(resolveGhostDefault(registry, keys)).toBeNull()
    expect(resolveConcreteModel(registry, keys, 'auto')).toBeNull()
    expect(resolveFeatureDefault(registry)).toBeNull()
  })

  it('includes only the active saved hidden model in open menus', () => {
    const hiddenOld = { id: 'old-saved', model: 'old-saved', name: 'Old Saved', provider: 'openai', hidden: true, capabilities: { streaming: true, tools: true } }
    const hiddenOther = { id: 'other-hidden', model: 'other-hidden', name: 'Other Hidden', provider: 'anthropic', hidden: true, capabilities: { streaming: true, tools: true } }
    const visibleRewrite = { id: 'current-rewrite', model: 'current-rewrite', name: 'Current', provider: 'anthropic', capabilities: { streaming: true, tools: true } }
    const visibleGhost = { id: 'current-ghost', model: 'current-ghost', name: 'Current Ghost', shortLabel: 'Ghost', provider: 'anthropic', capabilities: { streaming: true, tools: true } }
    const registry = {
      models: [visibleRewrite, visibleGhost, hiddenOld, hiddenOther],
      defaults: { rewrite: [visibleRewrite.id], ghost: [visibleGhost.id] },
    }
    const keys = [
      { provider: 'anthropic', configured: true },
      { provider: 'openai', configured: true },
    ]

    const rewriteItems = modelMenuItems(registry, keys, 'old-saved')
    expect(rewriteItems.map((item) => item.id)).toEqual(['old-saved', 'current-rewrite', 'current-ghost'])
    expect(rewriteItems[0].savedOnly).toBe(true)
    expect(rewriteItems.some((item) => item.id === 'other-hidden')).toBe(false)

    const ghostItems = ghostMenuItems(registry, keys, 'old-saved')
    expect(ghostItems.map((item) => item.id)).toEqual(['old-saved', 'current-ghost'])
    expect(ghostItems[0].savedOnly).toBe(true)
    expect(ghostItems.some((item) => item.id === 'other-hidden')).toBe(false)

    // When a current model is selected, no hidden entries appear.
    expect(modelMenuItems(registry, keys, 'current-rewrite').some((item) => item.savedOnly)).toBe(false)
    expect(ghostMenuItems(registry, keys, 'current-ghost').some((item) => item.savedOnly)).toBe(false)
  })

  it('detects legacy auto values and resolves a concrete migration target', () => {
    expect(isLegacyAutoModel('auto')).toBe(true)
    expect(isLegacyAutoModel('')).toBe(true)
    expect(isLegacyAutoModel(null)).toBe(true)
    expect(isLegacyAutoModel('claude-haiku-5-5')).toBe(false)

    const onlyOpenAI = [{ provider: 'openai', configured: true }]
    expect(resolveLegacyAutoModel(fullRegistry, onlyOpenAI, 'ghost')?.id).toBe('gpt-5.4-nano')
    expect(resolveLegacyAutoModel(fullRegistry, [], 'ghost')?.id).toBe('claude-haiku-4-5-20251001')
  })
})

describe('ghostModels', () => {
  it('returns only ghost-eligible models from the registry', () => {
    const result = ghostModels(fullRegistry)
    const ids = result.map((m) => m.id)
    expect(ids).toEqual([
      'claude-haiku-4-5-20251001',
      'gemini-3.1-flash-lite',
      'gpt-5.4-nano',
    ])
  })

  it('preserves priority order regardless of registry order', () => {
    const reversed = { models: [nano, flashLite, haiku], defaults: { ghost: ghostOrder } }
    const ids = ghostModels(reversed).map((m) => m.id)
    expect(ids).toEqual([
      'claude-haiku-4-5-20251001',
      'gemini-3.1-flash-lite',
      'gpt-5.4-nano',
    ])
  })

  it('attaches shortLabel to each model', () => {
    const result = ghostModels(fullRegistry)
    expect(result[0].shortLabel).toBe('Haiku 4.5')
    expect(result[1].shortLabel).toBe('Flash-Lite')
    expect(result[2].shortLabel).toBe('GPT-5.4 nano')
  })

  it('omits models not present in the registry', () => {
    const partial = { models: [flashLite], defaults: { ghost: ['gemini-3.1-flash-lite'] } }
    const result = ghostModels(partial)
    expect(result).toHaveLength(1)
    expect(result[0].id).toBe('gemini-3.1-flash-lite')
  })

  it('returns empty array for empty registry', () => {
    expect(ghostModels({ models: [] })).toEqual([])
    expect(ghostModels(null)).toEqual([])
    expect(ghostModels(undefined)).toEqual([])
  })
})

describe('resolveGhostDefault', () => {
  it('returns Haiku when Anthropic key is configured', () => {
    const keys = [
      { provider: 'anthropic', configured: true },
      { provider: 'google', configured: false },
      { provider: 'openai', configured: false },
    ]
    const result = resolveGhostDefault(fullRegistry, keys)
    expect(result.id).toBe('claude-haiku-4-5-20251001')
  })

  it('returns Flash-Lite when only Google key is configured', () => {
    const keys = [
      { provider: 'anthropic', configured: false },
      { provider: 'google', configured: true },
      { provider: 'openai', configured: false },
    ]
    const result = resolveGhostDefault(fullRegistry, keys)
    expect(result.id).toBe('gemini-3.1-flash-lite')
  })

  it('returns GPT-5.4 nano when only OpenAI key is configured', () => {
    const keys = [
      { provider: 'anthropic', configured: false },
      { provider: 'google', configured: false },
      { provider: 'openai', configured: true },
    ]
    const result = resolveGhostDefault(fullRegistry, keys)
    expect(result.id).toBe('gpt-5.4-nano')
  })

  it('returns null when no keys are configured', () => {
    const keys = [
      { provider: 'anthropic', configured: false },
      { provider: 'google', configured: false },
      { provider: 'openai', configured: false },
    ]
    const result = resolveGhostDefault(fullRegistry, keys)
    expect(result).toBeNull()
  })

  it('returns null for empty key statuses', () => {
    expect(resolveGhostDefault(fullRegistry, [])).toBeNull()
  })

  it('respects priority: Anthropic wins over Google when both configured', () => {
    const keys = [
      { provider: 'anthropic', configured: true },
      { provider: 'google', configured: true },
      { provider: 'openai', configured: false },
    ]
    const result = resolveGhostDefault(fullRegistry, keys)
    expect(result.id).toBe('claude-haiku-4-5-20251001')
  })

  it('respects priority: Google wins over OpenAI when both configured (no Anthropic)', () => {
    const keys = [
      { provider: 'anthropic', configured: false },
      { provider: 'google', configured: true },
      { provider: 'openai', configured: true },
    ]
    const result = resolveGhostDefault(fullRegistry, keys)
    expect(result.id).toBe('gemini-3.1-flash-lite')
  })

  it('returns null when registry has no ghost models', () => {
    const noGhosts = { models: [sonnet] }
    const keys = [{ provider: 'anthropic', configured: true }]
    const result = resolveGhostDefault(noGhosts, keys)
    expect(result).toBeNull()
  })
})

describe('providerConfigured', () => {
  it('returns true when provider is configured', () => {
    const keys = [{ provider: 'anthropic', configured: true }]
    expect(providerConfigured(keys, 'anthropic')).toBe(true)
  })

  it('returns false when provider is not configured', () => {
    const keys = [{ provider: 'anthropic', configured: false }]
    expect(providerConfigured(keys, 'anthropic')).toBe(false)
  })

  it('returns false for unknown provider', () => {
    const keys = [{ provider: 'anthropic', configured: true }]
    expect(providerConfigured(keys, 'unknown')).toBe(false)
  })

  it('returns false for null/undefined provider', () => {
    const keys = [{ provider: 'anthropic', configured: true }]
    expect(providerConfigured(keys, null)).toBe(false)
    expect(providerConfigured(keys, undefined)).toBe(false)
  })

  it('returns false for null/undefined key statuses', () => {
    expect(providerConfigured(null, 'anthropic')).toBe(false)
    expect(providerConfigured(undefined, 'anthropic')).toBe(false)
  })
})
