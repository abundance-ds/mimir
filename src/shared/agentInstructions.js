import starter from './agents-starter.md?raw'

export const AGENTS_STARTER = starter
const PREVIOUS_STARTER = starter.replace('{{organisation_context}}', '<!-- Add a Graph link to your organisation\'s context index. -->')

export function normalizeAgentsTemplate(value) {
  if (value === PREVIOUS_STARTER) return AGENTS_STARTER
  return typeof value === 'string' && value.trim() ? value : AGENTS_STARTER
}
