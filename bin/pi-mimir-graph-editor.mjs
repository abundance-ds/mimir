import { createGraphAutocompleteProvider, graphMentionAt } from './pi-mimir-graph.mjs'

function itemIdentity(item) {
  return item?.mimirGraph ? JSON.stringify(item.mimirGraph) : item?.mimirGraphAction
}

// Search state and displayed rows have separate lifetimes. Pi's public SelectList
// owns menu navigation; its Editor still applies completions and owns text/undo.
export function createGraphEditorClass({ CustomEditor, Editor, SelectList, getKeybindings, truncateToWidth }) {
  return class GraphEditor extends CustomEditor {
    constructor(tui, theme, keybindings, graph) {
      super(tui, theme, keybindings, { embedWorkingStatus: true })
      this.mimirGraph = graph
      this.mimirTheme = theme
      this.mimirSnapshot = ''
      this.mimirDismissed = ''
      this.mimirActive = false
      this.mimirPending = false
      this.mimirReadySnapshot = ''
      this.mimirEditEpoch = 0
      this.mimirMenuStart = 0
      this.mimirMenuPadding = 0
      graph.signal.addEventListener('abort', () => {
        this.cancelGraphSearch()
        this.cancelGraphAcceptance()
        this.mimirActive = false
      }, { once: true })
    }

    setAutocompleteProvider(current) {
      this.cancelGraphAcceptance()
      this.mimirProvider = createGraphAutocompleteProvider(current, this.mimirGraph.callTool, this.mimirGraph)
      this.mimirNativeProvider = {
        triggerCharacters: current.triggerCharacters,
        getSuggestions: async (lines, line, col, options) => {
          const accepting = this.mimirAccepting
          if (accepting && accepting.snapshot === this.snapshot()) {
            return { prefix: accepting.prefix, items: [accepting.item] }
          }
          if (graphMentionAt(lines, line, col)) return null
          return current.getSuggestions(lines, line, col, options)
        },
        applyCompletion: (lines, line, col, item, prefix) => {
          if (!item.mimirGraph && !item.mimirGraphAction) return current.applyCompletion(lines, line, col, item, prefix)
          const accepting = this.mimirAccepting
          if (!accepting || accepting.item !== item || accepting.snapshot !== this.snapshot()) return { lines, cursorLine: line, cursorCol: col }
          const result = this.mimirProvider.applyCompletion(lines, line, col, item, prefix)
          this.mimirAccepting = undefined
          this.closeGraphCompletion()
          // Pi installs the returned text before this microtask. Keys received
          // in the same terminal packet must follow the accepted reference.
          queueMicrotask(() => {
            if (!this.mimirGraph.signal.aborted && this.mimirEditEpoch === accepting.epoch) {
              for (const data of accepting.inputs) this.handleInput(data)
            }
          })
          return result
        },
        shouldTriggerFileCompletion: (lines, line, col) => this.mimirAccepting
          ? true : current.shouldTriggerFileCompletion?.(lines, line, col) ?? true,
      }
      super.setAutocompleteProvider(this.mimirNativeProvider)
      this.refreshGraphCompletion(true)
    }

    setText(text) {
      this.mimirEditEpoch++
      this.cancelGraphAcceptance()
      super.setText(text)
      this.refreshGraphCompletion()
    }

    insertTextAtCursor(text) {
      this.mimirEditEpoch++
      this.cancelGraphAcceptance()
      super.insertTextAtCursor(text)
      this.refreshGraphCompletion()
    }

    setAutocompleteMaxVisible(count) {
      super.setAutocompleteMaxVisible(count)
      if (this.mimirSuggestions) this.replaceGraphList(this.mimirSuggestions)
    }

    invalidate() {
      super.invalidate()
      this.mimirList?.invalidate()
    }

    render(width) {
      const lines = super.render(width)
      this.mimirMenuStart = lines.length
      if (!this.mimirActive) return lines
      const padding = Math.min(this.getPaddingX(), Math.max(0, Math.floor((width - 1) / 2)))
      this.mimirMenuPadding = padding
      const contentWidth = Math.max(1, width - padding * 2)
      const menu = this.mimirList?.render(contentWidth)
        ?? [this.mimirTheme.selectList.description('Searching Graph…')]
      // Reserve selectable rows plus one scroll-indicator row. Blank padding is
      // not a selectable item. The input does not move on loading/empty/error.
      const height = this.getAutocompleteMaxVisible() + 1
      for (let row = 0; row < height; row++) {
        lines.push(truncateToWidth(' '.repeat(padding) + (menu[row] || ''), Math.max(0, width), ''))
      }
      return lines
    }

    isShowingAutocomplete() {
      return this.mimirActive || super.isShowingAutocomplete()
    }

    handleMouse(event) {
      if (this.mimirAccepting) return { handled: true }
      if (this.mimirActive && event.y >= this.mimirMenuStart) {
        if (event.type === 'press') this.mimirMousePress = { list: this.mimirList, snapshot: this.snapshot() }
        if (event.type === 'click') {
          const press = this.mimirMousePress
          this.mimirMousePress = undefined
          if (press && (press.list !== this.mimirList || press.snapshot !== this.snapshot())) return { handled: true }
        }
        if (!this.graphResultsAreCurrent()) return { handled: true }
        const result = this.mimirList?.handleMouse({ ...event,
          x: event.x - this.mimirMenuPadding, y: event.y - this.mimirMenuStart,
          height: this.getAutocompleteMaxVisible() + 1,
        })
        this.tui.requestRender()
        return result ?? { handled: true }
      }
      const result = super.handleMouse(event)
      this.refreshGraphCompletion()
      return result
    }

    graphCursor() {
      const cursor = this.getCursor()
      return graphMentionAt(this.getLines(), cursor.line, cursor.col)
    }

    snapshot() {
      return JSON.stringify([this.getText(), this.getCursor()])
    }

    handleInput(data) {
      if (this.mimirAccepting) {
        this.mimirAccepting.inputs.push(data)
        return
      }
      const graph = this.graphCursor()
      const kb = getKeybindings()
      if (graph) {
        if (kb.matches(data, 'tui.select.cancel') && this.mimirActive) {
          this.mimirDismissed = this.snapshot()
          this.closeGraphCompletion()
          return
        }
        if (this.mimirActive && (kb.matches(data, 'tui.select.up') || kb.matches(data, 'tui.select.down'))) {
          this.mimirList?.handleInput(data)
          this.tui.requestRender()
          return
        }
        const confirm = kb.matches(data, 'tui.select.confirm') || kb.matches(data, 'tui.input.tab')
        if (confirm || kb.matches(data, 'tui.input.submit') || kb.matches(data, 'app.message.followUp')) {
          if (this.mimirActive) {
            if (confirm && this.graphResultsAreCurrent()) this.acceptGraphItem(this.mimirList?.getSelectedItem())
          } else this.refreshGraphCompletion(true)
          return
        }
      }
      super.handleInput(data)
      this.refreshGraphCompletion()
    }

    graphResultsAreCurrent() {
      return !this.mimirPending && this.mimirReadySnapshot === this.snapshot() && !this.mimirGraph.signal.aborted
    }

    replaceGraphList(suggestions) {
      const selected = itemIdentity(this.mimirList?.getSelectedItem())
      const list = new SelectList(suggestions.items, this.getAutocompleteMaxVisible(), this.mimirTheme.selectList)
      const index = suggestions.items.findIndex(item => itemIdentity(item) === selected)
      if (index >= 0) list.setSelectedIndex(index)
      list.onSelect = item => this.acceptGraphItem(item)
      this.mimirSuggestions = suggestions
      this.mimirList = list
    }

    acceptGraphItem(item) {
      if (!item || !this.graphResultsAreCurrent()) return
      if (item.mimirGraphAction === 'retry') {
        this.refreshGraphCompletion(true)
        return
      }
      const input = completionKey(getKeybindings())
      if (!input) {
        this.mimirGraph.onState('Graph completion needs a completion key binding.')
        return
      }
      this.mimirAccepting = {
        item, prefix: this.mimirSuggestions.prefix, snapshot: this.snapshot(), epoch: this.mimirEditEpoch, inputs: [],
      }
      // An explicit selection becomes a one-item native completion. Pi performs
      // the range replacement as one undo step, retaining paste markers/cursor.
      super.setAutocompleteProvider(this.mimirNativeProvider)
      Editor.prototype.handleInput.call(this, input)
    }

    cancelGraphAcceptance() {
      if (!this.mimirAccepting) return
      this.mimirAccepting = undefined
      super.setAutocompleteProvider(this.mimirNativeProvider)
    }

    cancelGraphSearch() {
      clearTimeout(this.mimirTimer)
      this.mimirRequest?.abort()
      this.mimirRequest = undefined
    }

    closeGraphCompletion() {
      this.cancelGraphSearch()
      this.mimirSnapshot = ''
      this.mimirActive = false
      this.mimirPending = false
      this.mimirReadySnapshot = ''
      this.mimirSuggestions = undefined
      this.mimirList = undefined
      this.mimirMousePress = undefined
      this.mimirGraph.onState(undefined)
      this.tui.requestRender()
    }

    refreshGraphCompletion(force = false) {
      if (!this.mimirProvider || this.mimirGraph.signal.aborted) return
      const snapshot = this.snapshot()
      const mention = this.graphCursor()
      if (!force && snapshot === this.mimirSnapshot) return
      this.mimirSnapshot = snapshot
      this.cancelGraphSearch()
      if (!mention) {
        this.mimirDismissed = ''
        if (this.mimirActive) this.closeGraphCompletion()
        return
      }
      if (!force && snapshot === this.mimirDismissed) return
      if (!this.mimirActive) super.setAutocompleteProvider(this.mimirNativeProvider)
      this.mimirActive = true
      this.mimirPending = true
      this.mimirDismissed = ''
      this.mimirGraph.onState('Searching Graph…')
      const controller = new AbortController()
      this.mimirRequest = controller
      this.mimirTimer = setTimeout(async () => {
        const cursor = this.getCursor()
        const suggestions = await this.mimirProvider.getSuggestions(this.getLines(), cursor.line, cursor.col, { signal: controller.signal })
        if (controller.signal.aborted || this.mimirGraph.signal.aborted || this.snapshot() !== snapshot || !suggestions) return
        this.replaceGraphList(suggestions)
        this.mimirPending = false
        this.mimirReadySnapshot = snapshot
        this.tui.requestRender()
      }, force ? 0 : 80)
      this.tui.requestRender()
    }
  }
}

