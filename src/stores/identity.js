import { computed, onMounted, onUnmounted, ref, watch } from 'vue'
import { defineStore } from 'pinia'
import { invoke } from '@tauri-apps/api/core'
import { listen } from '@tauri-apps/api/event'
import { useSettingsStore } from './settings.js'

export const useIdentityStore = defineStore('identity', () => {
  const settings = useSettingsStore()
  const snapshot = ref(null)
  const error = ref('')
  const loading = ref(false)
  const ready = ref(false)
  const people = computed(() => snapshot.value?.people || [])
  const companies = computed(() => snapshot.value?.companies || [])
  const organisation = computed(() => snapshot.value?.organisation || null)
  const selfId = computed(() => String(settings.businessGraphSelfPersonId || ''))
  const self = computed(() => people.value.find(person => person.id === selfId.value) || null)
  const colleagueIds = computed(() => new Set(snapshot.value?.colleagueIds || []))
  const legacyPeople = computed(() => people.value.filter(person => snapshot.value?.legacyMemberIds?.includes(person.id)))
  let request = 0
  let leases = 0
  let generation = 0
  let listeners = []
  let pendingRefresh = Promise.resolve()

  async function refresh() {
    const current = ++request
    loading.value = true
    pendingRefresh = (async () => {
      try {
        const next = await invoke('graph_identity')
        if (current !== request) return
        if (!next) throw new Error('Identity could not be loaded.')
        snapshot.value = next
        error.value = ''
        ready.value = true
      } catch (cause) {
        if (current === request) error.value = cause?.message || String(cause)
      } finally {
        if (current === request) loading.value = false
      }
    })()
    // A save awaiting refresh must also wait for any newer sync event.
    let completion
    do {
      completion = pendingRefresh
      await completion
    } while (completion !== pendingRefresh)
  }

  function rank(person) {
    return person.id === selfId.value ? 0 : colleagueIds.value.has(person.id) ? 1 : 2
  }
  function sortPeople(items = people.value) {
    return [...items].sort((a, b) => rank(a) - rank(b) || String(a.title || '').localeCompare(String(b.title || '')))
  }
  function hint(person) {
    return person.id === selfId.value ? 'You' : colleagueIds.value.has(person.id) ? 'Colleague' : ''
  }

  function retain() {
    leases++
    if (leases === 1) {
      const current = ++generation
      window.addEventListener('focus', refresh)
      void Promise.allSettled(['mimir://graph-changed', 'mimir://identity-changed'].map(name => listen(name, refresh)))
        .then(results => {
          const stops = results.filter(result => result.status === 'fulfilled').map(result => result.value)
          if (current !== generation) stops.forEach(stop => stop())
          else { listeners = stops; void refresh() }
        })
    } else { void refresh() }
    let released = false
    return () => {
      if (released) return
      released = true
      if (--leases === 0) {
        generation++
        request++
        loading.value = false
        listeners.splice(0).forEach(stop => stop())
        window.removeEventListener('focus', refresh)
      }
    }
  }

  watch(() => settings.businessGraphOrganisationId, async () => {
    if (leases) { await settings.flush(); await refresh() }
  })

  return { snapshot, people, companies, organisation, selfId, self, colleagueIds, legacyPeople,
    ready, error, loading, refresh, retain, sortPeople, hint }
})

// The same native snapshot serves settings, Graph, and Scribe, with one listener
// lease per mounted consumer. Late subscriptions cannot outlive their window.
export function useGraphIdentity() {
  const identity = useIdentityStore()
  let release = () => {}
  onMounted(() => { release = identity.retain() })
  onUnmounted(() => release())
  return identity
}
