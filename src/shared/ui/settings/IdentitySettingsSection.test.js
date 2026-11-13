import { flushPromises, mount } from '@vue/test-utils'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { invoke } from '@tauri-apps/api/core'
import { useSettingsStore } from '../../../stores/settings.js'
import IdentitySettingsSection from './IdentitySettingsSection.vue'

const paul = { id: 'paul', kind: 'person', title: 'Paul', relations: [], provenance: { sourcePath: '/team/graph/paul.md', sourceRevision: 'person-r1' } }
const company = { id: 'abundance', kind: 'company', title: 'Abundance DS' }
let snapshot, wrapper
beforeEach(() => {
  localStorage.clear()
  useSettingsStore().settingsReady = true
  snapshot = { people: [paul], companies: [company], organisationId: 'abundance', organisation: company,
    teamScopeId: 'team:main', teamRevision: 'r1', defaultScopeId: 'team:main', colleagueIds: [], legacyMemberIds: [] }
  vi.mocked(invoke).mockReset().mockImplementation(async (command, args) => {
    if (command === 'graph_identity') return structuredClone(snapshot)
    if (command === 'graph_get') return structuredClone(paul)
    if (command === 'graph_set_organisation') snapshot = { ...snapshot, organisationId: args.request.organisationId, teamRevision: 'r2' }
    return null
  })
})
afterEach(() => wrapper?.unmount())
async function render(props = {}) {
  wrapper = mount(IdentitySettingsSection, { props, attachTo: document.body })
  await flushPromises()
}
async function choose(field, value) {
  await wrapper.get(`[data-identity-${field}]`).trigger('click')
  await flushPromises()
  document.querySelector(`[data-graph-select-option="${value}"]`).click()
  await flushPromises()
}
async function save() { await wrapper.get('form').trigger('submit'); await flushPromises() }

describe('identity setup', () => {
  it('reuses an existing Person and saves only the local pointer and reviewed relation', async () => {
    await render()
    await choose('person', 'paul')
    expect(wrapper.text()).toContain('Saving will link Paul to Abundance DS')
    await save()
    expect(useSettingsStore().businessGraphSelfPersonId).toBe('paul')
    expect(useSettingsStore().businessGraphOrganisationId).toBe('')
    expect(invoke).toHaveBeenCalledWith('graph_update', expect.objectContaining({ patch: expect.objectContaining({
      id: 'paul', expectedRevision: 'person-r1', expectedSourcePath: '/team/graph/paul.md',
      relations: [{ relation: 'works_at', target: 'abundance', legacy: false }],
    }) }))
    expect(invoke.mock.calls.some(([name]) => ['graph_create', 'graph_set_organisation'].includes(name))).toBe(false)
    expect(wrapper.emitted('complete')).toHaveLength(1)
  })

  it('supports personal use without a Team or an employer', async () => {
    snapshot = { ...snapshot, teamScopeId: null, teamRevision: null, organisationId: null, organisation: null, defaultScopeId: 'private' }
    await render()
    await choose('person', 'paul')
    await save()
    expect(useSettingsStore().businessGraphSelfPersonId).toBe('paul')
    expect(invoke.mock.calls.some(([name]) => ['graph_update', 'graph_set_organisation'].includes(name))).toBe(false)
  })

  it('keeps the form open when a concurrent Team edit rejects the save', async () => {
    await render()
    await choose('organisation', '')
    invoke.mockImplementation(async command => {
      if (command === 'graph_set_organisation') throw new Error('Team settings changed. Reload and try again.')
      if (command === 'graph_identity') return snapshot
      return null
    })
    await save()
    expect(wrapper.get('[role="alert"]').text()).toContain('Team settings changed')
    expect(wrapper.emitted('complete')).toBeUndefined()
    expect(useSettingsStore().identitySetupComplete).toBe(false)
  })

  it('shows unavailable references and lets the user clear them', async () => {
    useSettingsStore().set('businessGraphSelfPersonId', 'missing-person')
    snapshot = { ...snapshot, organisationId: 'missing-company', organisation: null }
    await render()
    expect(wrapper.get('[data-identity-person]').text()).toContain('Unavailable entry')
    expect(wrapper.get('[data-identity-organisation]').text()).toContain('Unavailable entry')
    await choose('person', '')
    await choose('organisation', '')
    await save()
    expect(invoke).toHaveBeenCalledWith('graph_set_organisation', { request: { organisationId: null, expectedRevision: 'r1' } })
    expect(useSettingsStore().businessGraphSelfPersonId).toBe('')
  })

  it('allows Skip without creating or changing Graph entries', async () => {
    await render({ onboarding: true })
    await wrapper.findAll('button').find(button => button.text() === 'Skip').trigger('click')
    await flushPromises()
    expect(useSettingsStore().identitySetupComplete).toBe(true)
    expect(wrapper.emitted('complete')).toHaveLength(1)
    expect(invoke.mock.calls.some(([name]) => ['graph_create', 'graph_update', 'graph_set_organisation'].includes(name))).toBe(false)
  })

  it('creates new entries in the Team and retries a partial save without duplicates', async () => {
    await render()
    for (const [field, title] of [['organisation', 'New company'], ['person', 'New person']]) {
      await wrapper.get(`[data-identity-${field}]`).trigger('click')
      await flushPromises()
      const search = document.querySelector('[data-graph-select-search]')
      search.value = title
      search.dispatchEvent(new Event('input', { bubbles: true }))
      await flushPromises()
      document.querySelector('[data-graph-select-create]').click()
      await flushPromises()
    }
    let fail = true
    invoke.mockImplementation(async (command, args) => {
      if (command === 'graph_create') return { id: `new-${args.create.kind}` }
      if (command === 'graph_get') return { ...paul, id: 'new-person' }
      if (command === 'graph_set_organisation') snapshot = { ...snapshot, organisationId: args.request.organisationId, teamRevision: 'r2' }
      if (command === 'graph_update' && fail) throw new Error('File changed. Try again.')
      if (command === 'graph_identity') return snapshot
      return null
    })
    await save()
    expect(wrapper.get('[role="alert"]').text()).toContain('File changed')
    expect(wrapper.emitted('complete')).toBeUndefined()
    fail = false
    await save()
    const creates = invoke.mock.calls.filter(([name]) => name === 'graph_create')
    expect(creates).toHaveLength(2)
    expect(creates.map(([, args]) => args.create)).toEqual([
      expect.objectContaining({ kind: 'company', title: 'New company', scopeId: 'team:main' }),
      expect.objectContaining({ kind: 'person', title: 'New person', scopeId: 'team:main' }),
    ])
    expect(useSettingsStore().businessGraphSelfPersonId).toBe('new-person')
    expect(wrapper.emitted('complete')).toHaveLength(1)
  })
})
