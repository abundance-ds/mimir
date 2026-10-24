// Exercise the installed Pi reporter and terminal transport through Mimir's
// real PTY supervisor. No model request or user session is created.
import { resolve } from 'node:path'
import { pathToFileURL } from 'node:url'

const root = process.env.MIMIR_PI_PACKAGE_DIR
if (!root) throw new Error('Set MIMIR_PI_PACKAGE_DIR to the installed Pi package')
const load = path => import(pathToFileURL(resolve(root, path)).href)
const { ProgramStatusReporter } = await load('dist/modes/interactive/program-status-reporter.js')
const { ProcessTerminal } = await load('node_modules/@earendil-works/pi-tui/dist/terminal.js')
const terminal = new ProcessTerminal()
const reporter = new ProgramStatusReporter(() => terminal, () => 'Status check')
const steps = [
  () => {
    reporter.handleEvent({ type: 'agent_start' })
    reporter.handleEvent({ type: 'message_end', message: { role: 'assistant', stopReason: 'toolUse' } })
    reporter.handleEvent({ type: 'tool_execution_start' })
    reporter.handleEvent({ type: 'tool_execution_end' })
    reporter.handleEvent({ type: 'compaction_start' })
    reporter.handleEvent({ type: 'compaction_end', reason: 'auto' })
    // Legacy progress can clear during compaction while the run continues.
    terminal.setProgress(false)
    reporter.handleEvent({ type: 'message_end', message: { role: 'assistant', stopReason: 'error', errorMessage: 'Retry' } })
    reporter.handleEvent({ type: 'agent_end' })
    reporter.handleEvent({ type: 'agent_start' })
  },
  () => reporter.setBlocked('test', { kind: 'question', message: 'Continue?' }),
  () => reporter.setBlocked('test', undefined),
  () => reporter.handleEvent({ type: 'agent_settled', aborted: false }),
  () => {
    reporter.handleEvent({ type: 'agent_start' })
    reporter.handleEvent({ type: 'message_end', message: { role: 'assistant', stopReason: 'error', errorMessage: 'Test error' } })
    reporter.handleEvent({ type: 'agent_settled', aborted: false })
  },
  () => reporter.handleEvent({ type: 'agent_start' }),
  () => terminal.setProgramStatus({ state: 'clear' }),
  () => { terminal.stop(); process.exit(0) },
]
let input = ''
terminal.start(data => {
  input += data
  if (input.includes('\n')) {
    input = ''
    steps.shift()?.()
  }
}, () => {})
reporter.report()
