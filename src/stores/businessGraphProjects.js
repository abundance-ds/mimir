import { isClosedProject, projectStatusGroup, projectStatusLabel } from '../shared/graphProjectStatus.js'

export function projectClients(project, companies) {
  const byId = new Map(companies.map(company => [company.id, company]))
  return [...new Set((project.relations || []).filter(edge => edge.relation === 'for_company').map(edge => edge.target))]
    .map(id => ({ id, title: byId.get(id)?.title || 'Unavailable client' }))
    .sort((a, b) => a.title.localeCompare(b.title))
}

export function filterProjects(projects, companies, query, { status = '*', client = '', showClosed = false } = {}) {
  const terms = normalize(query).split(/\s+/).filter(Boolean)
  return projects.filter(project => {
    if (!showClosed && isClosedProject(project)) return false
    if (status !== '*' && projectStatusGroup(project) !== status) return false
    const clients = projectClients(project, companies)
    if (client === '__none__' ? clients.length : client && !clients.some(item => item.id === client)) return false
    const text = normalize([project.title, project.summary, ...(project.tags || []),
      projectStatusLabel(project), ...clients.map(item => item.title)].join(' '))
    return terms.every(term => text.includes(term))
  }).sort((a, b) => a.title.localeCompare(b.title))
}

function normalize(value) {
  return String(value || '').normalize('NFD').replace(/\p{M}/gu, '').toLowerCase()
}
