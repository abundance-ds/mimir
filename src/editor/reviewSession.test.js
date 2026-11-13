import { describe, expect, it, vi, afterEach } from 'vitest'
import { Chunk } from '@codemirror/merge'
import { createReviewSession, recordReview, moveReviewHistory, decideRemaining, decideCommentChange } from './reviewSession.js'
import { endReviewTyping, upgradeReviewHistory } from './reviewHistory.js'
import { mutateReviewComment, reviewComments } from './reviewComments.js'

afterEach(() => vi.restoreAllMocks())
const type = (session, result, userEvent = 'input.type') => recordReview(session, session.base, result, 'edit', { chunkCount: 1, userEvent })

describe('review history', () => {
  it('uses the current view count and stores edits, not full document snapshots', () => {
    const text = 'Shared paragraph.\r\n'.repeat(2000)
    const session = createReviewSession(text + 'Before', text + 'After')
    const build = vi.spyOn(Chunk, 'build')
    for (let i = 0; i < 250; i++) type(session, session.result + 'x')
    expect(build).not.toHaveBeenCalled()
    expect(session.pending).toBe(1)
    expect(session.past).toHaveLength(1)
    expect(JSON.stringify(session.past).length).toBeLessThan(1000)
    const restored = JSON.parse(JSON.stringify(session))
    moveReviewHistory(restored, 'undo')
    expect(restored.result).toBe(text + 'After')
    moveReviewHistory(restored, 'redo')
    expect(restored.result).toBe(session.result)
    expect(build).not.toHaveBeenCalled()
  })

  it('separates pauses, selection moves, paste, and decisions from continuous typing', () => {
    const now = vi.spyOn(Date, 'now').mockReturnValue(1000)
    const session = createReviewSession('Old', 'New')
    type(session, 'New a')
    type(session, 'New ab')
    now.mockReturnValue(1600)
    type(session, 'New abc')
    endReviewTyping(session)
    type(session, 'New abcd')
    type(session, 'New abcd pasted', 'input.paste')
    decideRemaining(session, 'accept')
    expect(session.past).toHaveLength(5)
    moveReviewHistory(session, 'undo')
    expect(session).toMatchObject({ base: 'Old', result: 'New abcd pasted', pending: 1 })
    moveReviewHistory(session, 'undo')
    expect(session.result).toBe('New abcd')
    moveReviewHistory(session, 'undo')
    expect(session.result).toBe('New abc')
    moveReviewHistory(session, 'undo')
    expect(session.result).toBe('New ab')
    moveReviewHistory(session, 'undo')
    expect(session.result).toBe('New')
    for (let i = 0; i < 5; i++) moveReviewHistory(session, 'redo')
    expect(session).toMatchObject({ base: 'New abcd pasted', result: 'New abcd pasted', pending: 0 })
  })

  it.each(['delete.backward', 'delete.forward'])('groups adjacent %s edits and preserves exact Unicode and line endings', event => {
    const session = createReviewSession('Original', 'ab😀\r\ncd')
    if (event === 'delete.backward') {
      type(session, 'ab😀\r\nc', event)
      type(session, 'ab😀\r\n', event)
      type(session, 'ab😀', event)
      type(session, 'ab', event)
    } else {
      type(session, 'b😀\r\ncd', event)
      type(session, '😀\r\ncd', event)
      type(session, '\r\ncd', event)
      type(session, 'cd', event)
    }
    expect(session.past).toHaveLength(1)
    const result = session.result
    moveReviewHistory(session, 'undo')
    expect(session.result).toBe('ab😀\r\ncd')
    moveReviewHistory(session, 'redo')
    expect(session.result).toBe(result)
  })

  it('keeps replies through text and comment decision Undo and excludes deleted comments from the count', () => {
    const session = createReviewSession('Old passage', '<comment id="a" text="Proposal question">New passage</comment>')
    recordReview(session, session.base, 'New passage!', 'edit', { chunkCount: 1 })
    decideCommentChange(session, 'a', 'accepted')
    mutateReviewComment(session, 'reply', { comment_id: 'a', text: 'Keep the reply' })
    moveReviewHistory(session, 'undo')
    expect(session.pending).toBe(2)
    moveReviewHistory(session, 'undo')
    expect(session.result).toBe('New passage')
    expect(reviewComments(session)[0].replies[0].text).toBe('Keep the reply')
    mutateReviewComment(session, 'delete', { comment_id: 'a' })
    moveReviewHistory(session, 'redo')
    expect(session.pending).toBe(1)
  })

  it('starts a new Undo step and clears Redo when typing after Undo', () => {
    const session = createReviewSession('Old', 'New')
    type(session, 'New first')
    endReviewTyping(session)
    type(session, 'New first second')
    moveReviewHistory(session, 'undo')
    type(session, 'New first other')
    type(session, 'New first other!')
    expect(session.future).toEqual([])
    expect(session.past).toHaveLength(2)
    moveReviewHistory(session, 'undo')
    expect(session.result).toBe('New first')
    moveReviewHistory(session, 'undo')
    expect(session.result).toBe('New')
  })

  it('converts old past and future stacks without diffing each saved state', () => {
    const session = createReviewSession('Old', 'New')
    session.version = 1
    delete session.textChunks
    session.result = 'New a'
    session.past = [{ base: 'Old', result: 'New', pending: 1, commentDecisions: {}, action: 'edit' }]
    session.future = [
      { base: 'New ab', result: 'New ab', pending: 0, commentDecisions: {}, action: 'accept' },
      { base: 'Old', result: 'New ab', pending: 1, commentDecisions: {}, action: 'edit' },
    ]
    const build = vi.spyOn(Chunk, 'build')
    upgradeReviewHistory(session)
    expect(build).not.toHaveBeenCalled()
    expect(session.version).toBe(2)
    moveReviewHistory(session, 'redo')
    expect(session).toMatchObject({ base: 'Old', result: 'New ab', pending: 1 })
    moveReviewHistory(session, 'redo')
    expect(session).toMatchObject({ base: 'New ab', result: 'New ab', pending: 0 })
    for (let i = 0; i < 3; i++) moveReviewHistory(session, 'undo')
    expect(session).toMatchObject({ base: 'Old', result: 'New', pending: 1 })
  })
})
