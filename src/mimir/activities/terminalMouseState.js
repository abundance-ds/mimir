// xterm's serialize addon saves mouse tracking but omits its encoding. Keep
// the encoding through checkpoints without reading private xterm internals.
export function createTerminalMouseState(terminal) {
  let encoding = 0
  const observe = enabled => params => {
    for (const value of params) {
      const mode = Array.isArray(value) ? value[0] : value
      if (mode === 1006 || mode === 1016) encoding = enabled ? mode : 0
    }
    return false // Let xterm apply the sequence as usual.
  }
  const subscriptions = [
    terminal.parser.registerCsiHandler({ prefix: '?', final: 'h' }, observe(true)),
    terminal.parser.registerCsiHandler({ prefix: '?', final: 'l' }, observe(false)),
    terminal.parser.registerEscHandler({ final: 'c' }, () => {
      encoding = 0
      return false
    }),
  ]
  return {
    serialize: () => encoding ? `\x1b[?${encoding}h` : '',
    // Terminal.reset() does not pass through the escape parser.
    reset() { encoding = 0 },
    dispose() { subscriptions.forEach(subscription => subscription.dispose()) },
  }
}
