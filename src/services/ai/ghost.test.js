import { describe, it, expect, vi, beforeEach } from 'vitest'

// Mock generateAiText before importing the module under test
const mockGenerateAiText = vi.fn()
const settings = {
  aiGhostModel: 'claude-haiku-5-5',
  set(key, value) {
    this[key] = value
  },
}

vi.mock('./client', () => ({
  generateAiText: (...args) => mockGenerateAiText(...args),
}))

vi.mock('../../stores/settings.js', () => ({
  useSettingsStore: () => settings,
}))

const { requestGhostSuggestions } = await import('./ghost.js')

describe('requestGhostSuggestions', () => {
  beforeEach(() => {
    mockGenerateAiText.mockReset()
    settings.aiGhostModel = 'claude-haiku-5-5'
  })

  it('sends the saved model ID unchanged', async () => {
    settings.aiGhostModel = 'gpt-5.4-nano'
    mockGenerateAiText.mockResolvedValue({ json: { suggestions: [' next'] } })
    await requestGhostSuggestions({ before: 'Test', after: '' })
    expect(mockGenerateAiText).toHaveBeenCalledWith(expect.objectContaining({ modelId: 'gpt-5.4-nano' }))
    expect(settings.aiGhostModel).toBe('gpt-5.4-nano')
  })

  it('migrates legacy auto to the concrete model returned by native generation', async () => {
    settings.aiGhostModel = 'auto'
    mockGenerateAiText.mockResolvedValue({ modelId: 'gpt-6-luna', json: { suggestions: [' next'] } })
    await requestGhostSuggestions({ before: 'Test', after: '' })
    expect(mockGenerateAiText).toHaveBeenCalledWith(expect.objectContaining({ modelId: undefined }))
    expect(settings.aiGhostModel).toBe('gpt-6-luna')
  })

  it.each([
    'Unknown AI model id: old-model',
    'AI provider returned 404 Not Found: model unavailable',
    'AI provider returned 400: model old-model is no longer supported',
  ])('shows an unavailable model error without fallback: %s', async (message) => {
    mockGenerateAiText.mockRejectedValue(new Error(message))
    const result = await requestGhostSuggestions({ before: 'Test', after: '', fallback: ['fallback'] })
    expect(result).toEqual({ suggestions: [], error: 'The selected AI model is unavailable. Select another model.' })
    expect(mockGenerateAiText).toHaveBeenCalledTimes(1)
  })

  describe('auth error handling', () => {
    it('returns empty suggestions and auth message when API key is missing', async () => {
      mockGenerateAiText.mockRejectedValue(new Error('No API key configured for anthropic'))

      const result = await requestGhostSuggestions({
        before: 'Hello ',
        after: '',
        documentId: 'test-doc',
        fallback: ['fallback suggestion'],
      })

      expect(result.suggestions).toEqual([])
      expect(result.error).toBe('API key missing. Open Settings → AI to add your key.')
    })

    it('does not return fallback on auth errors', async () => {
      mockGenerateAiText.mockRejectedValue(new Error('no api key configured'))

      const fallback = ['some fallback']
      const result = await requestGhostSuggestions({
        before: 'Test ',
        after: '',
        documentId: 'doc',
        fallback,
      })

      // Auth errors should return empty array, NOT fallback
      expect(result.suggestions).toEqual([])
      expect(result.suggestions).not.toBe(fallback)
    })
  })

  describe('non-auth error handling', () => {
    it('returns fallback suggestions on network error', async () => {
      const networkError = new Error('fetch failed')

      mockGenerateAiText.mockRejectedValue(networkError)

      const fallback = ['fallback one', 'fallback two']
      const result = await requestGhostSuggestions({
        before: 'Test ',
        after: '',
        documentId: 'doc',
        fallback,
      })

      expect(result.suggestions).toBe(fallback)
      expect(result.error).toBe(networkError)
    })

    it('returns fallback on generic error', async () => {
      const genericError = new Error('Something completely unexpected')

      mockGenerateAiText.mockRejectedValue(genericError)

      const fallback = ['fb']
      const result = await requestGhostSuggestions({
        before: 'x',
        after: '',
        documentId: 'doc',
        fallback,
      })

      expect(result.suggestions).toBe(fallback)
      expect(result.error).toBe(genericError)
    })

    it('returns empty fallback by default when no fallback provided', async () => {
      mockGenerateAiText.mockRejectedValue(new Error('timeout'))

      const result = await requestGhostSuggestions({
        before: 'Test',
        after: '',
        documentId: 'doc',
      })

      expect(result.suggestions).toEqual([])
    })
  })

  describe('successful response', () => {
    it('returns cleaned suggestions from valid JSON response', async () => {
      mockGenerateAiText.mockResolvedValue({
        json: {
          suggestions: [' world', ' universe', ' planet'],
        },
      })

      const result = await requestGhostSuggestions({
        before: 'Hello',
        after: '',
        documentId: 'doc',
      })

      expect(result.suggestions).toEqual([' world', ' universe', ' planet'])
      expect(result.result).toBeDefined()
    })

    it('deduplicates suggestions', async () => {
      mockGenerateAiText.mockResolvedValue({
        json: {
          suggestions: [' world', ' world', ' planet'],
        },
      })

      const result = await requestGhostSuggestions({
        before: 'Hello',
        after: '',
        documentId: 'doc',
      })

      expect(result.suggestions).toEqual([' world', ' planet'])
    })

    it('filters out non-string and blank suggestions', async () => {
      mockGenerateAiText.mockResolvedValue({
        json: {
          suggestions: [' valid', null, '', '   ', 42, ' also valid'],
        },
      })

      const result = await requestGhostSuggestions({
        before: 'Test',
        after: '',
        documentId: 'doc',
      })

      expect(result.suggestions).toEqual([' valid', ' also valid'])
    })

    it('returns fallback when all suggestions are empty after cleaning', async () => {
      mockGenerateAiText.mockResolvedValue({
        json: {
          suggestions: ['', '   ', null],
        },
      })

      const fallback = ['fb']
      const result = await requestGhostSuggestions({
        before: 'Test',
        after: '',
        documentId: 'doc',
        fallback,
      })

      expect(result.suggestions).toBe(fallback)
    })

    it('caps suggestions at 5', async () => {
      mockGenerateAiText.mockResolvedValue({
        json: {
          suggestions: ['a', 'b', 'c', 'd', 'e', 'f', 'g'],
        },
      })

      const result = await requestGhostSuggestions({
        before: 'Test',
        after: '',
        documentId: 'doc',
      })

      expect(result.suggestions).toHaveLength(5)
    })
  })
})
