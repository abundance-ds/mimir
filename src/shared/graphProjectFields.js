import fields from './graphProjectFields.json'

function label(value) {
  return String(value).replaceAll('-', ' ').replace(/^./, letter => letter.toUpperCase())
}

function options(values, emptyLabel) {
  return Object.freeze([{ id: '', label: emptyLabel }, ...values.map(id => ({ id, label: label(id) }))])
}

export const PROJECT_CATEGORIES = options(fields.projectCategory, 'Not set')
export const PROJECT_TYPES = options(fields.projectType, 'Not set')
export const PROJECT_STATUSES = options(fields.projectStatus, 'None')

// Unknown values share the empty group, but stay visible until the user edits that field.
export function projectFieldGroup(choices, value) {
  return choices.some(option => option.id === value) ? value : ''
}

export function projectFieldLabel(choices, value = '') {
  return choices.find(option => option.id === value)?.label ?? `${label(value)} (unknown)`
}

export function projectFieldOptions(choices, value) {
  if (!value || projectFieldGroup(choices, value)) return choices
  return [...choices, { id: value, label: projectFieldLabel(choices, value), disabled: true }]
}

export function projectStatus(node) {
  return node?.properties?.projectStatus ?? node?.properties?.status ?? node?.status ?? ''
}

export function projectStatusLabel(node) {
  return projectFieldLabel(PROJECT_STATUSES, projectStatus(node))
}

export function projectStatusGroup(node) {
  return projectFieldGroup(PROJECT_STATUSES, projectStatus(node))
}

export function isClosedProject(node) {
  return ['done', 'cancelled'].includes(projectStatus(node))
}

export function projectStatusPatch(value) {
  return {
    setProperties: value ? { projectStatus: value } : {},
    removeProperties: value ? ['status'] : ['status', 'projectStatus'],
  }
}
