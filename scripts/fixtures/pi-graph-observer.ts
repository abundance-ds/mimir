// Test-only observer loaded after Mimir. Stop before any model request.
import { appendFileSync } from 'node:fs';
import type { ExtensionAPI } from '@mariozechner/pi-coding-agent';

export default function (pi: ExtensionAPI) {
  pi.on('session_start', (_event, ctx) => {
    ctx.ui.setStatus('graph-test', 'GRAPH_TEST_READY');
  });
  pi.on('input', event => {
    appendFileSync(process.env.MIMIR_PI_GRAPH_PROMPT_FILE!, JSON.stringify({ text: event.text }) + '\n');
    return { action: 'handled' };
  });
}
