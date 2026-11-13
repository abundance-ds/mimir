import starter from './agents-starter.md?raw'

export const AGENTS_STARTER = starter
const previousStarter = starter.replace(/^### Context and skills\n[\s\S]*?(?=^### Guide\n)/m, '')
const PREVIOUS_STARTERS = new Set([
  previousStarter,
  previousStarter.replace('{{organisation_context}}', '<!-- Add a Graph link to your organisation\'s context index. -->'),
])

export function normalizeAgentsTemplate(value) {
  if (PREVIOUS_STARTERS.has(value)) return AGENTS_STARTER
  return typeof value === 'string' && value.trim() ? value : AGENTS_STARTER
}
