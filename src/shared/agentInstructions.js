import starter from './agents-starter.md?raw'

export const AGENTS_STARTER = starter
const OLD_SCRATCHPAD = 'Use the shared `scratchpad.md` for LinkedIn posts, direct messages,\nemails, and other text intended for copying. Read it before editing.\nPreserve unrelated drafts.'
const PROJECT_SCRATCHPAD = starter.match(/^Use this project's[\s\S]*?(?=\n\n## Custom instructions)/m)?.[0] || ''
const sharedStarter = starter.replace(PROJECT_SCRATCHPAD, OLD_SCRATCHPAD)
const withoutContextGuide = text => text.replace(/^### Context and skills\n[\s\S]*?(?=^### Guide\n)/m, '')
const PREVIOUS_STARTERS = new Set([sharedStarter, withoutContextGuide(sharedStarter), withoutContextGuide(starter)]
  .flatMap(text => [text, text.replace('{{organisation_context}}', '<!-- Add a Graph link to your organisation\'s context index. -->')]))

export function normalizeAgentsTemplate(value) {
  if (PREVIOUS_STARTERS.has(value)) return AGENTS_STARTER
  return typeof value === 'string' && value.trim() ? value : AGENTS_STARTER
}

// Only offer this edit for review. Existing project instructions are user data.
export function scratchpadInstructionUpdate(content) {
  const text = String(content || '')
  const ending = text.includes('\r\n') ? '\r\n' : '\n'
  const old = OLD_SCRATCHPAD.replaceAll('\n', ending)
  if (!text.includes(old)) return null
  return text.replace(old, PROJECT_SCRATCHPAD.replaceAll('\n', ending))
}
