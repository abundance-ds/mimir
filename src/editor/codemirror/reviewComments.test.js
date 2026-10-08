import { afterEach, expect, it, vi } from 'vitest'
import { EditorView } from '@codemirror/view'
import { createUnifiedDiffView } from './merge.js'
import { reviewCommentMarkers, updateReviewComments } from './reviewComments.js'

let view
afterEach(() => view?.destroy())

it('reserves comment space for offscreen discussions and releases it when all are hidden', () => {
  const content = Array.from({ length: 1000 }, (_, i) => `Line ${i + 1}`).join('\n')
  const comment = { id: 'a', from: content.length - 9, to: content.length, status: 'active' }
  view = createUnifiedDiffView({
    parent: document.createElement('div'), originalContent: content, modifiedContent: content,
    extensions: reviewCommentMarkers([], vi.fn()),
  })
  expect(view.dom.classList.contains('cm-review-has-comments')).toBe(false)
  expect(view.dom.querySelector('.cm-lineNumbers')).toBeNull()
  view.dispatch({ effects: updateReviewComments.of([comment]) })
  expect(view.viewport.to).toBeLessThan(comment.from)
  expect(view.dom.querySelector('.cm-review-comment-marker')).toBeNull()
  expect(view.dom.classList.contains('cm-review-has-comments')).toBe(true)
  view.dispatch({ effects: updateReviewComments.of([]) })
  expect(view.dom.classList.contains('cm-review-has-comments')).toBe(false)
})

it('keeps comment actions available when line numbers are off', () => {
  const onOpen = vi.fn()
  view = createUnifiedDiffView({
    parent: document.createElement('div'), originalContent: 'Claim', modifiedContent: 'Claim changed',
    extensions: reviewCommentMarkers([{ id: 'a', from: 0, to: 5, status: 'active' }], onOpen),
  })
  expect(view.dom.querySelector('.cm-lineNumbers')).toBeNull()
  expect(view.dom.querySelector('.cm-changeGutter')).toBeTruthy()
  const button = view.dom.querySelector('.cm-review-comment-marker')
  expect(button.getAttribute('aria-label')).toBe('Open 1 discussion')
  button.click()
  expect(onOpen).toHaveBeenCalledWith('a')
})
