// Own a link click before xterm forwards mouse input to a full-screen CLI.
// Delay only the press on a link. On a drag, replay it and let xterm/the CLI
// perform their normal selection. Use public link callbacks and DOM geometry.
export function createTerminalLinkInteraction(getTerminal, onOpenUrl) {
  let hovered = null
  let gesture = null
  let replaying = false
  const suppressedEvents = new WeakSet()
  const cleanup = []

  const canOpen = event => !event || (
    event.button === 0 && !event.shiftKey && !event.altKey && !event.ctrlKey
  )
  function activate(event, open) {
    if ((!event || !suppressedEvents.has(event)) && canOpen(event)) open(event)
  }
  function hover(range, open) {
    hovered = { range, open }
  }
  function leave() { hovered = null }
  function invalidate() {
    // xterm refreshes the hovered link when its rendered rows change. Clearing
    // it for unrelated PTY output would lose clicks under a stationary pointer.
    if (gesture) gesture.valid = false
  }
  function contains(range, event) {
    const terminal = getTerminal()
    const screen = terminal?.element?.querySelector('.xterm-screen')
    const rect = screen?.getBoundingClientRect()
    if (!rect?.width || !rect.height) return false
    if (event.clientX < rect.left || event.clientX >= rect.right || event.clientY < rect.top || event.clientY >= rect.bottom) return false
    const x = Math.floor((event.clientX - rect.left) / rect.width * terminal.cols) + 1
    const y = Math.floor((event.clientY - rect.top) / rect.height * terminal.rows) + terminal.buffer.active.viewportY + 1
    return y >= range.start.y && y <= range.end.y
      && (y !== range.start.y || x >= range.start.x)
      && (y !== range.end.y || x <= range.end.x)
  }
  function stop(event) {
    event.preventDefault()
    event.stopImmediatePropagation()
  }
  function refreshHover(event) {
    const terminal = getTerminal()
    const screen = terminal?.element?.querySelector('.xterm-screen')
    const rect = screen?.getBoundingClientRect()
    if (!rect?.width || !rect.height) return
    // xterm can retain the last cell after clearing its link on resize/reset.
    // Revisit the clicked cell through its public DOM handler. Non-bubbling
    // moves reach the linkifier, but never the CLI's mouse-reporting listener.
    const MouseEventClass = screen.ownerDocument.defaultView.MouseEvent
    const otherX = event.clientX < rect.left + rect.width / 2
      ? rect.right - rect.width / terminal.cols / 2
      : rect.left + rect.width / terminal.cols / 2
    replaying = true
    try {
      for (const clientX of [otherX, event.clientX]) {
        screen.dispatchEvent(new MouseEventClass('mousemove', { clientX, clientY: event.clientY }))
      }
    } finally { replaying = false }
  }
  function press(event) {
    if (replaying || !canOpen(event)) return
    refreshHover(event)
    if (!hovered || !contains(hovered.range, event)) return
    gesture = { link: hovered, event, target: event.target, dragged: false, valid: true }
    getTerminal()?.focus()
    stop(event)
  }
  function move(event) {
    if (!gesture || replaying || gesture.dragged) return
    const distance = Math.hypot(event.clientX - gesture.event.clientX, event.clientY - gesture.event.clientY)
    if (distance < 4) { stop(event); return }
    gesture.dragged = true
    const original = gesture.event
    const MouseEventClass = gesture.target.ownerDocument.defaultView.MouseEvent
    replaying = true
    try {
      gesture.target.dispatchEvent(new MouseEventClass('mousedown', {
        bubbles: true, cancelable: true, view: original.view,
        clientX: original.clientX, clientY: original.clientY,
        button: original.button, buttons: original.buttons, detail: original.detail,
        metaKey: original.metaKey, ctrlKey: original.ctrlKey,
        altKey: original.altKey, shiftKey: original.shiftKey,
      }))
    } finally {
      replaying = false
    }
    // The current move continues through xterm after the delayed press.
  }
  function release(event) {
    if (!gesture || event.button !== 0) return
    const current = gesture
    gesture = null
    if (current.dragged) {
      // xterm can activate a link when a selection ends on the same link.
      suppressedEvents.add(event)
      return
    }
    stop(event)
    if (current.valid && contains(current.link.range, event)) activate(event, current.link.open)
  }
  function cancel() { gesture = null; hovered = null }

  const urlHandler = {
    activate: (event, uri) => activate(event, () => onOpenUrl(uri)),
    hover: (_event, uri, range) => hover(range, () => onOpenUrl(uri)),
    leave,
  }
  return {
    linkHandler: { ...urlHandler, allowNonHttpProtocols: true },
    webLinksHandler: urlHandler,
    decorateLink(link) {
      return {
        ...link,
        activate: (event, text) => activate(event, () => link.activate(event, text)),
        hover: (_event, text) => hover(link.range, event => link.activate(event, text)),
        leave,
      }
    },
    attach() {
      const terminal = getTerminal()
      const element = terminal?.element
      if (!element) return
      const document = element.ownerDocument
      for (const [target, name, handler] of [
        [element, 'mousedown', press], [document, 'mousemove', move],
        [document, 'mouseup', release], [document.defaultView, 'blur', cancel],
      ]) {
        target.addEventListener(name, handler, true)
        cleanup.push(() => target.removeEventListener(name, handler, true))
      }
      for (const subscribe of [terminal.onResize, terminal.onWriteParsed, terminal.buffer.onBufferChange]) {
        const disposable = subscribe?.(invalidate)
        if (disposable) cleanup.push(() => disposable.dispose())
      }
    },
    dispose() {
      cancel()
      cleanup.splice(0).forEach(dispose => dispose())
    },
  }
}
