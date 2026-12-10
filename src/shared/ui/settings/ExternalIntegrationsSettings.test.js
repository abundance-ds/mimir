import { beforeEach, describe, expect, it, vi } from 'vitest'
import { flushPromises, mount } from '@vue/test-utils'

vi.mock('../../../services/externalIntegrations.js', () => ({
  loadExternalIntegrations: vi.fn(),
  installExternalCli: vi.fn(),
  uninstallExternalCli: vi.fn(),
  connectExternalClient: vi.fn(),
  disconnectExternalClient: vi.fn(),
}))

import {
  connectExternalClient,
  disconnectExternalClient,
  installExternalCli,
  loadExternalIntegrations,
  uninstallExternalCli,
} from '../../../services/externalIntegrations.js'
import ExternalIntegrationsSettings from './ExternalIntegrationsSettings.vue'

function sampleStatus(overrides = {}) {
  return {
    cli: {
      status: 'not_installed',
      targetPath: '/Users/me/.mimir/bin/mimir',
      activePath: null,
      installPath: '/opt/homebrew/bin/mimir',
      detail: null,
      manualExport: 'export PATH="$HOME/.mimir/bin:$PATH"',
    },
    clients: [
      { id: 'codex', title: 'Codex', installed: true, status: 'not_connected', configPath: '/Users/me/.codex/config.toml', detail: null },
      { id: 'claude', title: 'Claude', installed: false, status: 'not_connected', configPath: '/Users/me/.claude.json', detail: null },
      { id: 'gemini', title: 'Gemini', installed: true, status: 'connected', configPath: '/Users/me/.gemini/settings.json', detail: null },
      { id: 'antigravity', title: 'Antigravity', installed: true, status: 'conflict', configPath: '/Users/me/.gemini/config/mcp_config.json', detail: 'Antigravity already has an unrelated mimir_workbench server.' },
    ],
    mcpUrl: 'http://127.0.0.1:17532/mcp',
    proxyCommand: '/Users/me/.mimir/bin/mimir',
    proxyArgs: ['mcp-proxy'],
    genericConfigJson: '{\n  "mcpServers": {\n    "mimir_workbench": {\n      "command": "/Users/me/.mimir/bin/mimir",\n      "args": ["mcp-proxy"]\n    }\n  }\n}',
    ...overrides,
  }
}

describe('ExternalIntegrationsSettings', () => {
  beforeEach(() => {
    vi.resetAllMocks()
    loadExternalIntegrations.mockResolvedValue(sampleStatus())
  })

  it('shows CLI PATH status, external clients, conflicts, and copyable MCP config', async () => {
    const wrapper = mount(ExternalIntegrationsSettings)
    await flushPromises()

    expect(wrapper.get('[data-external-cli-status]').text()).toBe('Not installed')
    expect(wrapper.get('[data-external-cli-install]').exists()).toBe(true)
    expect(wrapper.get('[data-external-client-status="codex"]').text()).toBe('Not connected')
    expect(wrapper.get('[data-external-client-status="claude"]').text()).toBe('Not found')
    expect(wrapper.get('[data-external-connect="claude"]').attributes('disabled')).toBeDefined()
    expect(wrapper.get('[data-external-client-status="gemini"]').text()).toBe('Connected')
    expect(wrapper.get('[data-external-client-status="antigravity"]').text()).toBe('Conflict')
    expect(wrapper.find('[data-external-connect="antigravity"]').exists()).toBe(false)
    expect(wrapper.get('[data-external-snippet]').text()).toContain('mcp-proxy')
  })

  it('installs and uninstalls the CLI symlink explicitly', async () => {
    installExternalCli.mockResolvedValue(sampleStatus({
      cli: {
        status: 'installed_symlink',
        targetPath: '/Users/me/.mimir/bin/mimir',
        activePath: '/opt/homebrew/bin/mimir',
        installPath: null,
        detail: null,
        manualExport: 'export PATH="$HOME/.mimir/bin:$PATH"',
      },
    }))
    uninstallExternalCli.mockResolvedValue(sampleStatus())

    const wrapper = mount(ExternalIntegrationsSettings)
    await flushPromises()

    await wrapper.get('[data-external-cli-install]').trigger('click')
    await flushPromises()
    expect(installExternalCli).toHaveBeenCalledOnce()
    expect(wrapper.get('[data-external-cli-status]').text()).toBe('Installed')
    expect(wrapper.get('[data-external-notice]').text()).toContain('Installed mimir')

    await wrapper.get('[data-external-cli-uninstall]').trigger('click')
    await flushPromises()
    expect(uninstallExternalCli).toHaveBeenCalledOnce()
    expect(wrapper.get('[data-external-cli-status]').text()).toBe('Not installed')
  })

  it('connects and disconnects external clients and surfaces errors', async () => {
    connectExternalClient.mockResolvedValue(sampleStatus({
      clients: sampleStatus().clients.map(client => (
        client.id === 'codex' ? { ...client, status: 'connected' } : client
      )),
    }))
    disconnectExternalClient.mockRejectedValue(new Error('Could not update Gemini settings'))

    const wrapper = mount(ExternalIntegrationsSettings)
    await flushPromises()

    await wrapper.get('[data-external-connect="codex"]').trigger('click')
    await flushPromises()
    expect(connectExternalClient).toHaveBeenCalledWith('codex')
    expect(wrapper.get('[data-external-client-status="codex"]').text()).toBe('Connected')

    await wrapper.get('[data-external-disconnect="gemini"]').trigger('click')
    await flushPromises()
    expect(disconnectExternalClient).toHaveBeenCalledWith('gemini')
    expect(wrapper.get('[data-external-error]').text()).toContain('Could not update Gemini settings')
  })

  it('copies the generic stdio config JSON and HTTP URL', async () => {
    const writeText = vi.fn().mockResolvedValue(undefined)
    Object.defineProperty(navigator, 'clipboard', {
      configurable: true,
      value: { writeText },
    })

    const wrapper = mount(ExternalIntegrationsSettings)
    await flushPromises()

    await wrapper.get('[data-external-copy-json]').trigger('click')
    await flushPromises()
    expect(writeText).toHaveBeenCalledWith(sampleStatus().genericConfigJson)

    await wrapper.get('[data-external-copy-url]').trigger('click')
    await flushPromises()
    expect(writeText).toHaveBeenCalledWith('http://127.0.0.1:17532/mcp')
  })
})