function completionKey(kb) {
  if (kb.matches('\t', 'tui.input.tab')) return '\t'
  // CSI-u represents configured completion keys without changing global bindings.
  const codes = {
    tab: 9, enter: 13, return: 13, escape: 27, esc: 27, space: 32, backspace: 127,
    up: 57352, down: 57353, left: 57350, right: 57351,
    home: 57356, end: 57357, pageUp: 57354, pageDown: 57355,
    delete: 57349, insert: 57348,
  }
  for (const key of kb.getKeys('tui.input.tab')) {
    const parts = key.split('+')
    const name = key.endsWith('+') ? '+' : parts.at(-1)
    const code = codes[name] ?? (Array.from(name).length === 1 ? name.codePointAt(0)
      : /^f\d+$/.test(name) ? 57363 + Number(name.slice(1)) : undefined)
    const modifier = 1 + (parts.includes('shift') ? 1 : 0) + (parts.includes('alt') ? 2 : 0)
      + (parts.includes('ctrl') ? 4 : 0) + (parts.includes('super') ? 8 : 0)
    const input = name === 'clear' ? (modifier === 1 ? '\x1b[E' : `\x1b[1;${modifier}E`)
      : code === undefined ? undefined : `\x1b[${code};${modifier}u`
    if (input && kb.matches(input, 'tui.input.tab')) return input
  }
  return undefined
}
