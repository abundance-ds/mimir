import { mount, flushPromises } from '@vue/test-utils'
import { createPinia, setActivePinia } from 'pinia'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { useBusinessGraphStore } from '../../../stores/businessGraph.js'
import ProjectsView from './ProjectsView.vue'

const project = (id, status, extra = {}) => ({ id, kind: 'project', title: id, status,
  sourcePath: `/team/graph/${id}.md`, sourceRevision: 'revision-1', scopeId: 'team', ...extra })

describe('Projects Board and List', () => {
  let graph, wrapper
  beforeEach(() => {
    setActivePinia(createPinia())
    graph = useBusinessGraphStore()
    graph.nodes = [project('Support', 'active'), project('Prospect', 'candidate'), project('Unclassified', ''), project('Internal tools', 'initiative'),
      project('Finished', 'done'), project('Withdrawn', 'cancelled'), { id: 'task', kind: 'issue', status: 'waiting' }]
    graph.setSection('projects')
    wrapper = mount(ProjectsView, { attachTo: document.body })
  })
  afterEach(() => { wrapper.unmount(); graph.stop(); document.body.innerHTML = '' })

  async function choose(control, value) {
    await wrapper.get(`[data-graph-control="${control}"]`).trigger('click')
    await flushPromises()
    document.querySelector(`[data-graph-select-option="${value}"]`).click()
    await flushPromises()
  }

  it.each(['active', 'initiative'])('keeps %s projects without tasks through search, filters, and view changes', async status => {
    graph.graphKinds = ['issue']
    graph.graphProjectIds = ['unrelated']
    graph.workProjectId = 'unrelated'
    expect(wrapper.findAll('[data-board-column]')).toHaveLength(7)
    expect(wrapper.find('[data-project-entry="Support"]').exists()).toBe(true)
    expect(wrapper.get('[data-board-column="initiative"]').text()).toContain('Internal tools')
    expect(wrapper.get('[data-board-column="__none__"] h2').text()).toBe('None')
    expect(wrapper.find('[data-project-entry="Finished"]').exists()).toBe(false)
    await choose('projects-status-filter', status)
    await wrapper.get('[data-graph-control="projects-view-list"]').trigger('click')
    expect(wrapper.findAll('[data-project-entry]')).toHaveLength(1)
    graph.prepareSearch('does not match')
    await flushPromises()
    expect(wrapper.text()).toContain('No projects match this view')
    graph.clearSearch()
    await wrapper.get('[data-graph-control="projects-view-board"]').trigger('click')
    expect(wrapper.findAll('[data-project-entry]')).toHaveLength(1)
  })

  it('shows closed columns only on request and avoids conflicting closed filters', async () => {
    await choose('projects-status-filter', 'done')
    expect(graph.projectFilters.showClosed).toBe(true)
    expect(wrapper.find('[data-project-entry="Finished"]').exists()).toBe(true)
    await wrapper.get('[data-graph-control="projects-show-closed"]').trigger('click')
    expect(graph.projectFilters.status).toBe('*')
    expect(wrapper.find('[data-project-entry="Finished"]').exists()).toBe(false)
    await wrapper.get('[data-graph-control="projects-show-closed"]').trigger('click')
    expect(wrapper.findAll('[data-board-column]')).toHaveLength(9)
    expect(wrapper.find('[data-project-entry="Withdrawn"]').exists()).toBe(true)
  })

  it('saves only project status with the displayed revision and source path, including clearing it', async () => {
    const update = vi.spyOn(graph, 'update').mockResolvedValue({})
    await choose('project-entry-status-Support', 'initiative')
    expect(update).toHaveBeenLastCalledWith({ id: 'Support', expectedRevision: 'revision-1',
      expectedSourcePath: '/team/graph/Support.md', setProperties: { projectStatus: 'initiative' }, removeProperties: ['status'] })
    await choose('project-entry-status-Support', '')
    expect(update).toHaveBeenLastCalledWith(expect.objectContaining({ setProperties: {}, removeProperties: ['status', 'projectStatus'] }))
    expect(graph.nodes.find(node => node.id === 'task').status).toBe('waiting')
    expect(wrapper.emitted('open')).toBeUndefined()
  })

  it('keeps failed changes visible and blocks repeated saves while a write is pending', async () => {
    let reject
    vi.spyOn(graph, 'update').mockImplementation(() => new Promise((_, no) => { reject = no }))
    await choose('project-entry-status-Support', 'on-hold')
    expect(wrapper.get('[data-graph-control="project-entry-status-Support"]').attributes('disabled')).toBeDefined()
    reject(new Error('The source changed. Refresh and try again.'))
    await flushPromises()
    expect(wrapper.get('[role="alert"]').text()).toContain('The source changed')
    expect(wrapper.get('[data-graph-control="project-entry-status-Support"]').text()).toContain('Active')
  })

  it('uses pointer drag to change columns and supports None as a destination', async () => {
    const update = vi.spyOn(graph, 'update').mockResolvedValue({})
    const card = wrapper.get('[data-project-entry="Support"]')
    const destination = wrapper.get('[data-board-column="__none__"]')
    const hit = vi.spyOn(document, 'elementFromPoint').mockReturnValue(destination.element)
    await card.trigger('pointerdown', { button: 0, clientX: 10, clientY: 10 })
    document.dispatchEvent(Object.assign(new Event('pointermove'), { clientX: 80, clientY: 80 }))
    document.dispatchEvent(new Event('pointerup'))
    await flushPromises()
    expect(update).toHaveBeenCalledWith(expect.objectContaining({ id: 'Support', removeProperties: ['status', 'projectStatus'] }))
    hit.mockRestore()
  })

  it('opens details and Work separately and starts a new project in its column status', async () => {
    const card = wrapper.get('[data-project-entry="Support"]')
    await card.trigger('keydown', { key: 'Enter' })
    expect(wrapper.emitted('open')[0][0].id).toBe('Support')
    await wrapper.get('[data-graph-control="project-entry-work-Support"]').trigger('click')
    expect(graph.requestedProjectWork.id).toBe('Support')
    expect(wrapper.emitted('open')).toHaveLength(1)
    await wrapper.get('[data-graph-control="projects-add-pursuing"]').trigger('click')
    expect(wrapper.emitted('create')).toEqual([['pursuing']])
  })
})
