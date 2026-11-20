import { describe, it, expect, vi, beforeEach } from 'vitest'
import { ref } from 'vue'
import { createPinia, setActivePinia } from 'pinia'
import { invoke } from '@tauri-apps/api/core'
import { useDiffStore } from '../../stores/diff.js'
import { proposalIdsFromReviewMeta, useDiffReview } from './useDiffReview.js'
import { mutateReviewComment, reviewComments } from '../reviewComments.js'
import { parseCommentTags, stripCommentTags } from '../../services/comments/parser.js'

function makeReviewHarness() {
  const diffStore = useDiffStore()
  const currentFile = ref({
    id: 7,
    path: '/doc.md',
    content: 'old text',
    reviews: [{ proposalId: 'p1' }],
  })
  const fileManager = {
    openFiles: [currentFile.value],
    writeClosedDocument: operation => operation(),
    updateContent: vi.fn((content, file) => { file.content = content; file.dirty = true }),
    setFileReviews: vi.fn((file, reviews) => { file.reviews = reviews }),
    clearFileReviews: vi.fn((file) => { if (file) file.reviews = null }),
  }
  const review = useDiffReview({
    diffStore,
    fileManager,
    currentFile,
    reviewTabActive: ref(false),
    inlineAIState: ref(null),
    restoreConfirmMeta: ref(null),
    diffViewRef: ref(null),
    batchDiffViewRef: ref(null),
    scheduleContentSync: vi.fn(),
    flushEditorContent: vi.fn(),
  })
  return { diffStore, currentFile, fileManager, review }
}

async function finishReview(review, diff, action = 'accept') {
  if (!diff.decision) {
    const staged = await (action === 'accept' ? review.onDiffAcceptAll() : review.onDiffRejectAll())
    if (!staged.ok) return staged
  }
  return review.onDiffFinish()
}

