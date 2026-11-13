import { describe, expect, it } from 'vitest'
import { AGENTS_STARTER, normalizeAgentsTemplate } from './agentInstructions.js'
import previousStarter from '../test/fixtures/agents-starter-before-context-guide.md?raw'

describe('agent instruction template', () => {
  it.each([
    previousStarter,
    previousStarter.replace('{{organisation_context}}', '<!-- Add a Graph link to your organisation\'s context index. -->'),
  ])('updates an exact previous default and preserves user edits', old => {
    expect(normalizeAgentsTemplate(old)).toBe(AGENTS_STARTER)
    const custom = old.replace('## Custom instructions', '## Our project rules')
    expect(normalizeAgentsTemplate(custom)).toBe(custom)
    expect(normalizeAgentsTemplate(old + '\nCustom instructions')).toBe(old + '\nCustom instructions')
  })
})
