import { describe, expect, it } from 'vitest'
import { AGENTS_STARTER, normalizeAgentsTemplate, scratchpadInstructionUpdate } from './agentInstructions.js'
import previousStarter from '../test/fixtures/agents-starter-before-context-guide.md?raw'
import previousProjectStarter from '../test/fixtures/agents-starter-before-file-drafts.md?raw'

describe('agent instruction template', () => {
  it.each([previousStarter, previousProjectStarter])('offers the known draft instructions for review and keeps custom text and line endings', old => {
    const custom = old.replace('## Custom instructions', '## Our instructions\nKeep this rule.').replaceAll('\n', '\r\n')
    const updated = scratchpadInstructionUpdate(custom)
    expect(updated).toContain('Keep this rule.')
    expect(updated).toContain('MIMIR_SCRATCHPAD_PATH')
    expect(updated).toContain('Use normal file tools for Scratchpad drafts.')
    expect(updated).not.toContain("Do not use another project's Scratchpad")
    expect(updated).not.toMatch(/(?<!\r)\n/)
    expect(scratchpadInstructionUpdate(updated)).toBeNull()
    expect(normalizeAgentsTemplate(custom)).toBe(custom)
  })
  it.each([
    previousStarter,
    previousProjectStarter,
    AGENTS_STARTER.replace('mimir tools <group>', 'mimir tools <workbench|graph|meetings|chat|connections>'),
    previousStarter.replace('{{organisation_context}}', '<!-- Add a Graph link to your organisation\'s context index. -->'),
  ])('updates an exact previous default and preserves user edits', old => {
    expect(normalizeAgentsTemplate(old)).toBe(AGENTS_STARTER)
    const custom = old.replace('## Custom instructions', '## Our project rules')
    expect(normalizeAgentsTemplate(custom)).toBe(custom)
    expect(normalizeAgentsTemplate(old + '\nCustom instructions')).toBe(old + '\nCustom instructions')
  })
})
