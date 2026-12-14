export function chatModels(registry) {
  const models = (registry?.models || []).filter((model) => !model.hidden)
  const filtered = models.filter((model) => model.capabilities?.streaming && model.capabilities?.tools)
  return filtered.length ? filtered : models
}

export function ghostModels(registry) {
  const ghostOrder = registry?.defaults?.ghost || []
  const models = registry?.models || []
  return ghostOrder
    .map((id) => {
      const model = models.find((m) => m.id === id)
      return model && !model.hidden ? { ...model, shortLabel: model.shortLabel || model.displayName || model.name } : null
    })
    .filter(Boolean)
}

export function resolveGhostDefault(registry, keyStatuses) {
  const models = ghostModels(registry)
  for (const model of models) {
    if (providerConfigured(keyStatuses, model.provider)) return model
  }
  return null
}

export function modelDisplayName(model) {
  return model?.displayName || model?.name || model?.id || 'Model'
}

export function providerDisplayName(model) {
  return model?.providerLabel || title(model?.provider || '')
}

export function providerConfigured(keyStatuses, provider) {
  if (!provider) return false
  const status = (keyStatuses || []).find((item) => item.provider === provider || item.id === provider)
  return Boolean(status?.configured)
}

export function isLegacyAutoModel(modelId) {
  return !modelId || String(modelId).trim() === '' || modelId === 'auto'
}

export function resolveLegacyAutoModel(registry, keyStatuses, feature = 'chat') {
  if (feature === 'ghost') {
    return resolveGhostDefault(registry, keyStatuses) || resolveFeatureDefault(registry, 'ghost')
  }
  return resolveDefaultModel(registry, keyStatuses, feature) || resolveFeatureDefault(registry, feature)
}

export function normalizeModelId(modelId, registry) {
  if (isLegacyAutoModel(modelId)) return null
  if (registry?.models?.some((model) => model.id === modelId)) return modelId
  const legacyIds = registry?.legacyIds || {}
  return legacyIds[modelId] || modelId
}

function findSavedOnlyModel(registry, visibleModels, currentModelId) {
  if (isLegacyAutoModel(currentModelId)) return null
  const model = findModel(registry, currentModelId)
  if (!model) return null
  if (visibleModels.some((item) => item.id === model.id)) return null
  return model
}

export function modelMenuItems(registry, keyStatuses, currentModelId = null) {
  const visible = chatModels(registry)
  const items = visible.map((model) => ({
    ...model,
    disabled: !providerConfigured(keyStatuses, model.provider),
  }))
  const saved = findSavedOnlyModel(registry, visible, currentModelId)
  if (saved) {
    items.unshift({
      ...saved,
      savedOnly: true,
      disabled: !providerConfigured(keyStatuses, saved.provider),
    })
  }
  return items
}

export function ghostMenuItems(registry, keyStatuses, currentModelId = null) {
  const visible = ghostModels(registry)
  const providerOrder = ['anthropic', 'google', 'openai']
  const grouped = providerOrder.flatMap((provider) =>
    visible.filter((model) => model.provider === provider),
  )
  const other = visible.filter((model) => !providerOrder.includes(model.provider))
  const ordered = [...grouped, ...other]
  const items = ordered.map((model) => ({
    ...model,
    shortLabel: model.shortLabel || modelDisplayName(model),
    disabled: !providerConfigured(keyStatuses, model.provider),
  }))
  const saved = findSavedOnlyModel(registry, ordered, currentModelId)
  if (saved) {
    items.unshift({
      ...saved,
      shortLabel: saved.shortLabel || modelDisplayName(saved),
      savedOnly: true,
      disabled: !providerConfigured(keyStatuses, saved.provider),
    })
  }
  return items
}

export function resolveDefaultModel(registry, keyStatuses, feature = 'chat') {
  const models = chatModels(registry)
  const order = registry?.defaults?.[feature] || []
  for (const id of order) {
    const model = findModel(registry, id) || models.find((item) => item.model === id)
    if (model && !model.hidden && providerConfigured(keyStatuses, model.provider)) return model
  }
  return models.find((model) => providerConfigured(keyStatuses, model.provider)) || null
}

export function resolveConcreteModel(registry, keyStatuses, modelId, feature = 'chat') {
  const normalized = normalizeModelId(modelId, registry)
  if (!normalized) return resolveDefaultModel(registry, keyStatuses, feature)
  const model = findModel(registry, normalized)
  if (!model) return null
  return providerConfigured(keyStatuses, model.provider) ? model : null
}

export function findModel(registry, modelId) {
  if (!modelId) return null
  const normalized = normalizeModelId(modelId, registry)
  if (!normalized) return null
  return registry?.models?.find((model) => model.id === normalized)
    || registry?.models?.find((model) => model.model === normalized) || null
}

export function resolveFeatureDefault(registry, feature = 'chat') {
  const order = registry?.defaults?.[feature] || []
  for (const id of order) {
    const model = findModel(registry, id)
    if (model && !model.hidden) return model
  }
  return registry?.models?.find((model) => !model.hidden) || null
}

export function controlForModel(model, controlId = null) {
  const control = model?.control || null
  const options = Array.isArray(control?.options) ? control.options : []
  const fallback = control?.default || options[0]?.id || 'none'
  const id = options.some((option) => option.id === controlId) ? controlId : fallback
  return {
    kind: control?.kind || '',
    label: control?.label || title(control?.kind || 'Control'),
    default: fallback,
    id,
    option: options.find((option) => option.id === id) || options[0] || null,
    options,
  }
}

export function defaultControlId(model) {
  return controlForModel(model).id
}

export function controlLabel(model, controlId) {
  const control = controlForModel(model, controlId)
  return control.option?.label || title(control.id || '')
}

function title(value) {
  return String(value || '')
    .replace(/[-_]+/g, ' ')
    .replace(/\b\w/g, (char) => char.toUpperCase())
}
