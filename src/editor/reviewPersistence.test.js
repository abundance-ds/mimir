import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { invoke } from '@tauri-apps/api/core'
import { createReviewSession, decideRemaining, moveReviewHistory, recordReview } from './reviewSession.js'
import { mutateReviewComment, reviewComments } from './reviewComments.js'

let persistence, records
const clone = value => JSON.parse(JSON.stringify(value))
beforeEach(async () => {
  vi.resetModules()
  window.__TAURI_INTERNALS__ = true
  persistence = await import('./reviewPersistence.js')
  records = new Map()
  invoke.mockReset().mockImplementation(async (command, args) => {
    if (command === 'document_review_read') return records.has(args.key) ? clone(records.get(args.key)) : null
    if (command === 'document_review_save') {
      const current = records.get(args.key)
      const revision = current?.revision || 0
      if (revision !== args.expectedRevision) throw new Error('The review changed in another window.')
      if (current && !current.session.completed && current.session.id !== args.session.id) {
        throw new Error('This document has a saved review. Open it before starting another review.')
      }
      records.set(args.key, { revision: revision + 1, session: clone(args.session) })
      return revision + 1
    }
    throw new Error(command)
  })
})
afterEach(() => { delete window.__TAURI_INTERNALS__; vi.useRealTimers() })

const review = () => Object.assign(createReviewSession('Original.', 'Proposed.'), { key: '/X/note.md' })

