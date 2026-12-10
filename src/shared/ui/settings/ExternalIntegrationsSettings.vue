<template>
  <section class="external-integrations" aria-labelledby="external-integrations-title">
    <div class="section-header">
      <div>
        <h2 id="external-integrations-title" class="section-title mb-0">Use outside Mimir</h2>
        <p class="section-copy">
          Install the <code>mimir</code> command on PATH and connect external MCP clients.
        </p>
      </div>
      <button
        type="button"
        class="icon-action"
        title="Refresh external client status"
        aria-label="Refresh external client status"
        :disabled="busy"
        data-external-refresh
        @click="refresh"
      >
        <IconRefresh :size="13" />
      </button>
    </div>

    <div v-if="loading && !state" class="loading-row">
      Checking CLI PATH and external MCP configs…
    </div>

    <template v-else-if="state">
      <div class="group-block">
        <div class="group-label">Command line</div>
        <div class="integration-row" data-external-cli-row>
          <div class="row-main">
            <div class="row-title-line">
              <IconTerminal2 :size="14" :stroke-width="1.8" class="row-icon" aria-hidden="true" />
              <span class="row-title">mimir CLI</span>
              <span class="status-word" :class="cliStatusClass" data-external-cli-status>
                {{ cliStatusLabel }}
              </span>
            </div>
            <div class="row-path">
              {{ cliDisplayPath }}
            </div>
            <p v-if="state.cli.detail" class="row-detail" :class="{ 'row-detail-error': state.cli.status === 'conflict' }">
              {{ state.cli.detail }}
            </p>
          </div>
          <div class="row-actions">
            <button
              v-if="state.cli.status === 'installed_symlink'"
              type="button"
              class="action-button"
              data-external-cli-uninstall
              :disabled="busy"
              @click="uninstallCli"
            >
              {{ activeAction === 'cli:uninstall' ? 'Removing…' : 'Uninstall' }}
            </button>
            <button
              v-else-if="state.cli.status === 'not_installed' && state.cli.installPath"
              type="button"
              class="action-button action-button-primary"
              data-external-cli-install
              :disabled="busy"
              @click="installCli"
            >
              {{ activeAction === 'cli:install' ? 'Installing…' : 'Install to PATH' }}
            </button>
            <button
              v-else-if="state.cli.status === 'not_installed'"
              type="button"
              class="action-button"
              data-external-cli-copy-export
              :disabled="busy"
              @click="copyText(state.cli.manualExport, 'PATH line copied.')"
            >
              Copy PATH line
            </button>
          </div>
        </div>
      </div>

      <div class="group-block">
        <div class="group-label">External MCP clients</div>
        <div
          v-for="client in state.clients"
          :key="client.id"
          class="integration-row"
          :data-external-client="client.id"
        >
          <div class="row-main">
            <div class="row-title-line">
              <component
                :is="iconForClient(client.id)"
                :size="14"
                :stroke-width="1.8"
                :monochrome="true"
                class="row-icon"
                aria-hidden="true"
              />
              <span class="row-title">{{ client.title }}</span>
              <span class="status-word" :class="clientStatusClass(client)" :data-external-client-status="client.id">
                {{ clientStatusLabel(client) }}
              </span>
            </div>
            <div class="row-path">{{ client.configPath }}</div>
            <p v-if="client.detail" class="row-detail row-detail-error">
              {{ client.detail }}
            </p>
          </div>
          <div class="row-actions">
            <button
              v-if="client.status === 'connected'"
              type="button"
              class="action-button"
              :data-external-disconnect="client.id"
              :disabled="busy || (requiresCliBinary(client.id) && !client.installed)"
              @click="disconnectClient(client)"
            >
              {{ activeAction === `disconnect:${client.id}` ? 'Disconnecting…' : 'Disconnect' }}
            </button>
            <button
              v-else-if="client.status === 'not_connected'"
              type="button"
              class="action-button"
              :data-external-connect="client.id"
              :disabled="busy || (requiresCliBinary(client.id) && !client.installed)"
              @click="connectClient(client)"
            >
              {{ activeAction === `connect:${client.id}` ? 'Connecting…' : 'Connect' }}
            </button>
          </div>
        </div>
      </div>

      <div class="group-block">
        <div class="snippet-header">
          <span class="group-label mb-0">Other MCP clients</span>
          <div class="snippet-actions">
            <button
              type="button"
              class="action-button"
              data-external-copy-json
              :disabled="busy"
              @click="copyText(state.genericConfigJson, 'MCP config JSON copied.')"
            >
              Copy stdio JSON
            </button>
            <button
              type="button"
              class="action-button"
              data-external-copy-url
              :disabled="busy"
              @click="copyText(state.mcpUrl, 'MCP URL copied.')"
            >
              Copy HTTP URL
            </button>
          </div>
        </div>
        <pre class="snippet-code" data-external-snippet>{{ state.genericConfigJson }}</pre>
        <div class="url-line">
          <span>HTTP endpoint</span>
          <code class="url-value">{{ state.mcpUrl }}</code>
        </div>
      </div>
    </template>

    <p v-if="error" role="alert" class="feedback feedback-error" data-external-error>{{ error }}</p>
    <p v-else-if="notice" role="status" class="feedback feedback-ok" data-external-notice>{{ notice }}</p>
  </section>
