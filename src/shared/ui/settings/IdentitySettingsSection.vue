<template>
  <form class="identity-form" @submit.prevent="save">
    <p class="identity-description">Select your Person entry and your organisation. You can change these later.</p>
    <button v-if="!identity.snapshot?.teamScopeId" type="button" class="identity-link" :disabled="busy" @click="$emit('teamSetup')">Join an existing Team first…</button>
    <label class="identity-field">
      <span>You</span>
      <GraphSelect v-model="personId" data-identity-person aria-label="You" variant="field"
        :options="personOptions" :disabled="busy || !identity.ready" searchable search-placeholder="Find your name"
        create-label="New Person" @create="newPersonName = $event; personId = NEW" />
    </label>
    <label v-if="personId === NEW" class="identity-field">
      <span>Your name</span>
      <input v-model="newPersonName" data-identity-person-name autocomplete="off" autocorrect="off" autocapitalize="off" writingsuggestions="false" spellcheck="false" :disabled="busy" />
    </label>
    <label class="identity-field">
      <span>Your organisation <small>Optional</small></span>
      <GraphSelect v-model="organisationId" data-identity-organisation aria-label="Your organisation" variant="field"
        :options="companyOptions" :disabled="busy || !identity.ready" searchable search-placeholder="Find your organisation"
        create-label="New Company" @create="newCompanyName = $event; organisationId = NEW" />
    </label>
    <label v-if="organisationId === NEW" class="identity-field">
      <span>Organisation name</span>
      <input v-model="newCompanyName" data-identity-company-name autocomplete="off" autocorrect="off" autocapitalize="off" writingsuggestions="false" spellcheck="false" :disabled="busy" />
    </label>
    <p class="identity-description">{{ identity.snapshot?.teamScopeId ? 'The organisation is shared with your Team. Your selection of You stays on this device.' : 'These selections stay on this device until you set up a shared Team.' }}</p>
    <p v-if="needsAffiliation" class="identity-description">Saving will link {{ selectedPersonTitle }} to {{ selectedCompanyTitle }} with Works at.</p>
    <p v-if="error || identity.error" role="alert" class="text-rem text-xs">{{ error || identity.error }}</p>
    <p v-if="notice" role="status" class="text-ink-3 text-xs">{{ notice }}</p>
    <div class="identity-actions">
      <button v-if="error || identity.error" type="button" :disabled="busy" @click="reload">Reload</button>
      <button v-if="onboarding" type="button" :disabled="busy" @click="skip">Skip</button>
      <button type="submit" data-identity-save class="identity-save" :disabled="busy || !identity.ready || !valid">{{ busy ? 'Saving…' : onboarding ? 'Continue' : 'Save' }}</button>
    </div>
    <details v-if="!onboarding && identity.legacyPeople.length" class="identity-legacy">
      <summary>Review previous Team members ({{ identity.legacyPeople.length }})</summary>
      <p>Colleagues now use the Works at relation. Existing records stay intact until you choose an organisation.</p>
      <div v-for="person in identity.legacyPeople" :key="person.id" class="identity-legacy-person">
        <span>{{ person.title }}</span>
        <button v-if="identity.organisation && !hasCompany(person) && person.status !== 'former'" type="button" :disabled="busy"
          @click="linkLegacyPerson(person)">Link to {{ identity.organisation.title }}</button>
        <span v-else class="text-ink-3">{{ person.status === 'former' ? 'Former person' : 'Review Works at in Graph' }}</span>
      </div>
    </details>
  </form>
</template>

<script setup>
import { computed, ref, watch } from 'vue'
import { invoke } from '@tauri-apps/api/core'
import GraphSelect from '../../../mimir/apps/business-graph/GraphSelect.vue'
import { useGraphIdentity } from '../../../stores/identity.js'
import { useSettingsStore } from '../../../stores/settings.js'
import { createGraphNode, getGraphNode, updateGraphNode } from '../../../services/businessGraph.js'

const props = defineProps({ onboarding: Boolean })
const emit = defineEmits(['complete', 'teamSetup'])
const identity = useGraphIdentity()
const settings = useSettingsStore()
const NEW = '__new__'
const personId = ref(settings.businessGraphSelfPersonId || '')
const organisationId = ref('')
const newPersonName = ref('')
const newCompanyName = ref('')
const busy = ref(false)
const error = ref('')
const notice = ref('')
let baseline = null

watch(() => identity.snapshot, value => {
  if (!value || busy.value) return
  if (baseline && (personId.value !== (settings.businessGraphSelfPersonId || '')
    || organisationId.value !== (baseline.organisationId || ''))) return
  baseline = value
  organisationId.value = value.organisationId || ''
}, { immediate: true })

const personOptions = computed(() => [
  { value: '', label: 'Not set' },
  ...identity.sortPeople().map(person => ({ value: person.id, label: person.title, hint: identity.hint(person) })),
  ...unavailableOption(personId.value, identity.people),
  ...(personId.value === NEW ? [{ value: NEW, label: newPersonName.value || 'New Person' }] : []),
])
const companyOptions = computed(() => [
  { value: '', label: identity.snapshot?.teamScopeId ? 'None' : 'Personal use / None' },
  ...identity.companies.map(company => ({ value: company.id, label: company.title })),
  ...unavailableOption(organisationId.value, identity.companies),
  ...(organisationId.value === NEW ? [{ value: NEW, label: newCompanyName.value || 'New Company' }] : []),
])
function unavailableOption(id, nodes) {
  return id && id !== NEW && !nodes.some(node => node.id === id) ? [{ value: id, label: 'Unavailable entry' }] : []
}
const valid = computed(() => (personId.value !== NEW || newPersonName.value.trim())
  && (organisationId.value !== NEW || newCompanyName.value.trim()))
