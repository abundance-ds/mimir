import { toRaw } from 'vue'
import { pendingCommentChanges } from './reviewComments.js'

const typing = new WeakMap()
const typingDelay = 500

// Exact stored-string offsets retain CRLF and do not run a diff search. A
// decision can replace a large range; ordinary typing stores only its edit.
function replacement(before, after) {
  if (before === after) return null
  let from = 0
  while (from < before.length && from < after.length && before[from] === after[from]) from++
  let endA = before.length, endB = after.length
  while (endA > from && endB > from && before[endA - 1] === after[endB - 1]) { endA--; endB-- }
  return { from, removed: before.slice(from, endA), inserted: after.slice(from, endB) }
}

export function reviewHistoryState(session) {
  return { base: session.base, result: session.result, textChunks: session.textChunks ?? null,
    commentDecisions: { ...session.commentDecisions } }
}

function entry(before, after, action) {
  return { action, baseChange: replacement(before.base, after.base), resultChange: replacement(before.result, after.result),
    before: { textChunks: before.textChunks ?? null, commentDecisions: { ...before.commentDecisions } },
    after: { textChunks: after.textChunks ?? null, commentDecisions: { ...after.commentDecisions } } }
}

export function endReviewTyping(session) {
  if (session) typing.delete(toRaw(session))
}

function joinTyping(previous, next, event) {
  if (!previous || !next) return null
  if (event === 'input.type' && !next.removed && next.from === previous.from + previous.inserted.length) {
    return { ...previous, inserted: previous.inserted + next.inserted }
  }
  if (previous.inserted || next.inserted) return null
  if (event === 'delete.backward' && next.from + next.removed.length === previous.from) {
    return { from: next.from, removed: next.removed + previous.removed, inserted: '' }
  }
  if (event === 'delete.forward' && next.from === previous.from) {
    return { ...previous, removed: previous.removed + next.removed }
  }
  return null
}

export function recordReviewHistory(session, before, action, { userEvent, join = true } = {}) {
  const next = entry(before, session, action)
  const key = toRaw(session)
  const last = session.past.at(-1)
  const group = typing.get(key)
  const time = Date.now()
  const event = userEvent?.startsWith('input.type') ? 'input.type' : userEvent
  const canGroup = action === 'edit' && !next.baseChange
    && ['input.type', 'delete.backward', 'delete.forward'].includes(event)
  const combined = canGroup && join && !session.future.length && group?.event === event
    && time - group.time < typingDelay && last?.action === 'edit' && !last.baseChange
    ? joinTyping(last.resultChange, next.resultChange, event) : null
  if (combined) session.past[session.past.length - 1] = { ...last, resultChange: combined, after: next.after }
  else session.past.push(next)
  session.future = []
  if (canGroup) typing.set(key, { event, time })
  else typing.delete(key)
}

function apply(value, change, forward) {
  if (!change) return value
  const removed = forward ? change.removed : change.inserted
  const inserted = forward ? change.inserted : change.removed
  return value.slice(0, change.from) + inserted + value.slice(change.from + removed.length)
}

export function replayReviewHistory(session, direction) {
  endReviewTyping(session)
  const forward = direction === 'redo'
  const from = forward ? session.future : session.past
  const to = forward ? session.past : session.future
  const change = from.pop()
  if (!change) return false
  const state = forward ? change.after : change.before
  session.base = apply(session.base, change.baseChange, forward)
  session.result = apply(session.result, change.resultChange, forward)
  session.textChunks = state.textChunks
  session.commentDecisions = { ...state.commentDecisions }
  to.push(change)
  return true
}

// Convert both stacks without re-diffing every saved document. Legacy entries
// have no separate text count; calculate that only when a state is restored.
export function upgradeReviewHistory(session) {
  if (session.version !== 1) return session
  session.textChunks = Math.max(0, session.pending - pendingCommentChanges(session))
  for (const stack of ['past', 'future']) {
    let current = reviewHistoryState(session)
    const history = session[stack] || []
    const converted = new Array(history.length)
    for (let i = history.length - 1; i >= 0; i--) {
      const saved = history[i]
      converted[i] = stack === 'past' ? entry(saved, current, saved.action) : entry(current, saved, saved.action)
      current = saved
    }
    session[stack] = converted
  }
  session.version = 2
  return session
}