</template>

<script setup>
import { computed, onMounted, ref } from 'vue'
import { IconRefresh, IconRobot, IconTerminal2 } from '@tabler/icons-vue'
import IconProviderAnthropic from '../../../shared/icons/IconProviderAnthropic.vue'
import IconProviderGoogle from '../../../shared/icons/IconProviderGoogle.vue'
import IconProviderOpenAI from '../../../shared/icons/IconProviderOpenAI.vue'
import {
  connectExternalClient,
  disconnectExternalClient,
  installExternalCli,
  loadExternalIntegrations,
  uninstallExternalCli,
} from '../../../services/externalIntegrations.js'

const state = ref(null)
const loading = ref(false)
const activeAction = ref('')
const error = ref('')
const notice = ref('')

const busy = computed(() => loading.value || Boolean(activeAction.value))

const cliStatusLabel = computed(() => {
  const status = state.value?.cli?.status
  if (status === 'installed_symlink') return 'Installed'
  if (status === 'installed_path') return 'On PATH'
  if (status === 'conflict') return 'Conflict'
  return state.value?.cli?.installPath ? 'Not installed' : 'Manual PATH'
})

const cliStatusClass = computed(() => {
  const status = state.value?.cli?.status
  if (status === 'installed_symlink' || status === 'installed_path') return 'status-ok'
  if (status === 'conflict') return 'status-conflict'
  return 'status-muted'
})

const cliDisplayPath = computed(() => {
  const cli = state.value?.cli
  if (!cli) return ''
  return cli.activePath || cli.installPath || cli.targetPath || ''
})

onMounted(() => {
  void refresh()
})

async function refresh() {
  loading.value = true
  error.value = ''
  try {
    state.value = await loadExternalIntegrations()
  } catch (cause) {
    error.value = errorMessage(cause)
  } finally {
    loading.value = false
  }
}

async function installCli() {
  await runAction('cli:install', async () => {
    state.value = await installExternalCli()
    notice.value = 'Installed mimir on PATH.'
  })
}

async function uninstallCli() {
  await runAction('cli:uninstall', async () => {
    state.value = await uninstallExternalCli()
    notice.value = 'Removed mimir symlink from PATH.'
  })
}

async function connectClient(client) {
  await runAction(`connect:${client.id}`, async () => {
    state.value = await connectExternalClient(client.id)
    notice.value = `Connected ${client.title} to Mimir MCP.`
  })
}

async function disconnectClient(client) {
  await runAction(`disconnect:${client.id}`, async () => {
    state.value = await disconnectExternalClient(client.id)
    notice.value = `Disconnected ${client.title} from Mimir MCP.`
  })
}

async function runAction(actionId, fn) {
  activeAction.value = actionId
  error.value = ''
  notice.value = ''
  try {
    await fn()
  } catch (cause) {
    error.value = errorMessage(cause)
  } finally {
    activeAction.value = ''
  }
}

async function copyText(text, successMessage) {
  error.value = ''
  notice.value = ''
  try {
    if (!navigator.clipboard?.writeText) throw new Error('Clipboard access is unavailable.')
    await navigator.clipboard.writeText(String(text || ''))
    notice.value = successMessage
  } catch (cause) {
    error.value = errorMessage(cause)
  }
}

function requiresCliBinary(clientId) {
  return clientId === 'codex' || clientId === 'claude'
}

function clientStatusLabel(client) {
  if (client.status === 'connected') return 'Connected'
  if (client.status === 'conflict') return 'Conflict'
  return client.installed ? 'Not connected' : 'Not found'
}

function clientStatusClass(client) {
  if (client.status === 'connected') return 'status-ok'
  if (client.status === 'conflict') return 'status-conflict'
  return 'status-muted'
}

