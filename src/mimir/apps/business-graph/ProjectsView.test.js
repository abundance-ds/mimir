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
    graph.nodes = [
      project('Support', 'active', { projectCategory: 'engagement', projectType: 'consulting' }),
      project('Prospect', 'candidate'), project('Unclassified', ''),
      project('Internal tools', 'in-conversation', { projectCategory: 'initiative', projectType: 'product' }),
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

  it.each(['active', 'in-conversation'])('keeps %s projects without tasks through search, filters, and view changes', async status => {
    graph.graphKinds = ['issue']
    graph.graphProjectIds = ['unrelated']
    graph.workProjectId = 'unrelated'
    expect(wrapper.findAll('[data-board-column]')).toHaveLength(6)
    expect(wrapper.find('[data-project-entry="Support"]').exists()).toBe(true)
    expect(wrapper.find('[data-board-column="initiative"]').exists()).toBe(false)
    expect(wrapper.get('[data-board-column="in-conversation"]').text()).toContain('Internal tools')
    expect(wrapper.get('[data-project-entry="Internal tools"]').text()).toContain('Initiative · Product')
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

  it('combines category and type filters in the same board and list, and clears both', async () => {
    graph.nodes = [...graph.nodes, project('Study', 'active', { projectCategory: 'initiative', projectType: 'research' })]
    await choose('projects-category-filter', 'initiative')
    expect(wrapper.findAll('[data-project-entry]')).toHaveLength(2)
    await choose('projects-type-filter', 'research')
    expect(wrapper.findAll('[data-project-entry]')).toHaveLength(1)
    expect(wrapper.get('[data-board-column="active"]').text()).toContain('Study')
    await wrapper.get('[data-graph-control="projects-view-list"]').trigger('click')
    expect(wrapper.get('[data-project-entry="Study"]').text()).toContain('Initiative · Research')
    await wrapper.get('[data-graph-control="projects-clear-filters"]').trigger('click')
    expect(wrapper.findAll('[data-project-entry]')).toHaveLength(5)
    graph.prepareSearch('initiative research')
    await flushPromises()
    expect(wrapper.findAll('[data-project-entry]')).toHaveLength(1)
    expect(wrapper.get('[data-project-entry="Study"]').exists()).toBe(true)
  })

  it('supports keyboard use of compact filters and keeps the panel open for nested options', async () => {
    const trigger = wrapper.get('[data-graph-control="projects-filters"]')
    await trigger.trigger('keydown', { key: 'ArrowDown' })
    await flushPromises()
    expect(document.activeElement).toBe(wrapper.get('[data-graph-control="projects-category-filter"]').element)
    await wrapper.get('[data-graph-control="projects-category-filter"]').trigger('click')
    await flushPromises()
    const option = document.querySelector('[data-graph-select-option="initiative"]')
    option.dispatchEvent(new Event('pointerdown', { bubbles: true }))
    option.click()
    await flushPromises()
    expect(trigger.attributes('aria-expanded')).toBe('true')
    expect(trigger.attributes('title')).toBe('Initiative')
    await wrapper.get('[data-graph-control="projects-category-filter"]').trigger('keydown', { key: 'Escape' })
    expect(trigger.attributes('aria-expanded')).toBe('false')
    expect(document.activeElement).toBe(trigger.element)
    await trigger.trigger('click')
    await wrapper.get('[data-graph-control="projects-view-list"]').trigger('pointerdown')
    expect(trigger.attributes('aria-expanded')).toBe('false')
  })

  it('groups unknown values with missing ones without treating them as selectable stages', async () => {
    graph.nodes = [...graph.nodes, project('Old', 'warm-lead', { projectCategory: 'external', projectType: 'lead' })]
    await choose('projects-category-filter', '')
    await choose('projects-type-filter', '')
    await choose('projects-status-filter', '')
    const card = wrapper.get('[data-board-column="__none__"] [data-project-entry="Old"]')
    expect(card.text()).toContain('Warm lead (unknown)')
    expect(card.text()).toContain('External (unknown) · Lead (unknown)')
    const update = vi.spyOn(graph, 'update').mockResolvedValue({})
    await choose('project-entry-status-Old', 'candidate')
    expect(update).toHaveBeenCalledWith(expect.objectContaining({ setProperties: { projectStatus: 'candidate' } }))
  })

  it('shows closed columns only on request and avoids conflicting closed filters', async () => {
    await choose('projects-status-filter', 'done')
    expect(graph.projectFilters.showClosed).toBe(true)
    expect(wrapper.find('[data-project-entry="Finished"]').exists()).toBe(true)
    await wrapper.get('[data-graph-control="projects-show-closed"]').trigger('click')
    expect(graph.projectFilters.status).toBe('*')
    expect(wrapper.find('[data-project-entry="Finished"]').exists()).toBe(false)
    await wrapper.get('[data-graph-control="projects-show-closed"]').trigger('click')
    expect(wrapper.findAll('[data-board-column]')).toHaveLength(8)
    expect(wrapper.find('[data-project-entry="Withdrawn"]').exists()).toBe(true)
  })

  it('saves only project status with the displayed revision and source path, including clearing it', async () => {
    const update = vi.spyOn(graph, 'update').mockResolvedValue({})
    await choose('project-entry-status-Support', 'in-conversation')
    expect(update).toHaveBeenLastCalledWith({ id: 'Support', expectedRevision: 'revision-1',
      expectedSourcePath: '/team/graph/Support.md', setProperties: { projectStatus: 'in-conversation' }, removeProperties: ['status'] })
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
    await wrapper.get('[data-graph-control="projects-add-in-conversation"]').trigger('click')
    expect(wrapper.emitted('create')).toEqual([['in-conversation']])
  })
})
