<template>
  <section class="summary" aria-label="Work by project" data-tracker-projects>
    <template v-if="projectKey === null">
      <header class="summary-head">
        <div>
          <h2>Work by project</h2>
          <p class="work-total">{{ duration(work) }} <span>of work</span></p>
        </div>
        <dl class="other-totals">
          <div v-for="[name, seconds] in secondary" :key="name">
            <dt>{{ name }}</dt>
            <dd>{{ duration(seconds) }}</dd>
          </div>
        </dl>
      </header>
      <div v-if="week.length" class="week" aria-label="Daily work totals">
        <button
          v-for="day in week"
          :key="day.date"
          type="button"
          class="weekday"
          :aria-label="day.date + ', ' + duration(day.seconds) + ' work'"
          @click="$emit('day', day.date)"
        >
          <span>{{ day.label }}</span
          ><strong>{{ day.seconds ? duration(day.seconds) : '—' }}</strong>
          <i class="daily-plot" aria-hidden="true"><i :style="{ width: day.width + '%' }" /></i>
        </button>
      </div>
      <div v-if="rows.length" class="rows">
        <button
          v-for="row in rows"
          :key="row.key"
          type="button"
          class="project-row"
          @click="$emit('project', row.key)"
        >
          <span class="project-name">{{ row.name }}</span>
          <span class="bar" aria-hidden="true"
            ><i :style="{ width: (100 * row.seconds) / Math.max(1, work) + '%' }"
          /></span>
          <span class="time">{{ duration(row.seconds) }}</span>
          <IconChevronRight :size="13" />
        </button>
      </div>
      <p v-else class="empty">No work recorded in this period.</p>
      <p v-if="rows.length === 1 && !rows[0].key" class="empty">
        Tracker has no project assignments for this period. Select the row to review its sessions.
      </p>
    </template>
    <template v-else>
      <button class="back" type="button" @click="$emit('project', null)">
        <IconChevronLeft :size="13" /> All projects
      </button>
      <header class="summary-head">
        <div>
          <h2>{{ selected?.name || 'Project' }}</h2>
          <p class="work-total">{{ duration(selected?.seconds) }} <span>of work</span></p>
        </div>
        <dl v-if="selected?.key" class="other-totals">
          <div>
            <dt>In Mimir</dt>
            <dd>{{ duration(selected.directSeconds) }}</dd>
          </div>
          <div>
            <dt>Inferred</dt>
            <dd>{{ duration(selected.inferredSeconds) }}</dd>
          </div>
          <div v-if="selected.manualSeconds">
            <dt>Assigned by you</dt>
            <dd>{{ duration(selected.manualSeconds) }}</dd>
          </div>
        </dl>
      </header>
      <template v-if="!sessionOpen">
        <section v-for="group in groups" :key="group.day" class="day">
          <h3>{{ group.day }}</h3>
          <button
            v-for="session in group.sessions"
            :key="session.startMs"
            type="button"
            class="session"
            @click="$emit('session', session)"
          >
            <span>{{ clock.format(session.startMs) }} – {{ clock.format(session.endMs) }}</span>
            <span class="time">{{ duration(session.seconds) }}</span
            ><IconChevronRight :size="13" />
          </button>
        </section>
        <button v-if="sessions.length > limit" class="back" type="button" @click="limit += 30">
          Show earlier sessions
        </button>
        <p v-if="!sessions.length" class="empty">No work recorded for this project in this period.</p>
      </template>
    </template>
  </section>