function iconForClient(clientId) {
  if (clientId === 'codex') return IconProviderOpenAI
  if (clientId === 'claude') return IconProviderAnthropic
  if (clientId === 'gemini' || clientId === 'antigravity') return IconProviderGoogle
  return IconRobot
}

function errorMessage(cause) {
  return cause instanceof Error ? cause.message : String(cause || 'External setup failed.')
}
</script>

<style scoped>
.external-integrations {
  margin-top: 24px;
  padding-top: 16px;
  border-top: 1px solid var(--color-rule-light);
}

.section-header {
  display: flex;
  align-items: flex-start;
  justify-content: space-between;
  gap: 12px;
}

.section-copy {
  margin: 4px 0 0;
  font-size: 10px;
  line-height: 1.5;
  color: var(--color-ink-3);
}

.section-copy code {
  font-family: var(--font-mono);
  font-size: 10px;
  color: var(--color-ink-2);
}

.loading-row {
  padding: 12px 0;
  font-size: 10px;
  color: var(--color-ink-3);
}

.group-block {
  margin-top: 14px;
}

.group-label {
  margin-bottom: 6px;
  font-size: 9px;
  font-weight: 600;
  text-transform: uppercase;
  letter-spacing: 0.12em;
  color: var(--color-ink-4);
}

.integration-row {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 12px;
  padding: 8px 0;
  border-top: 1px solid var(--color-rule-light);
}

.integration-row:last-child {
  border-bottom: 1px solid var(--color-rule-light);
}

.row-main {
  min-width: 0;
  flex: 1;
}

.row-title-line {
  display: flex;
  align-items: center;
  gap: 8px;
}

.row-icon {
  flex-shrink: 0;
  color: var(--color-ink-2);
}

.row-title {
  font-size: 11px;
  font-weight: 600;
  color: var(--color-ink);
}

.status-word {
  font-size: 10px;
  font-weight: 500;
}

.status-ok {
  color: var(--color-add);
}

.status-conflict {
  color: var(--color-rem);
}

.status-muted {
  color: var(--color-ink-3);
}

.row-path {
  margin-top: 2px;
  font-family: var(--font-mono);
  font-size: 9.5px;
  color: var(--color-ink-4);
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
  user-select: text;
}

.row-detail {
  margin: 4px 0 0;
  font-size: 10px;
  line-height: 1.45;
  color: var(--color-ink-3);
}

.row-detail-error {
  color: var(--color-rem);
}

.row-actions {
  display: flex;
  flex-shrink: 0;
  align-items: center;
  gap: 6px;
}

.snippet-header {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 12px;
  margin-bottom: 6px;
}

.snippet-actions {
  display: flex;
  gap: 6px;
}

.snippet-code {
  margin: 0;
  padding: 8px 10px;
  border: 1px solid var(--color-rule);
  background: var(--color-surface);
  color: var(--color-ink);
  font-family: var(--font-mono);
  font-size: 10px;
  line-height: 1.45;
  overflow-x: auto;
  user-select: text;
}

.url-line {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 12px;
  margin-top: 6px;
  font-size: 10px;
  color: var(--color-ink-3);
}

.url-value {
  font-family: var(--font-mono);
  font-size: 10px;
  color: var(--color-ink-2);
  user-select: text;
}

.action-button {
  display: inline-flex;
  min-height: 26px;
  align-items: center;
  padding: 0 10px;
  border: 1px solid var(--color-rule);
  background: var(--color-chrome-mid);
  color: var(--color-ink-2);
  font-size: 10px;
  font-weight: 600;
}

.action-button:hover:not(:disabled),
.icon-action:hover:not(:disabled) {
  background: var(--color-chrome);
  color: var(--color-ink);
}

.action-button:disabled,
.icon-action:disabled {
  opacity: 0.4;
}

.action-button:focus-visible,
.icon-action:focus-visible {
  outline: 2px solid var(--color-accent);
  outline-offset: 2px;
}

.action-button-primary {
  border-color: var(--color-accent);
  background: var(--color-accent);
  color: var(--color-accent-ink);
}

.action-button-primary:hover:not(:disabled) {
  background: var(--color-accent-2);
  color: var(--color-accent-ink);
}

.icon-action {
  display: grid;
  width: 24px;
  height: 24px;
  flex-shrink: 0;
  place-items: center;
  border: 1px solid transparent;
  background: none;
  color: var(--color-ink-3);
}

.feedback {
  margin: 10px 0 0;
  font-size: 10px;
  line-height: 1.45;
}

.feedback-error {
  color: var(--color-rem);
}

.feedback-ok {
  color: var(--color-add);
}
</style>
