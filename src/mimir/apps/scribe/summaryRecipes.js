import summaryPrompts from '../../../../src-tauri/resources/meeting-summary-prompts.json'

export const SUMMARY_TEMPLATE_OPTIONS = Object.freeze([
  { value: 'standard', label: 'Standard · balanced' },
  { value: 'team', label: 'Team BLUF' },
  { value: 'brief', label: 'Brief · executive' },
  { value: 'decisions-actions', label: 'Decisions + actions' },
])

export const SUMMARY_PROMPTS = Object.freeze(summaryPrompts)

export function summaryPromptFor(template = 'standard') {
  return SUMMARY_PROMPTS[template] || SUMMARY_PROMPTS.standard
}

export function summaryAgentOptions(presets = [], interactive = false) {
  return presets
    .filter(preset => preset?.kind === 'agent' && preset.id && preset.enabled !== false && preset.available !== false)
    // The Gemini CLI supports interactive tasks but has no one-shot adapter.
    .filter(preset => interactive || preset.agentId !== 'gemini')
    .map(preset => ({ value: String(preset.id), label: String(preset.title || preset.id) }))
}

// Use the original launch, not today's launcher settings. The last argument
// is the meeting prompt, never a model name.
export function summaryAgentLabel(activity) {
  const agent = activity?.source?.launcherId
  if (!agent) return ''
  const cli = { codex: 'Codex', claude: 'Claude', pi: 'Pi', antigravity: 'Antigravity' }[agent]
  if (!cli) return ''
  const args = activity.launch?.args?.slice(0, -1) || []
  let model = ''
  for (const [index, arg] of args.entries()) {
    if (arg === '--model' || (agent === 'codex' && arg === '-m')) model = args[index + 1]
    if (arg.startsWith('--model=')) model = arg.slice('--model='.length)
  }
  return `${cli} · ${model || 'CLI default model'}`
}
