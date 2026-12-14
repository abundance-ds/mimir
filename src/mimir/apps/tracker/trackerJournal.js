// Query pages contain whole observations, including any part outside this day.
// Only uninterrupted time in the same category and project is one session.
export function daySessions(blocks, range) {
  const sessions = []
  for (const block of blocks) {
    const startMs = Math.max(range.startMs, block.startMs)
    const endMs = Math.min(range.endMs, block.endMs)
    if (endMs <= startMs) continue
    const projectKey = block.activity === 'Work' ? block.projectKey || '' : null
    let row = sessions.at(-1)
    if (row?.endMs !== startMs || row.activity !== block.activity || row.projectKey !== projectKey) {
      row = { startMs, activity: block.activity, projectKey, blockIds: [], apps: new Set() }
      sessions.push(row)
    }
    row.endMs = endMs
    row.seconds = (endMs - row.startMs) / 1000
    row.blockIds.push(block.id)
    const app = block.domain || block.appName
    if (app) row.apps.add(app)
  }
  return sessions
}
