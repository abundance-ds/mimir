// Project categories and engagement stages are independent of issue progress.
export const PROJECT_STATUSES = Object.freeze([
  { id: '', label: 'None' },
  { id: 'initiative', label: 'Initiative' },
  { id: 'candidate', label: 'Candidate' },
  { id: 'pursuing', label: 'Pursuing' },
  { id: 'contracting', label: 'Contracting' },
  { id: 'active', label: 'Active' },
  { id: 'on-hold', label: 'On hold' },
  { id: 'done', label: 'Done' },
  { id: 'cancelled', label: 'Cancelled' },
])

const legacyStatuses = Object.freeze({
  'warm-lead': 'candidate', planned: 'active', waiting: 'on-hold', completed: 'done',
})

export function projectStatus(node) {
  const value = node?.properties?.projectStatus ?? node?.properties?.status ?? node?.status ?? ''
  return legacyStatuses[value] || value
}

export function projectStatusOptions(value = '') {
  return PROJECT_STATUSES.some(option => option.id === value) ? PROJECT_STATUSES
    : [...PROJECT_STATUSES, { id: value, label: `${String(value).replace(/^./, letter => letter.toUpperCase()).replaceAll('-', ' ')} (previous status)`, disabled: true }]
}

export function projectStatusLabel(node) {
  const value = projectStatus(node)
  return projectStatusOptions(value).find(option => option.id === value)?.label || 'None'
}

export function projectStatusGroup(node) {
  const value = projectStatus(node)
  return PROJECT_STATUSES.some(option => option.id === value) ? value : ''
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
