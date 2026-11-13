import { Text } from '@codemirror/state'
import { Chunk } from '@codemirror/merge'
import { createReviewComments, pendingCommentChanges } from './reviewComments.js'
import { endReviewTyping, recordReviewHistory, replayReviewHistory, reviewHistoryState } from './reviewHistory.js'

const logicalText = value => String(value).replace(/\r\n?/g, '\n')
const text = value => Text.of(logicalText(value).split('\n'))

// The immutable source and proposal are separate from the comparison baseline.
// Accept advances the baseline; reject changes the result. Both must survive
// replacement of a CodeMirror view, and both belong to the same Undo step.
export function createReviewSession(original, proposed) {
  const lineEnding = proposed.match(/\r\n?|\n/)?.[0] || original.match(/\r\n?|\n/)?.[0] || '\n'
  const serialize = value => logicalText(value).replace(/\n/g, lineEnding)
  const comments = createReviewComments(original, proposed)
  const session = {
    version: 2, id: crypto.randomUUID(), original, proposed, lineEnding,
    ...comments,
    documentContent: original,
    base: serialize(comments.references.original), result: serialize(comments.references.proposed),
    past: [], future: [], revision: 0, pending: 0,
    position: null, currentChunk: 0,
  }
  session.textChunks = reviewChunks(session).length
  session.pending = session.textChunks + pendingCommentChanges(session)
  return session
}

export function reviewChunks(session) {
  return Chunk.build(text(session.base), text(session.result), { scanLimit: 5000 })
}

function updatePending(session, textChunks = session.textChunks) {
  session.textChunks = textChunks ?? reviewChunks(session).length
  session.pending = session.textChunks + pendingCommentChanges(session)
  session.currentChunk = Math.min(session.currentChunk, Math.max(0, session.pending - 1))
}

export function recordReview(session, base, result, action = 'edit', update = {}) {
  if (base === session.base && result === session.result) return false
  const before = reviewHistoryState(session)
  session.base = base
  session.result = result
  // The visible merge view has already updated its chunks for this edit.
  // Only callers without that view need a full comparison.
  updatePending(session, update.chunkCount ?? reviewChunks(session).length)
  recordReviewHistory(session, before, action, update)
  return true
}

export function decideRemaining(session, action) {
  endReviewTyping(session)
  const before = reviewHistoryState(session)
  let commentsChanged = false
  for (const [id, value] of Object.entries(session.commentDecisions || {})) {
    if (value !== 'pending') continue
    session.commentDecisions[id] = action === 'accept' ? 'accepted' : 'rejected'
    commentsChanged = true
  }
  const changed = session.base !== session.result
  if (action === 'accept') session.base = session.result
  else session.result = session.base
  updatePending(session, 0)
  if (changed || commentsChanged) {
    recordReviewHistory(session, before, `${action} remaining`)
    session.revision++
  }
  return changed || commentsChanged
}

export function decideCommentChange(session, id, decision) {
  if (!Object.hasOwn(session.commentDecisions || {}, id) || !['accepted', 'rejected'].includes(decision)) return false
  const before = reviewHistoryState(session)
  session.commentDecisions[id] = decision
  updatePending(session)
  recordReviewHistory(session, before, 'comment change')
  session.revision++
  return true
}

export function moveReviewHistory(session, direction) {
  if (!replayReviewHistory(session, direction)) return false
  updatePending(session)
  session.revision++
  return true
}

export function reviewStatus(session) {
  if (session.pending) return 'pending'
  return logicalText(session.result) === (session.references?.original ?? logicalText(session.original))
    && !Object.values(session.commentDecisions || {}).includes('accepted') ? 'rejected' : 'accepted'
}
