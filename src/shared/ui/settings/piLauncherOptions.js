import { formatLauncherFlags, parseLauncherFlags } from './launcherFlags.js'

export const PI_THINKING_LEVELS = ['off', 'minimal', 'low', 'medium', 'high', 'xhigh', 'max']
const optionNames = ['provider', 'model', 'thinking']
// Skip values of other built-in Pi flags: a prompt may itself be '--model'.
const valueFlags = new Set([
  '--provider', '--model', '--thinking', '--api-key', '--system-prompt',
  '--append-system-prompt', '--name', '-n', '--session', '--session-id',
  '--fork', '--session-dir', '--models', '--tools', '-t', '--exclude-tools', '-xt',
  '--export', '--extension', '-e', '--skill', '--prompt-template', '--theme',
  '--use-theme', '--mode', '--tui-mode',
])

function optionEntries(args) {
  const entries = []
  for (let index = 0; index < args.length; index += 1) {
    const flag = args[index]
    if (flag === '--') break
    if (!valueFlags.has(flag)) continue
    const name = flag.slice(2)
    const hasValue = index + 1 < args.length
    if (optionNames.includes(name)) {
      entries.push({ name, index, length: hasValue ? 2 : 1, value: hasValue ? args[index + 1] : '' })
    }
    if (hasValue) index += 1
  }
  return entries
}

export function readPiLauncherOptions(flagsText) {
  const values = { provider: '', model: '', thinking: '', error: '' }
  try {
    for (const entry of optionEntries(parseLauncherFlags(flagsText))) values[entry.name] = entry.value
  } catch (error) {
    values.error = error.message
  }
  return values
}

export function setPiLauncherOption(flagsText, name, value) {
  if (!optionNames.includes(name)) throw new Error(`Unknown Pi option: ${name}`)
  const args = parseLauncherFlags(flagsText)
  const matches = optionEntries(args).filter(entry => entry.name === name)
  // Replace all occurrences, so an earlier duplicate cannot become active later.
  for (const entry of matches.slice().reverse()) args.splice(entry.index, entry.length)
  const separator = args.indexOf('--')
  const insertion = matches.length ? matches[0].index : separator < 0 ? args.length : separator
  if (String(value).trim()) args.splice(insertion, 0, `--${name}`, String(value).trim())
  return formatLauncherFlags(args)
}

export function setPiLauncherModelSelection(flagsText, { provider = '', model = '' } = {}) {
  const withProvider = setPiLauncherOption(flagsText, 'provider', provider)
  return setPiLauncherOption(withProvider, 'model', model)
}

export function groupPiModelsByProvider(models = []) {
  const byProvider = new Map()
  for (const entry of models) {
    if (!entry?.provider || !entry?.model) continue
    let group = byProvider.get(entry.provider)
    if (!group) {
      group = { provider: entry.provider, count: 0, defaultModel: entry.model, models: [] }
      byProvider.set(entry.provider, group)
    }
    group.count += 1
    group.models.push(entry)
  }
  return [...byProvider.values()].sort((a, b) => a.provider.localeCompare(b.provider))
}

export function filterPiModels(models = [], { provider = '', query = '' } = {}) {
  const normalizedProvider = String(provider || '').trim().toLowerCase()
  const hasKnownProvider = normalizedProvider && models.some(
    entry => String(entry?.provider || '').toLowerCase() === normalizedProvider,
  )
  const scoped = hasKnownProvider
    ? models.filter(entry => String(entry?.provider || '').toLowerCase() === normalizedProvider)
    : models
  const term = String(query || '').trim().toLowerCase()
  if (!term) return scoped
  return scoped
    .filter((entry) => {
      const providerId = String(entry?.provider || '').toLowerCase()
      const modelId = String(entry?.model || '').toLowerCase()
      return modelId.includes(term)
        || providerId.includes(term)
        || `${providerId}/${modelId}`.includes(term)
    })
    .sort((left, right) => {
      const leftModel = String(left.model || '').toLowerCase()
      const rightModel = String(right.model || '').toLowerCase()
      const leftStarts = leftModel.startsWith(term) ? 0 : 1
      const rightStarts = rightModel.startsWith(term) ? 0 : 1
      return leftStarts - rightStarts
        || left.provider.localeCompare(right.provider)
        || left.model.localeCompare(right.model)
    })
}

export function findPiCatalogModel(models = [], { provider = '', model = '' } = {}) {
  const rawModel = String(model || '').trim().replace(/:(off|minimal|low|medium|high|xhigh|max)$/i, '')
  if (!rawModel) return null
  const normalizedModel = rawModel.toLowerCase()
  const normalizedProvider = String(provider || '').trim().toLowerCase()
  if (normalizedProvider) {
    return models.find(entry => (
      String(entry?.provider || '').toLowerCase() === normalizedProvider
      && (
        String(entry?.model || '').toLowerCase() === normalizedModel
        || `${entry.provider}/${entry.model}`.toLowerCase() === normalizedModel
      )
    )) || null
  }
  return models.find(entry => (
    `${entry?.provider}/${entry?.model}`.toLowerCase() === normalizedModel
    || String(entry?.model || '').toLowerCase() === normalizedModel
  )) || null
}

export function validatePiLauncherOptions(args) {
  const values = readPiLauncherOptions(formatLauncherFlags(args))
  if (values.provider && !values.model) throw new Error('Pi needs a model when a provider is set.')
  if (values.thinking && !PI_THINKING_LEVELS.includes(values.thinking)) {
    throw new Error(`Pi thinking must be ${PI_THINKING_LEVELS.join(', ')}.`)
  }
}
