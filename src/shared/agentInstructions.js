import starter from './agents-starter.md?raw'

export const AGENTS_STARTER = starter
const OLD_SCRATCHPAD = 'Use the shared `scratchpad.md` for LinkedIn posts, direct messages,\nemails, and other text intended for copying. Read it before editing.\nPreserve unrelated drafts.'
const OLD_PROJECT_SCRATCHPAD = "Use this project's `.mimir/scratchpad.md` for LinkedIn posts, direct messages,\nemails, and other text intended for copying. In Mimir, use the absolute path\nin `MIMIR_SCRATCHPAD_PATH`. Read it before editing. Preserve unrelated drafts.\nDo not use another project's Scratchpad when the visible project changes."
const OLD_PROPOSE = 'Use `mimir_propose` to show document changes as a diff for user review.'
const PROPOSE = starter.match(/^Use `mimir_propose`[\s\S]*?(?=\n\n)/m)[0]
const PROJECT_SCRATCHPAD = starter.match(/^Use this project's[\s\S]*?(?=\n\n## Custom instructions)/m)?.[0] || ''
const withoutContextGuide = text => text.replace(/^### Context and skills\n[\s\S]*?(?=^### Guide\n)/m, '')
const beforeResearch = starter.replace('mimir tools <group>', 'mimir tools <workbench|graph|meetings|chat|connections>')
const PREVIOUS_STARTERS = new Set([OLD_SCRATCHPAD, OLD_PROJECT_SCRATCHPAD, PROJECT_SCRATCHPAD].flatMap(clause => {
  const previous = clause === PROJECT_SCRATCHPAD
    ? beforeResearch
    : beforeResearch.replace(PROJECT_SCRATCHPAD, clause).replace(PROPOSE, OLD_PROPOSE)
  return [previous, withoutContextGuide(previous)]
})
  .flatMap(text => [text, text.replace('{{organisation_context}}', '<!-- Add a Graph link to your organisation\'s context index. -->')]))

export function normalizeAgentsTemplate(value) {
  if (PREVIOUS_STARTERS.has(value)) return AGENTS_STARTER
  return typeof value === 'string' && value.trim() ? value : AGENTS_STARTER
}

// Only offer this edit for review. Existing project instructions are user data.
export function scratchpadInstructionUpdate(content) {
  const text = String(content || '')
  const ending = text.includes('\r\n') ? '\r\n' : '\n'
  let updated = text
  for (const old of [OLD_SCRATCHPAD, OLD_PROJECT_SCRATCHPAD]) {
    updated = updated.replace(old.replaceAll('\n', ending), PROJECT_SCRATCHPAD.replaceAll('\n', ending))
  }
  updated = updated.replace(OLD_PROPOSE, PROPOSE.replaceAll('\n', ending))
  return updated === text ? null : updated
}
