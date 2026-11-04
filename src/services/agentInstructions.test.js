import { describe, expect, it, vi } from 'vitest'
import { invoke } from '@tauri-apps/api/core'
import { AGENTS_STARTER } from '../shared/agentInstructions.js'
import { ensureWorkspaceAgentInstructions, renderWorkspaceAgentInstructions } from './agentInstructions.js'

describe('project instruction service', () => {
  it('renders the selected default without writing a project file', async () => {
    vi.mocked(invoke).mockResolvedValueOnce('# Project\n')
    await expect(renderWorkspaceAgentInstructions('/project', '# {{project_name}}\n')).resolves.toBe('# Project\n')
    expect(invoke).toHaveBeenLastCalledWith('workspace_agents_render', {
      workspace: '/project', template: '# {{project_name}}\n',
    })
  })
  it('passes the selected template and preserves the native creation result', async () => {
    vi.mocked(invoke).mockResolvedValueOnce({ created: true })
    await expect(ensureWorkspaceAgentInstructions('/project', 'Custom\n')).resolves.toEqual({ created: true })
    expect(invoke).toHaveBeenLastCalledWith('workspace_agents_ensure', {
      workspace: '/project', template: 'Custom\n',
    })
  })

  it('uses the shared default when no valid template is supplied', async () => {
    await ensureWorkspaceAgentInstructions('/project')
    expect(invoke).toHaveBeenLastCalledWith('workspace_agents_ensure', {
      workspace: '/project', template: AGENTS_STARTER,
    })
  })
})
