import { describe, expect, it } from 'vitest'
import { parseLauncherFlags } from './launcherFlags.js'
import {
  filterPiModels,
  findPiCatalogModel,
  groupPiModelsByProvider,
  readPiLauncherOptions,
  setPiLauncherModelSelection,
  setPiLauncherOption,
  validatePiLauncherOptions,
} from './piLauncherOptions.js'

const sampleModels = [
  { provider: 'google', model: 'gemini-3.1-pro-preview', context: '1.0M', maxOut: '65.5K', thinking: true, images: true },
  { provider: 'google', model: 'gemini-2.5-flash', context: '1.0M', maxOut: '65.5K', thinking: true, images: true },
  { provider: 'openai-codex', model: 'gpt-5.4', context: '400K', maxOut: '128K', thinking: true, images: true },
  { provider: 'openrouter', model: 'openai/gpt-5.4', context: '400K', maxOut: '128K', thinking: true, images: false },
  { provider: 'zai', model: 'glm-5.3', context: '1M', maxOut: '131.1K', thinking: false, images: false },
]

describe('Pi launcher options', () => {
  it('reads the last explicit setting without treating a prompt or -- suffix as options', () => {
    expect(readPiLauncherOptions('--append-system-prompt --model --model old --model openai/test --thinking high -- --provider text'))
      .toEqual({ provider: '', model: 'openai/test', thinking: 'high', error: '' })
  })

  it('replaces duplicate options in place and preserves unrelated exact arguments', () => {
    const flags = '--extension "/tmp/my extension.ts" --model old --custom=one --model second --append-system-prompt --model -- --model literal'
    expect(parseLauncherFlags(setPiLauncherOption(flags, 'model', 'provider/new'))).toEqual([
      '--extension', '/tmp/my extension.ts', '--model', 'provider/new', '--custom=one',
      '--append-system-prompt', '--model', '--', '--model', 'literal',
    ])
  })

  it('inserts new settings before -- and removes an override when cleared', () => {
    const updated = setPiLauncherOption('--verbose -- "a prompt"', 'thinking', 'high')
    expect(parseLauncherFlags(updated)).toEqual(['--verbose', '--thinking', 'high', '--', 'a prompt'])
    expect(parseLauncherFlags(setPiLauncherOption(updated, 'thinking', '')))
      .toEqual(['--verbose', '--', 'a prompt'])
  })

  it('updates provider and model together while preserving unrelated flags', () => {
    const updated = setPiLauncherModelSelection('--verbose --thinking high', {
      provider: 'openrouter',
      model: 'openai/gpt-5.4',
    })
    expect(parseLauncherFlags(updated)).toEqual([
      '--verbose', '--thinking', 'high', '--provider', 'openrouter', '--model', 'openai/gpt-5.4',
    ])
    expect(parseLauncherFlags(setPiLauncherModelSelection(updated, { provider: '', model: '' }))).toEqual([
      '--verbose', '--thinking', 'high',
    ])
  })

  it('groups discovered models by provider and filters by provider and search query', () => {
    expect(groupPiModelsByProvider(sampleModels)).toEqual([
      expect.objectContaining({ provider: 'google', count: 2, defaultModel: 'gemini-3.1-pro-preview' }),
      expect.objectContaining({ provider: 'openai-codex', count: 1, defaultModel: 'gpt-5.4' }),
      expect.objectContaining({ provider: 'openrouter', count: 1, defaultModel: 'openai/gpt-5.4' }),
      expect.objectContaining({ provider: 'zai', count: 1, defaultModel: 'glm-5.3' }),
    ])

    expect(filterPiModels(sampleModels, { provider: 'google' }).map(entry => entry.model)).toEqual([
      'gemini-3.1-pro-preview',
      'gemini-2.5-flash',
    ])
    expect(filterPiModels(sampleModels, { query: 'gpt-5.4' }).map(entry => `${entry.provider}/${entry.model}`)).toEqual([
      'openai-codex/gpt-5.4',
      'openrouter/openai/gpt-5.4',
    ])
    expect(findPiCatalogModel(sampleModels, { provider: 'openrouter', model: 'openai/gpt-5.4' })).toEqual(sampleModels[3])
    expect(findPiCatalogModel(sampleModels, { provider: '', model: 'google/gemini-2.5-flash:high' })).toEqual(sampleModels[1])
  })

  it('reports incomplete flags without changing their text', () => {
    expect(readPiLauncherOptions('--model "draft').error).toContain('unclosed')
    expect(() => setPiLauncherOption('--model "draft', 'model', 'new')).toThrow('unclosed')
  })

  it('validates the provider dependency and thinking values before save', () => {
    expect(() => validatePiLauncherOptions(['--provider', 'openai'])).toThrow('needs a model')
    expect(() => validatePiLauncherOptions(['--thinking', 'unknown'])).toThrow('thinking must be')
    expect(() => validatePiLauncherOptions(['--provider', 'custom', '--model', 'my-model', '--thinking', 'max'])).not.toThrow()
  })
})