</template>
<script setup>
import { computed, ref, watch } from 'vue'
import { IconChevronLeft, IconChevronRight } from '@tabler/icons-vue'
import { duration } from './trackerDuration.js'
const props = defineProps({
  report: { type: Object, required: true },
  projectKey: { type: String, default: null },
  timezone: String,
  sessionOpen: Boolean,
})
defineEmits(['project', 'session', 'day'])
const week = computed(() => {
  const { startMs, endMs, days = [] } = props.report
  const length = (endMs - startMs) / 86400000
  if (!(length >= 6.9 && length <= 7.1)) return []
  const byDay = new Map(days.map((d) => [d.date, d.totals?.Work || 0]))
  const max = Math.max(1, ...byDay.values())
  const result = []
  const format = new Intl.DateTimeFormat('sv-SE', {
    timeZone: props.timezone,
    year: 'numeric',
    month: '2-digit',
    day: '2-digit',
  })
  const weekday = new Intl.DateTimeFormat(undefined, { timeZone: props.timezone, weekday: 'short' })
  for (let i = 0; i < 7; i++) {
    const noon = startMs + (i + 0.5) * 86400000
    const date = format.format(noon),
      seconds = byDay.get(date) || 0
    result.push({ date, seconds, width: (100 * seconds) / max, label: weekday.format(noon) })
  }
  return result
})
const work = computed(() => props.report.totals?.Work || 0)
const secondary = computed(() =>
  [
    ['Leisure', props.report.totals?.Leisure || 0],
    ['Other', props.report.totals?.Other || 0],
    ['Unclassified', props.report.totals?.UNKNOWN || 0],
  ].filter(([name, s]) => s || name === 'Leisure'),
)
const rows = computed(() => (props.report.projects || []).filter((p) => p.seconds > 0))
const selected = computed(() => props.report.projects?.find((p) => p.key === props.projectKey))
const sessions = computed(() => props.report.sessions || [])
const limit = ref(30)
watch(
  () => [props.projectKey, props.report.startMs],
  () => {
    limit.value = 30
  },
)
const clock = computed(
  () => new Intl.DateTimeFormat(undefined, { timeZone: props.timezone, hour: '2-digit', minute: '2-digit' }),
)
const groups = computed(() => {
  const format = new Intl.DateTimeFormat(undefined, { timeZone: props.timezone, dateStyle: 'full' })
  const result = []
  for (const session of sessions.value.slice(-limit.value).reverse()) {
    const day = format.format(session.startMs)
    if (result.at(-1)?.day !== day) result.push({ day, sessions: [] })
    result.at(-1).sessions.push(session)
  }
  return result
})
</script>
<style scoped>
.summary {
  max-width: 62rem;
  margin-inline: auto;
  padding: clamp(16px, 4cqw, 38px);
  color: var(--color-ink);
}
.summary-head {
  display: flex;
  flex-wrap: wrap;
  align-items: end;
  justify-content: space-between;
  gap: 16px;
  padding-bottom: 18px;
}
h2 {
  font-size: 17px;
  font-weight: 600;
}
.work-total {
  font-size: clamp(25px, 4cqw, 36px);
  font-weight: 600;
  font-variant-numeric: tabular-nums;
  letter-spacing: -0.035em;
}
.week {
  display: grid;
  grid-template-columns: repeat(7, minmax(0, 1fr));
  gap: 8px;
  margin: 4px 0 25px;
}
.weekday {
  min-width: 0;
  text-align: left;
  display: grid;
  gap: 3px;
  font-size: 11px;
  color: var(--color-ink-3);
}
.weekday strong {
  font-variant-numeric: tabular-nums;
  color: var(--color-ink-2);
  font-weight: 500;
}
.daily-plot {
  display: block;
  height: 3px;
  background: var(--color-chrome-high);
}
.daily-plot i {
  display: block;
  height: 100%;
  background: var(--color-ink-3);
}
.work-total span {
  font-size: 13px;
  font-weight: 400;
  letter-spacing: normal;
  color: var(--color-ink-3);
}
.other-totals {
  display: flex;
  gap: 18px;
  font-size: 12px;
}
dt {
  color: var(--color-ink-3);
}
dd,
.time {
  font-variant-numeric: tabular-nums;
}
.project-row,
.session {
  width: 100%;
  display: grid;
  grid-template-columns: minmax(0, 1.3fr) minmax(30px, 1fr) minmax(58px, auto) 14px;
  align-items: center;
  gap: 14px;
  min-height: 44px;
  border-top: 1px solid var(--color-rule-light);
  font-size: 13px;
  text-align: left;
}
.project-name {
  overflow-wrap: anywhere;
  font-weight: 550;
}
.time {
  text-align: right;
}
.bar {
  height: 4px;
  background: var(--color-chrome-high);
}
.bar i {
  height: 100%;
  display: block;
  background: var(--color-ink-3);
}
.project-row:hover,
.session:hover {
  background: var(--color-chrome-mid);
}
button:focus-visible {
  outline: 1px solid var(--color-accent);
  outline-offset: -1px;
}
.day h3 {
  font-size: 12px;
  font-weight: 600;
  padding-block: 10px;
}
.session {
  grid-template-columns: 1fr auto 14px;
  min-height: 32px;
}
.back {
  display: flex;
  align-items: center;
  gap: 4px;
  color: var(--color-accent);
  font-size: 12px;
  margin-bottom: 12px;
}
.empty {
  color: var(--color-ink-3);
  font-size: 13px;
  padding-block: 18px;
}
</style>