describe('durable review state', () => {
  it('restores compact typing history and migrates old saved snapshots', async () => {
    const session = review()
    session.version = 1
    delete session.textChunks
    session.result = 'Proposed. edited'
    session.past = [{ base: session.base, result: 'Proposed.', pending: 1, commentDecisions: {}, action: 'edit' }]
    records.set(session.key, { revision: 8, session: clone(session) })
    const loaded = await persistence.loadReview(session.key)
    expect(loaded.version).toBe(2)
    for (const char of ' word') recordReview(loaded, loaded.base, loaded.result + char, 'edit', { chunkCount: 1, userEvent: 'input.type' })
    expect(loaded.past).toHaveLength(2)
    await persistence.persistReview(loaded)
    expect(records.get(session.key).revision).toBe(9)
    vi.resetModules()
    const restored = await (await import('./reviewPersistence.js')).loadReview(session.key)
    moveReviewHistory(restored, 'undo')
    expect(restored.result).toBe('Proposed. edited')
    moveReviewHistory(restored, 'undo')
    expect(restored.result).toBe('Proposed.')
    moveReviewHistory(restored, 'redo')
    moveReviewHistory(restored, 'redo')
    expect(restored.result).toBe('Proposed. edited word')
  })

  it('saves inline refinements under the same identity and restores the latest result', async () => {
    const { ref } = await import('vue')
    const { createPinia, setActivePinia } = await import('pinia')
    const { useDiffStore } = await import('../stores/diff.js')
    const { useDiffReview } = await import('./composables/useDiffReview.js')
    setActivePinia(createPinia())
    const diff = useDiffStore()
    const currentFile = ref({ id: 1, path: '/X/inline.md', content: 'Original.' })
    const flow = useDiffReview({ diffStore: diff, currentFile, flushEditorContent() {} })
    const options = { review: { type: 'inline-ai' } }
    flow.activateDiffForCurrentFile('Original.', 'First suggestion.', options)
    await persistence.flushReviews()
    const id = diff.currentReview.id
    const comment = await diff.comment(diff.currentReview, 'add', { anchor_text: 'First suggestion.', text: 'Keep this' })
    diff.currentReview.commentUI.drafts[comment.comment_id] = 'Unsent reply'
    diff.deactivate()
    flow.activateDiffForCurrentFile('Original.', 'Second suggestion.', options)
    await persistence.flushReviews()

    expect(records.get(currentFile.value.path).session).toMatchObject({ id, result: 'Second suggestion.' })
    vi.resetModules()
    const restored = await (await import('./reviewPersistence.js')).loadReview(currentFile.value.path)
    expect(restored).toMatchObject({ id, original: 'Original.', result: 'Second suggestion.' })
    expect(restored.commentUI.drafts[comment.comment_id]).toBe('Unsent reply')
    expect(reviewComments(restored)[0].text).toBe('Keep this')
    moveReviewHistory(restored, 'undo')
    expect(restored.result).toBe('First suggestion.')
  })

  it('serializes rapid saves and restores decisions, replies, and drafts after restart', async () => {
    const session = review()
    const first = persistence.persistReview(session)
    const comment = mutateReviewComment(session, 'add', { anchor_text: 'Proposed.', text: 'Question' })
    const second = persistence.persistReview(session)
    mutateReviewComment(session, 'reply', { comment_id: comment.comment_id, text: 'Answer' })
    decideRemaining(session, 'reject')
    session.commentUI.drafts[comment.comment_id] = 'Unsent draft'
    persistence.scheduleReviewSave(session)
    await persistence.flushReviews()
    await Promise.all([first, second])
    vi.resetModules()
    const restored = await (await import('./reviewPersistence.js')).loadReview(session.key)
    expect(restored.pending).toBe(0)
    expect(restored.commentUI.drafts[comment.comment_id]).toBe('Unsent draft')
    expect(reviewComments(restored)[0]).toMatchObject({ detached: 'rejected', replies: [{ text: 'Answer' }] })
    expect(records.get(session.key).revision).toBe(3)
  })

  it('keeps changes in memory after a failed write and allows an explicit retry', async () => {
    const session = review()
    await persistence.persistReview(session)
    mutateReviewComment(session, 'add', { anchor_text: 'Proposed.', text: 'Keep this' })
    invoke.mockRejectedValueOnce(new Error('Disk full'))
    await expect(persistence.persistReview(session)).rejects.toThrow('Disk full')
    expect(session.saveError).toBe('Disk full')
    expect(session.comments).toHaveLength(1)
    await persistence.persistReview(session)
    expect(session.saveError).toBe('')
    expect(records.get(session.key).session.comments).toHaveLength(1)
  })

  it('refuses a stale writer without overwriting the newer record', async () => {
    const session = review()
    await persistence.persistReview(session)
    records.get(session.key).revision++
    records.get(session.key).session.result = 'Other window'
    await expect(persistence.persistReview(session)).rejects.toThrow('another window')
    expect(records.get(session.key).session.result).toBe('Other window')
    expect(session.result).toBe('Proposed.')
  })

  it('moves a review with its file and prevents the old path from restoring it', async () => {
    const session = review()
    await persistence.persistReview(session)
    await persistence.moveReview(session, '/X/renamed.md')
    expect((await persistence.loadReview('/X/note.md')).completed).toBe(true)
    expect((await persistence.loadReview('/X/renamed.md')).id).toBe(session.id)
    expect((await persistence.loadReview('/Y/note.md'))).toBeNull()
  })

  it('serializes two quick renames without leaving a live review at an old path', async () => {
    const session = review()
    await persistence.persistReview(session)
    await Promise.all([persistence.moveReview(session, '/X/second.md'), persistence.moveReview(session, '/X/third.md')])
    await persistence.flushReviews()
    expect(session.key).toBe('/X/third.md')
    expect(records.get('/X/note.md').session.completed).toBe(true)
    expect(records.get('/X/second.md').session.completed).toBe(true)
    expect(records.get('/X/third.md').session.completed).not.toBe(true)
    expect(records.get('/X/third.md').session.previousKey).toBeUndefined()
  })

  it('cleans up failed writes and moves so flushReviews never wedges permanently', async () => {
    const failing = review()
    const healthy = Object.assign(createReviewSession('A.', 'B.'), { key: '/X/other.md' })
    invoke.mockImplementationOnce(async () => null)
    invoke.mockRejectedValueOnce(new Error('Disk full'))
    await expect(persistence.persistReview(failing)).rejects.toThrow('Disk full')

    persistence.scheduleReviewSave(healthy)
    await expect(persistence.flushReviews()).resolves.toBeUndefined()
    expect(records.get('/X/other.md')?.session.id).toBe(healthy.id)

    invoke.mockRejectedValueOnce(new Error('Move failed'))
    await expect(persistence.moveReview(healthy, '/X/moved-fail.md')).rejects.toThrow('Move failed')
    await expect(persistence.flushReviews()).resolves.toBeUndefined()
  })
})