describe('useDiffReview proposal responses', () => {
  beforeEach(() => {
    setActivePinia(createPinia())
    invoke.mockReset()
    invoke.mockResolvedValue(undefined)
  })

  it('keeps new discussions and newer prose when a stale proposal is rejected', async () => {
    const { diffStore, currentFile, review } = makeReviewHarness()
    diffStore.activate({ original: 'old text', modified: 'new claim', path: '/doc.md', review: { id: 'p1' } })
    mutateReviewComment(diffStore.currentReview, 'add', { anchor_text: 'new claim', text: 'Keep this discussion' })
    currentFile.value.content = 'A newer draft.'
    expect(await finishReview(review, diffStore, 'reject')).toEqual({ ok: true })
    expect(stripCommentTags(currentFile.value.content)).toBe('A newer draft.')
    expect(parseCommentTags(currentFile.value.content).comments[0]).toMatchObject({ text: 'Keep this discussion', quote: 'new claim', detached: 'rejected' })
  })

  it('discards a stale review after all changes were accepted, keeping the newer draft', async () => {
    const { diffStore, currentFile, fileManager, review } = makeReviewHarness()
    diffStore.activate({ original: 'old text', modified: 'new claim', path: '/doc.md', review: { id: 'p1' } })
    const session = diffStore.currentReview
    currentFile.value.reviewSession = session
    currentFile.value.content = 'A newer draft.'
    expect((await finishReview(review, diffStore)).ok).toBe(false)
    expect(diffStore.canFinish).toBe(true)
    expect(await review.onDiffRejectAll()).toEqual({ ok: true })
    expect(currentFile.value.content).toBe('A newer draft.')
    expect(fileManager.updateContent).not.toHaveBeenCalled()
    expect(session.completed).toBe(true)
    expect(currentFile.value.reviewSession).toBeNull()
    expect(diffStore.active).toBe(false)
    expect(invoke).toHaveBeenCalledWith('proposal_respond', {
      result: expect.objectContaining({ id: 'p1', status: 'rejected' }),
    })
  })

  it('completes another file while the previous file waits for its status receipt', async () => {
    const { diffStore, currentFile, fileManager, review } = makeReviewHarness()
    const first = currentFile.value
    let release
    invoke.mockImplementation(async (command, input) => {
      if (command === 'proposal_respond' && input.result.id === 'p1') await new Promise(resolve => { release = resolve })
    })
    diffStore.activate({ original: 'old text', modified: 'first result', path: first.path, review: { id: 'p1' } })
    const finishing = finishReview(review, diffStore)
    await vi.waitFor(() => expect(release).toBeTypeOf('function'))
    currentFile.value = { id: 8, path: '/second.md', content: 'second original', reviews: [{ proposalId: 'p2' }] }
    fileManager.openFiles.push(currentFile.value)
    diffStore.activate({ original: 'second original', modified: 'second result', path: currentFile.value.path, review: { id: 'p2' } })
    expect(await finishReview(review, diffStore)).toEqual({ ok: true })
    expect(currentFile.value.content).toBe('second result')
    release()
    expect(await finishing).toEqual({ ok: true })
    expect(first.content).toBe('first result')
    expect(diffStore.active).toBe(false)
  })

  it('preserves a discussion when rejecting a batch file whose prose changed', async () => {
    const { diffStore, currentFile, review } = makeReviewHarness()
    diffStore.activateBatch({ fileList: [{ path: '/doc.md', original: 'old text', modified: 'new claim', proposalId: 'p1' }] })
    mutateReviewComment(diffStore.files[0].review, 'add', { anchor_text: 'new claim', text: 'Keep this discussion' })
    currentFile.value.content = 'A newer draft.'
    diffStore.decideRemainingChanges('reject')
    expect(await review.onDiffFinish()).toEqual({ ok: true })
    expect(stripCommentTags(currentFile.value.content)).toBe('A newer draft.')
    expect(parseCommentTags(currentFile.value.content).comments[0].quote).toBe('new claim')
  })

  it('preserves Scratchpad history when completing a closed-file review', async () => {
    const { diffStore, review } = makeReviewHarness()
    diffStore.activateBatch({ fileList: [{ path: '/project/.mimir/scratchpad.md', original: 'Old', modified: 'New', proposalId: 'p-pad' }] })
    diffStore.decideRemainingChanges('accept')
    invoke.mockImplementation(async command => {
      if (command === 'read_text_file') return { content: 'Old' }
      if (command === 'scratchpad_resolve') return '/project/.mimir/scratchpad.md'
    })
    expect(await review.onDiffFinish()).toEqual({ ok: true })
    expect(invoke).toHaveBeenCalledWith('scratchpad_save', { path: '/project/.mimir/scratchpad.md', content: 'New', expected: 'Old' })
    expect(invoke).not.toHaveBeenCalledWith('document_file_write', expect.anything())
  })

  it.each(['accept', 'reject'])('keeps newer edits while a single-file %s response is pending', async action => {
    const { diffStore, currentFile, fileManager, review } = makeReviewHarness()
    diffStore.activate({ original: 'old text', modified: 'proposal text', path: '/doc.md', review: { id: 'p1' } })
    let finish
    invoke.mockImplementation(() => new Promise(resolve => { finish = resolve }))
    const deciding = finishReview(review, diffStore, action)
    await vi.waitFor(() => expect(finish).toBeTypeOf('function'))
    expect(currentFile.value.content).toBe(action === 'accept' ? 'proposal text' : 'old text')
    fileManager.updateContent('Newer user edit', currentFile.value)
    finish()
    await expect(deciding).resolves.toEqual({ ok: true })
    expect(currentFile.value.content).toBe('Newer user edit')
    expect(currentFile.value.reviewPending).toBe(false)
  })

  it('retries only failed status reports without reapplying text or clearing another review', async () => {
    const { diffStore, currentFile, fileManager, review } = makeReviewHarness()
    diffStore.activate({ original: 'old text', modified: 'proposal text', path: '/doc.md', review: { ids: ['p1', 'p2'] } })
    invoke.mockImplementation(async (_command, { result }) => { if (result.id === 'p2') throw new Error('offline') })
    await expect(finishReview(review, diffStore)).resolves.toMatchObject({ ok: false })
    expect(currentFile.value.content).toBe('proposal text')
    fileManager.updateContent('Newer edit', currentFile.value)
    currentFile.value.reviews.push({ proposalId: 'p3' })
    invoke.mockClear().mockResolvedValue(undefined)
    await expect(finishReview(review, diffStore)).resolves.toEqual({ ok: true })
    expect(invoke).toHaveBeenCalledTimes(1)
    expect(invoke).toHaveBeenCalledWith('proposal_respond', { result: expect.objectContaining({ id: 'p2', status: 'applied' }) })
    expect(currentFile.value).toMatchObject({ content: 'Newer edit', reviews: [{ proposalId: 'p3' }] })
  })

  it('does not apply a stale review or report it as applied', async () => {
    const { diffStore, currentFile, review } = makeReviewHarness()
    diffStore.activate({ original: 'old text', modified: 'proposal text', path: '/doc.md', review: { id: 'p1' } })
    currentFile.value.content = 'Edited before accept'
    expect(await finishReview(review, diffStore)).toMatchObject({ ok: false, error: expect.stringContaining('document changed') })
    expect(currentFile.value.content).toBe('Edited before accept')
    expect(invoke).not.toHaveBeenCalled()
  })

  it('coalesces repeated decisions and leaves a new review open after an old receipt', async () => {
    const { diffStore, currentFile, review } = makeReviewHarness()
    diffStore.activate({ original: 'old text', modified: 'proposal text', path: '/doc.md', review: { id: 'p1' } })
    let finish
    invoke.mockImplementation(() => new Promise(resolve => { finish = resolve }))
    const first = finishReview(review, diffStore)
    const repeated = finishReview(review, diffStore)
    await vi.waitFor(() => expect(finish).toBeTypeOf('function'))
    diffStore.activate({ original: 'another', modified: 'new proposal', path: '/other.md', review: { id: 'p2' } })
    finish()
    await Promise.all([first, repeated])
    expect(invoke).toHaveBeenCalledTimes(1)
    expect(diffStore).toMatchObject({ active: true, filePath: '/other.md', modifiedContent: 'new proposal' })
    expect(currentFile.value.content).toBe('proposal text')
  })

  it('normalizes single-id and multi-id review metadata', () => {
    expect(proposalIdsFromReviewMeta({ id: 'p1' })).toEqual(['p1'])
    expect(proposalIdsFromReviewMeta({ ids: ['p1', '', 'p2'] })).toEqual(['p1', 'p2'])
    expect(proposalIdsFromReviewMeta(null)).toEqual([])
  })

  it('reports rejection when the focused batch result equals its original text', async () => {
    const { diffStore, currentFile, fileManager, review } = makeReviewHarness()
    diffStore.activateBatch({ fileList: [{ path: '/doc.md', original: 'old text', modified: 'proposed', proposalId: 'p1' }] })
    diffStore.focusBatchFile('/doc.md')
    diffStore.recordReviewChange(diffStore.currentReview, 'old text', 'old text', 'reject')
    await review.onDiffFinish()
    expect(fileManager.updateContent).not.toHaveBeenCalled()
    expect(currentFile.value.content).toBe('old text')
    expect(invoke).toHaveBeenCalledWith('proposal_respond', { result: expect.objectContaining({ id: 'p1', status: 'rejected' }) })
  })

  it('binds a new single-file review to the active tab id', () => {
    const { diffStore, review } = makeReviewHarness()

    review.activateDiffForCurrentFile('old text', 'new text')

    expect(diffStore.fileId).toBe(7)
    expect(diffStore.filePath).toBe('/doc.md')
  })

  it('refines inline prose within the review, retaining decisions, discussions, and Undo', () => {
    const { diffStore, currentFile, review } = makeReviewHarness()
    const original = 'Original heading\nold text'
    const proposed = 'Accepted heading\nFirst suggestion'
    currentFile.value.content = original
    const options = { review: { type: 'inline-ai' } }
    review.activateDiffForCurrentFile(original, proposed, options)
    const session = diffStore.currentReview
    const comment = mutateReviewComment(session, 'add', { anchor_text: 'First suggestion', text: 'Keep this discussion' })
    session.commentUI.drafts[comment.comment_id] = 'Unsent reply'
    diffStore.recordReviewChange(session, 'Accepted heading\nold text', 'Accepted heading\nManual wording', 'edit')
    diffStore.deactivate()

    review.activateDiffForCurrentFile(original, 'Accepted heading\nSecond suggestion', options)

    expect(diffStore.currentReview).toBe(session)
    expect(currentFile.value.reviewSession).toBe(session)
    expect(session).toMatchObject({ original, proposed, base: 'Accepted heading\nold text', result: 'Accepted heading\nSecond suggestion' })
    expect(session.commentUI.drafts[comment.comment_id]).toBe('Unsent reply')
    expect(reviewComments(session)[0]).toMatchObject({ text: 'Keep this discussion', quote: 'First suggestion' })
    diffStore.undoReview()
    expect(session.result).toBe('Accepted heading\nManual wording')
    diffStore.undoReview()
    expect(session.result).toBe(proposed)
    diffStore.redoReview()
    diffStore.redoReview()
    expect(session.result).toBe('Accepted heading\nSecond suggestion')
    expect(currentFile.value.content).toBe(original)
  })

  it.each([
    [{ type: 'inline-ai' }, null],
    [{ id: 'external-proposal' }, { type: 'inline-ai' }],
    [{ type: 'inline-ai' }, { id: 'external-proposal' }],
  ])('reopens an existing review without treating it as refinement (%j, %j)', (existingMeta, incomingMeta) => {
    const { diffStore, review } = makeReviewHarness()
    review.activateDiffForCurrentFile('old text', 'First proposal', { review: existingMeta })
    const session = diffStore.currentReview
    diffStore.recordReviewChange(session, session.base, 'Manual wording', 'edit')
    diffStore.deactivate()
    review.activateDiffForCurrentFile('old text', 'Other proposal', { review: incomingMeta })
    expect(diffStore.currentReview).toBe(session)
    expect(session.result).toBe('Manual wording')
    expect(diffStore.canUndo).toBe(true)
  })

  it('refuses a single-file response while Graph Details is active', async () => {
    const { diffStore, currentFile, review } = makeReviewHarness()
    diffStore.activate({ original: 'old text', modified: 'new text', path: '/doc.md', review: { id: 'p1' } })
    currentFile.value.kind = 'graph'
    expect(() => review.activateDiffForCurrentFile('old text', 'new text')).toThrow('Open Source')
    await expect(finishReview(review, diffStore)).resolves.toMatchObject({ ok: false, error: expect.stringContaining('Open Source') })
    expect(currentFile.value.content).toBe('old text')
    expect(invoke).not.toHaveBeenCalled()
  })

  it('saves an unopened Graph batch source through its native revision gate', async () => {
    const { diffStore, review } = makeReviewHarness()
    diffStore.activateBatch({ fileList: [{ path: '/graph/item.md', original: 'old', modified: 'new', proposalId: 'p1' }] })
    diffStore.decideRemainingChanges('accept')
    invoke.mockImplementation(async command => command === 'graph_source'
      ? { content: 'old', sourceRevision: 'revision-1' }
      : undefined)

    await expect(review.onDiffFinish()).resolves.toEqual({ ok: true })
    expect(invoke).toHaveBeenCalledWith('graph_source_save', {
      request: { path: '/graph/item.md', content: 'new', expectedRevision: 'revision-1' },
    })
    expect(invoke).not.toHaveBeenCalledWith('document_file_write', expect.anything())
  })

  it('retains native Graph identity from review creation when the source is later unmounted', async () => {
    const { diffStore, review } = makeReviewHarness()
    invoke.mockImplementation(async command => command === 'graph_source'
      ? { content: 'old', sourceRevision: 'revision-1' }
      : undefined)
    await review.activateBatchDiff([{ path: '/graph/item.md', original: 'old', modified: 'new', proposalId: 'p1' }])
    expect(diffStore.files[0].graphSourceRevision).toBe('revision-1')
    invoke.mockReset().mockResolvedValue(null)
    diffStore.decideRemainingChanges('accept')

    await expect(review.onDiffFinish()).resolves.toMatchObject({ ok: false })
    expect(diffStore.files[0].error).toContain('unavailable')
    expect(invoke).not.toHaveBeenCalledWith('document_file_write', expect.anything())
    expect(invoke).not.toHaveBeenCalledWith('proposal_respond', expect.anything())
  })

  it('guards Graph close throughout a pending single review decision and buffer update', async () => {
    const { diffStore, currentFile, fileManager, review } = makeReviewHarness()
    const file = currentFile.value
    file.kind = 'text'
    file.graph = { sourceRevision: 'r1' }
    diffStore.activate({ original: 'old text', modified: 'new text', path: file.path, review: { id: 'p1' } })
    let finish
    invoke.mockImplementation(() => new Promise(resolve => { finish = resolve }))
    fileManager.updateContent.mockImplementation((content, target) => {
      target.content = content
      expect(target.reviewPending).toBe(true)
      target.dirty = true
    })
    const decision = finishReview(review, diffStore)
    await vi.waitFor(() => expect(finish).toBeTypeOf('function'))
    expect(file.reviewPending).toBe(true)
    finish()
    await expect(decision).resolves.toEqual({ ok: true })
    expect(file).toMatchObject({ content: 'new text', dirty: true, reviewPending: false })
  })

  it('releases the Graph close guard when reporting fails', async () => {
    const { diffStore, currentFile, review } = makeReviewHarness()
    currentFile.value.graph = { sourceRevision: 'r1' }
    diffStore.activate({ original: 'old text', modified: 'new text', path: '/doc.md', review: { id: 'p1' } })
    invoke.mockRejectedValue(new Error('Registry offline'))
    await expect(finishReview(review, diffStore)).resolves.toMatchObject({ ok: false })
    expect(currentFile.value.reviewPending).toBe(false)
    expect(currentFile.value.content).toBe('new text')
  })

  it('keeps a conflicting unopened Graph batch source pending without a generic write fallback', async () => {
    const { diffStore, review } = makeReviewHarness()
    diffStore.activateBatch({ fileList: [{ path: '/graph/item.md', original: 'old', modified: 'new', proposalId: 'p1' }] })
    diffStore.decideRemainingChanges('accept')
    invoke.mockImplementation(async command => {
      if (command === 'graph_source') return { content: 'old', sourceRevision: 'revision-1' }
      if (command === 'graph_source_save') throw new Error('Graph source changed on disk')
    })

    await expect(review.onDiffFinish()).resolves.toMatchObject({ ok: false })
    expect(diffStore.files[0]).toMatchObject({ status: 'pending', error: 'Graph source changed on disk' })
    expect(invoke).not.toHaveBeenCalledWith('document_file_write', expect.anything())
    expect(invoke).not.toHaveBeenCalledWith('proposal_respond', expect.anything())
  })

  it.each([
    { kind: 'graph', dirty: true, unavailable: false },
    { kind: 'text', dirty: false, unavailable: true },
  ])('protects an open Graph draft or unavailable source: %j', async state => {
    const { diffStore, fileManager, review } = makeReviewHarness()
    const target = { id: 8, path: '/graph/item.md', content: 'old', ...state, graph: { sourceRevision: 'old', unavailable: state.unavailable } }
    fileManager.openFiles.push(target)
    fileManager.save = vi.fn()
    fileManager.setGraphView = vi.fn()
    diffStore.activateBatch({ fileList: [{ path: target.path, original: 'old', modified: 'new', proposalId: 'p1' }] })
    diffStore.decideRemainingChanges('accept')

    await expect(review.onDiffFinish()).resolves.toMatchObject({ ok: false })
    expect(target.content).toBe('old')
    expect(fileManager.save).not.toHaveBeenCalled()
    expect(fileManager.setGraphView).not.toHaveBeenCalled()
    expect(invoke).not.toHaveBeenCalled()
  })

  it.each(['Graph', 'text'])('uses the open %s save queue and preserves edits made during its write', async kind => {
    const { diffStore, fileManager, review } = makeReviewHarness()
    const target = { id: 8, path: '/item.md', kind: 'text', content: 'old', dirty: false }
    if (kind === 'Graph') target.graph = { sourceRevision: 'old' }
    fileManager.openFiles.push(target)
    fileManager.updateContent.mockImplementation((content, file) => { file.content = content; file.dirty = true })
    fileManager.save = vi.fn(async file => {
      expect(file.content).toBe('new')
      file.content = 'edit during save'
      if (file.graph) file.graph.sourceRevision = 'new revision'
      return false
    })
    diffStore.activateBatch({ fileList: [{ path: target.path, original: 'old', modified: 'new', proposalId: 'p1' }] })
    diffStore.decideRemainingChanges('accept')

    await expect(review.onDiffFinish()).resolves.toEqual({ ok: true })
    expect(fileManager.save).toHaveBeenCalledWith(target)
    expect(target).toMatchObject({ content: 'edit during save', dirty: true })
    if (target.graph) expect(target.graph.sourceRevision).toBe('new revision')
    expect(invoke).not.toHaveBeenCalledWith('document_file_write', expect.anything())
  })

  it('does not resolve a single-file review against another active tab', async () => {
    const { diffStore, currentFile, fileManager, review } = makeReviewHarness()
    const target = currentFile.value
    diffStore.activate({
      original: 'old text',
      modified: 'new text',
      path: '/doc.md',
      fileId: target.id,
      review: { id: 'p1', sessionId: 's1', path: '/doc.md' },
    })
    currentFile.value = { id: 8, path: '/other.md', content: 'other text' }
    fileManager.openFiles.push(currentFile.value)

    const result = await finishReview(review, diffStore)

    expect(result).toEqual({
      ok: false,
      error: expect.stringContaining('another file'),
    })
    expect(target.content).toBe('old text')
    expect(currentFile.value.content).toBe('other text')
    expect(invoke).not.toHaveBeenCalled()
    expect(diffStore.active).toBe(true)
  })

  it('reports single editor accept back to the proposal lifecycle', async () => {
    const { diffStore, currentFile, fileManager, review } = makeReviewHarness()
    diffStore.activate({
      original: 'old text',
      modified: 'new text',
      path: '/doc.md',
      review: { id: 'p1', sessionId: 's1', path: '/doc.md' },
    })

    await finishReview(review, diffStore)

    expect(invoke).toHaveBeenCalledWith('proposal_respond', {
      result: {
        id: 'p1',
        sessionId: 's1',
        status: 'applied',
        detail: 'User accepted the change',
      },
    })
    expect(currentFile.value.content).toBe('new text')
    expect(fileManager.clearFileReviews).toHaveBeenCalledWith(currentFile.value)
  })

  it('reports CodeMirror chunk resolution for proposal diffs', async () => {
    const { diffStore, currentFile, review } = makeReviewHarness()
    diffStore.activate({
      original: 'old text',
      modified: 'new text',
      path: '/doc.md',
      review: { ids: ['p1', 'p2'], sessionId: 's1', path: '/doc.md' },
    })

    diffStore.recordReviewChange(diffStore.currentReview, 'new text', 'new text', 'accept')
    await review.onDiffFinish()

    expect(invoke).toHaveBeenCalledTimes(2)
    expect(invoke).toHaveBeenCalledWith('proposal_respond', {
      result: {
        id: 'p1',
        sessionId: 's1',
        status: 'applied',
        detail: 'User accepted the change',
      },
    })
    expect(invoke).toHaveBeenCalledWith('proposal_respond', {
      result: {
        id: 'p2',
        sessionId: 's1',
        status: 'applied',
        detail: 'User accepted the change',
      },
    })
    expect(currentFile.value.reviews).toBeNull()
  })

  it('applies the snapshotted content when the store deactivates during accept', async () => {
    const { diffStore, currentFile, review } = makeReviewHarness()
    diffStore.activate({
      original: 'old text',
      modified: 'new text',
      path: '/doc.md',
      review: { id: 'p1', sessionId: 's1', path: '/doc.md' },
    })
    // The proposals-changed broadcast follows proposal_respond and can clear
    // the diff store before the invoke promise resolves. The applied content
    // must come from the pre-await snapshot, never from the reset store.
    invoke.mockImplementation(async (command) => {
      if (command === 'proposal_respond') diffStore.deactivate()
      return undefined
    })

    const result = await finishReview(review, diffStore)

    expect(result).toEqual({ ok: true })
    expect(currentFile.value.content).toBe('new text')
  })

  it('keeps existing edits when the store deactivates during reject', async () => {
    const { diffStore, currentFile, review } = makeReviewHarness()
    currentFile.value.content = 'edited text'
    diffStore.activate({
      original: 'old text',
      modified: 'new text',
      path: '/doc.md',
      review: { id: 'p1', sessionId: 's1', path: '/doc.md' },
    })
    invoke.mockImplementation(async (command) => {
      if (command === 'proposal_respond') diffStore.deactivate()
      return undefined
    })

    const result = await finishReview(review, diffStore, 'reject')

    expect(result).toEqual({ ok: true })
    expect(currentFile.value.content).toBe('edited text')
  })

  it('resolves proposal chunk decisions and applies the resolved content', async () => {
    const { diffStore, currentFile, review } = makeReviewHarness()
    diffStore.activate({
      original: 'old text',
      modified: 'new text',
      path: '/doc.md',
      review: { id: 'p1', sessionId: 's1', path: '/doc.md' },
    })
    invoke.mockImplementation(async (command) => {
      if (command === 'proposal_respond') diffStore.deactivate()
      return undefined
    })

    diffStore.recordReviewChange(diffStore.currentReview, 'partially resolved text', 'partially resolved text', 'accept')
    const result = await review.onDiffFinish()

    expect(result).toEqual({ ok: true })
    expect(invoke).toHaveBeenCalledWith('proposal_respond', {
      result: expect.objectContaining({ id: 'p1', status: 'applied' }),
    })
    expect(currentFile.value.content).toBe('partially resolved text')
  })

  it('reports every batch proposal even when the store deactivates mid-loop', async () => {
    const { diffStore, currentFile, fileManager, review } = makeReviewHarness()
    currentFile.value.path = '/work/active.md'
    currentFile.value.content = 'active old'
    fileManager.openFiles = [currentFile.value]
    diffStore.activateBatch({
      fileList: [
        {
          path: '/work/active.md',
          original: 'active old',
          modified: 'active new',
          proposalId: 'p-active',
        },
        {
          path: '/work/other.md',
          original: 'other old',
          modified: 'other new',
          proposalId: 'p-other',
        },
      ],
      sessionId: 's-batch',
    })
    diffStore.decideRemainingChanges('accept')
    // The first proposal_respond triggers the proposals-changed broadcast,
    // which can deactivate the store and empty its file list mid-loop. The
    // second proposal must still receive its lifecycle report.
    invoke.mockImplementation(async (command) => {
      if (command === 'read_text_file') return { content: 'other old' }
      if (command === 'proposal_respond') diffStore.deactivate()
      return undefined
    })

    const result = await review.onDiffFinish()

    expect(result).toEqual({ ok: true })
    expect(invoke).toHaveBeenCalledWith('proposal_respond', {
      result: expect.objectContaining({ id: 'p-active', status: 'applied' }),
    })
    expect(invoke).toHaveBeenCalledWith('proposal_respond', {
      result: expect.objectContaining({ id: 'p-other', status: 'applied' }),
    })
    expect(currentFile.value.content).toBe('active new')
  })

  it('keeps a single-file review open and exposes a retryable lifecycle error', async () => {
    const { diffStore, currentFile, fileManager, review } = makeReviewHarness()
    diffStore.activate({
      original: 'old text',
      modified: 'new text',
      path: '/doc.md',
      review: { id: 'p1', sessionId: 's1', path: '/doc.md' },
    })
    invoke.mockRejectedValue(new Error('registry offline'))

    const result = await finishReview(review, diffStore, 'reject')

    expect(result).toEqual({
      ok: false,
      error: expect.stringContaining('registry offline'),
    })
    expect(diffStore.active).toBe(true)
    expect(diffStore.reviewError).toContain('registry offline')
    expect(fileManager.clearFileReviews).not.toHaveBeenCalled()
    expect(currentFile.value.content).toBe('old text')
  })

  it('durably writes every accepted non-active batch file before resolving proposals', async () => {
    const { diffStore, currentFile, fileManager, review } = makeReviewHarness()
    currentFile.value.path = '/work/active.md'
    currentFile.value.content = 'active old'
    fileManager.openFiles = [currentFile.value]
    diffStore.activateBatch({
      fileList: [
        {
          path: '/work/active.md',
          original: 'active old',
          modified: 'active new',
          proposalId: 'p-active',
        },
        {
          path: '/work/other.md',
          original: 'other old',
          modified: 'other new',
          proposalId: 'p-other',
        },
      ],
      sessionId: 's-batch',
    })
    diffStore.decideRemainingChanges('accept')
    invoke.mockImplementation(async (command, input) => {
      if (command === 'read_text_file') return { content: 'other old' }
      return undefined
    })

    const result = await review.onDiffFinish()

    expect(result).toEqual({ ok: true })
    expect(invoke).toHaveBeenCalledWith('read_text_file', { path: '/work/other.md' })
    expect(invoke).toHaveBeenCalledWith('document_file_write', {
      path: '/work/other.md',
      content: 'other new',
      expectedContent: 'other old',
    })
    const writeOrder = invoke.mock.invocationCallOrder[
      invoke.mock.calls.findIndex(call => call[0] === 'document_file_write')
    ]
    const resolveOrder = invoke.mock.invocationCallOrder[
      invoke.mock.calls.findIndex(call => call[0] === 'proposal_respond')
    ]
    expect(writeOrder).toBeLessThan(resolveOrder)
    expect(currentFile.value.content).toBe('active new')
    expect(fileManager.updateContent).toHaveBeenCalled()
    expect(diffStore.active).toBe(false)
  })

  it('keeps stale/failed batch files reviewable and never reports them applied', async () => {
    const { diffStore, currentFile, fileManager, review } = makeReviewHarness()
    currentFile.value.path = '/work/active.md'
    fileManager.openFiles = [currentFile.value]
    diffStore.activateBatch({
      fileList: [
        {
          path: '/work/good.md',
          original: 'good old',
          modified: 'good new',
          proposalId: 'p-good',
        },
        {
          path: '/work/stale.md',
          original: 'stale old',
          modified: 'stale new',
          proposalId: 'p-stale',
        },
      ],
      sessionId: 's-batch',
    })
    diffStore.decideRemainingChanges('accept')
    invoke.mockImplementation(async (command, input) => {
      if (command === 'read_text_file') {
        return { content: input.path.endsWith('good.md') ? 'good old' : 'changed elsewhere' }
      }
      return undefined
    })

    const result = await review.onDiffFinish()

    expect(result.ok).toBe(false)
    expect(result.failures).toEqual([
      expect.objectContaining({
        path: '/work/stale.md',
        error: expect.stringContaining('changed after the review'),
      }),
    ])
    expect(invoke).toHaveBeenCalledWith('document_file_write', {
      path: '/work/good.md',
      content: 'good new',
      expectedContent: 'good old',
    })
    expect(invoke).not.toHaveBeenCalledWith('document_file_write', expect.objectContaining({
      path: '/work/stale.md',
    }))
    expect(invoke).toHaveBeenCalledWith('proposal_respond', {
      result: expect.objectContaining({ id: 'p-good', status: 'applied' }),
    })
    expect(invoke).not.toHaveBeenCalledWith('proposal_respond', {
      result: expect.objectContaining({ id: 'p-stale', status: 'applied' }),
    })
    expect(diffStore.active).toBe(true)
    expect(diffStore.files.find(file => file.path === '/work/good.md').applied).toBe(true)
    expect(diffStore.files.find(file => file.path === '/work/stale.md').status).toBe('pending')
  })

  it('keeps an applied file retryable when only proposal lifecycle reporting fails', async () => {
    const { diffStore, currentFile, fileManager, review } = makeReviewHarness()
    currentFile.value.path = '/work/active.md'
    fileManager.openFiles = [currentFile.value]
    diffStore.activateBatch({
      fileList: [{
        path: '/work/other.md',
        original: 'old',
        modified: 'new',
        proposalId: 'p-other',
      }],
      sessionId: 's-batch',
    })
    diffStore.decideRemainingChanges('accept')
    invoke.mockImplementation(async command => {
      if (command === 'read_text_file') return { content: 'old' }
      if (command === 'proposal_respond') throw new Error('registry unavailable')
      return undefined
    })

    const result = await review.onDiffFinish()
    const file = diffStore.files[0]

    expect(result.ok).toBe(false)
    expect(file.applied).toBe(true)
    expect(file.status).toBe('pending')
    expect(file.error).toContain('status could not be updated')
    expect(diffStore.active).toBe(true)

    invoke.mockClear()
    invoke.mockResolvedValue(undefined)
    await review.onDiffFinish()

    expect(invoke).not.toHaveBeenCalledWith('document_file_write', expect.anything())
    expect(invoke).toHaveBeenCalledWith('proposal_respond', {
      result: expect.objectContaining({ id: 'p-other', status: 'applied' }),
    })
    expect(diffStore.active).toBe(false)
  })
})