const selectedPerson = computed(() => identity.people.find(person => person.id === personId.value))
const selectedPersonTitle = computed(() => personId.value === NEW ? newPersonName.value.trim() || 'you' : selectedPerson.value?.title || 'you')
const selectedCompanyTitle = computed(() => organisationId.value === NEW ? newCompanyName.value.trim() || 'your organisation'
  : identity.companies.find(company => company.id === organisationId.value)?.title || 'your organisation')
const needsAffiliation = computed(() => personId.value && organisationId.value
  && !selectedPerson.value?.relations?.some(edge => edge.relation === 'works_at' && edge.target === organisationId.value))
function hasCompany(person) { return person.relations?.some(edge => edge.relation === 'works_at') }

async function linkPerson(id, companyId) {
  const node = await getGraphNode(id)
  if (!node || node.kind !== 'person') throw new Error('This Person is unavailable. Reload and try again.')
  if (node.relations?.some(edge => edge.relation === 'works_at' && edge.target === companyId)) return
  await updateGraphNode({ id, expectedRevision: node.provenance.sourceRevision, expectedSourcePath: node.provenance.sourcePath,
    relations: [...(node.relations || []), { relation: 'works_at', target: companyId, legacy: false }] })
}

async function save() {
  if (!valid.value || busy.value || !baseline) return
  busy.value = true; error.value = ''; notice.value = ''
  try {
    if (baseline.teamScopeId !== identity.snapshot?.teamScopeId
      || baseline.teamRevision !== identity.snapshot?.teamRevision) {
      throw new Error('Team settings changed. Reload and try again.')
    }
    const scopeId = baseline.defaultScopeId
    if (organisationId.value === NEW) {
      const company = await createGraphNode({ kind: 'company', title: newCompanyName.value.trim(), scopeId, properties: { status: 'active' } })
      organisationId.value = company.id
    }
    if (personId.value === NEW) {
      const person = await createGraphNode({ kind: 'person', title: newPersonName.value.trim(), scopeId, properties: { status: 'active' } })
      personId.value = person.id
    }
    if (baseline.teamScopeId && organisationId.value !== (baseline.organisationId || '')) {
      await invoke('graph_set_organisation', { request: { organisationId: organisationId.value || null, expectedRevision: baseline.teamRevision } })
      baseline = { ...baseline, organisationId: organisationId.value }
      await identity.refresh()
      if (identity.error) throw new Error(identity.error)
      if ((identity.snapshot.organisationId || '') !== organisationId.value) {
        throw new Error('Team settings changed. Reload and try again.')
      }
      baseline = identity.snapshot
    }
    if (personId.value && organisationId.value) await linkPerson(personId.value, organisationId.value)
    settings.set('businessGraphSelfPersonId', personId.value)
    if (!baseline.teamScopeId) settings.set('businessGraphOrganisationId', organisationId.value)
    settings.set('identitySetupComplete', true)
    if (!await settings.flush()) throw new Error('Settings could not be saved. Try again.')
    await identity.refresh()
    baseline = identity.snapshot
    notice.value = 'Saved.'
    emit('complete')
  } catch (cause) { error.value = cause?.message || String(cause) }
  finally { busy.value = false }
}

async function skip() {
  if (busy.value) return
  busy.value = true
  try {
    settings.set('identitySetupComplete', true)
    if (await settings.flush()) emit('complete')
    else error.value = 'Settings could not be saved. Try again.'
  } finally { busy.value = false }
}

async function linkLegacyPerson(person) {
  busy.value = true; error.value = ''
  try { await linkPerson(person.id, identity.organisation.id); await identity.refresh() }
  catch (cause) { error.value = cause?.message || String(cause) }
  finally { busy.value = false }
}

async function reload() {
  await identity.refresh()
  if (!identity.error) {
    baseline = identity.snapshot
    organisationId.value = baseline.organisationId || ''
    personId.value = settings.businessGraphSelfPersonId || ''
    error.value = ''
  }
}
defineExpose({ skip })
</script>

<style scoped>
.identity-form { display: flex; flex-direction: column; gap: 16px; font-size: 12px; }
.identity-description { margin: 0; color: var(--color-ink-3); line-height: 1.5; }
.identity-field { display: flex; flex-direction: column; gap: 6px; min-width: 0; }
.identity-field > span { font-weight: 600; }
.identity-field small { margin-left: 6px; font-weight: 400; color: var(--color-ink-3); }
.identity-field input { padding: 7px 9px; border: 1px solid var(--color-rule); background: var(--color-surface); color: var(--color-ink); }
.identity-actions { display: flex; justify-content: flex-end; gap: 8px; }
button { padding: 6px 10px; border: 1px solid var(--color-rule); }
button:hover:not(:disabled) { background: var(--color-chrome-mid); }
button:disabled { opacity: .5; }
button:focus-visible, input:focus-visible { outline: 2px solid var(--color-accent); outline-offset: 2px; }
.identity-save { background: var(--color-accent); color: var(--color-surface); }
.identity-link { align-self: flex-start; }
.identity-legacy { border-top: 1px solid var(--color-rule-light); padding-top: 12px; }
.identity-legacy summary { cursor: pointer; }
.identity-legacy p { color: var(--color-ink-3); margin: 8px 0; }
.identity-legacy-person { display: flex; flex-wrap: wrap; align-items: center; justify-content: space-between; gap: 8px; padding: 6px 0; }
</style>
