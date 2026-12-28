import { describe, expect, it } from 'vitest'
import {
  buildInspectorSave,
  hydrateInspectorDraft,
} from './graphInspectorPersistence.js'

describe('graph inspector file properties', () => {
  it('round-trips Team resource paths with optional labels', () => {
    const node = {
      id: 'proposal-template',
      kind: 'resource',
      title: 'Proposal template',
      summary: '',
      body: '',
      tags: [],
      relations: [],
      properties: {
        files: [
          { path: 'resources/proposal.html', label: 'HTML template' },
          'resources/brand.svg',
        ],
      },
      provenance: { scopeId: 'team:main', sourceRevision: 'rev-1' },
    }
    const draft = {}
    hydrateInspectorDraft(draft, node)

    expect(draft.files).toBe(
      'resources/proposal.html | HTML template\nresources/brand.svg',
    )

    const saved = buildInspectorSave({ node, nodes: [node], draft, tags: [] })
    expect(saved.payload.setProperties.files).toEqual([
      { path: 'resources/proposal.html', label: 'HTML template' },
      { path: 'resources/brand.svg' },
    ])
  })
})


describe('Project field persistence', () => {
  const project = properties => ({ id: 'support', kind: 'project', title: 'Support', properties,
    provenance: { sourcePath: '/team/graph/support.md', sourceRevision: 'rev-1' } })

  it.each([
    [{}, ''], [{ projectStatus: 'initiative' }, 'initiative'], [{ status: 'waiting' }, 'waiting'],
    [{ projectStatus: 'warm-lead' }, 'warm-lead'], [{ projectStatus: 'planned' }, 'planned'],
    [{ projectStatus: 'archived' }, 'archived'], [{ projectStatus: 'custom' }, 'custom'],
  ])('preserves previous or missing status during an unrelated save: %j', (properties, displayed) => {
    const node = project(properties), draft = {}
    hydrateInspectorDraft(draft, node)
    expect(draft.projectStatus).toBe(displayed)
    draft.summary = 'Updated context'
    const { payload } = buildInspectorSave({ node, draft, tags: [], nodes: [] })
    expect(payload.setProperties).not.toHaveProperty('projectStatus')
    expect(payload.removeProperties).not.toContain('status')
    expect(payload.removeProperties).not.toContain('projectStatus')
  })

  it('preserves unknown values until that field is explicitly cleared or replaced', () => {
    const node = project({ projectCategory: 'other', projectType: 'client', projectStatus: 'lost' })
    const draft = {}
    hydrateInspectorDraft(draft, node)
    draft.summary = 'Still under review'
    const patch = () => buildInspectorSave({ node, draft, tags: [], nodes: [] }).payload
    expect(patch()).toMatchObject({ setProperties: {}, removeProperties: [] })
    expect(patch().setProperties).toEqual({})
    draft.projectCategory = 'engagement'
    expect(patch().setProperties).toEqual({ projectCategory: 'engagement' })
    draft.projectType = ''
    draft.projectStatus = 'cancelled'
    expect(patch().setProperties).toEqual({ projectCategory: 'engagement', projectStatus: 'cancelled' })
    expect(patch().removeProperties).toEqual(['projectType', 'status'])
  })

  it('gives projectStatus precedence and clears both fields for None', () => {
    const node = project({ status: 'planned', projectStatus: 'in-conversation' }), draft = {}
    hydrateInspectorDraft(draft, node)
    expect(draft.projectStatus).toBe('in-conversation')
    draft.projectStatus = ''
    const { payload } = buildInspectorSave({ node, draft, tags: [], nodes: [] })
    expect(payload.removeProperties).toEqual(expect.arrayContaining(['status', 'projectStatus']))
    expect(payload.setProperties).not.toHaveProperty('projectStatus')
  })
})
