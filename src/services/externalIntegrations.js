import { invoke } from '@tauri-apps/api/core'

const FALLBACK_STATUS = Object.freeze({
  cli: {
    status: 'not_installed',
    targetPath: '~/.mimir/bin/mimir',
    activePath: null,
    installPath: null,
    detail: 'CLI PATH setup is available in the desktop app.',
    manualExport: 'export PATH="$HOME/.mimir/bin:$PATH"',
  },
  clients: [
    { id: 'codex', title: 'Codex', installed: false, status: 'not_connected', configPath: '~/.codex/config.toml', detail: null },
    { id: 'claude', title: 'Claude', installed: false, status: 'not_connected', configPath: '~/.claude.json', detail: null },
    { id: 'gemini', title: 'Gemini', installed: false, status: 'not_connected', configPath: '~/.gemini/settings.json', detail: null },
    { id: 'antigravity', title: 'Antigravity', installed: false, status: 'not_connected', configPath: '~/.gemini/config/mcp_config.json', detail: null },
  ],
  mcpUrl: 'http://127.0.0.1:17532/mcp',
  proxyCommand: '~/.mimir/bin/mimir',
  proxyArgs: ['mcp-proxy'],
  genericConfigJson: JSON.stringify({
    mcpServers: {
      mimir_workbench: {
        command: '~/.mimir/bin/mimir',
        args: ['mcp-proxy'],
      },
    },
  }, null, 2),
})

export async function loadExternalIntegrations() {
  if (!window.__TAURI_INTERNALS__) return structuredClone(FALLBACK_STATUS)
  return invoke('external_integrations_status')
}

export async function installExternalCli() {
  if (!window.__TAURI_INTERNALS__) return structuredClone(FALLBACK_STATUS)
  return invoke('external_cli_install')
}

export async function uninstallExternalCli() {
  if (!window.__TAURI_INTERNALS__) return structuredClone(FALLBACK_STATUS)
  return invoke('external_cli_uninstall')
}

export async function connectExternalClient(clientId) {
  if (!window.__TAURI_INTERNALS__) return structuredClone(FALLBACK_STATUS)
  return invoke('external_client_connect', { clientId })
}

export async function disconnectExternalClient(clientId) {
  if (!window.__TAURI_INTERNALS__) return structuredClone(FALLBACK_STATUS)
  return invoke('external_client_disconnect', { clientId })
}
