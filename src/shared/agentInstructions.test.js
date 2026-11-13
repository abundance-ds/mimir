import { describe, expect, it } from 'vitest'
import { AGENTS_STARTER, normalizeAgentsTemplate } from './agentInstructions.js'

describe('agent instruction template', () => {
  it('adds the organisation token only to the exact previous default', () => {
    const old = AGENTS_STARTER.replace('{{organisation_context}}', '<!-- Add a Graph link to your organisation\'s context index. -->')
    expect(normalizeAgentsTemplate(old)).toBe(AGENTS_STARTER)
    expect(normalizeAgentsTemplate(old + '\nCustom instructions')).toBe(old + '\nCustom instructions')
  })
})
