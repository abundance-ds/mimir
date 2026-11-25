import { spellingExtension } from './spelling.js'
import { manualTextInputAttributes } from '../../shared/textInputPolicy.js'
import { editorKeyBinding } from '../../shared/shortcuts.js'
import { EditorState, Compartment, Prec } from '@codemirror/state'
import { EditorView, keymap, highlightActiveLine, highlightActiveLineGutter, drawSelection, dropCursor, rectangularSelection, crosshairCursor, lineNumbers } from '@codemirror/view'
import { defaultKeymap, history, historyKeymap, indentWithTab } from '@codemirror/commands'
import { HighlightStyle, LanguageDescription, LanguageSupport, StreamLanguage, bracketMatching, indentOnInput, foldKeymap, syntaxHighlighting, syntaxTree } from '@codemirror/language'
import { closeBrackets, closeBracketsKeymap } from '@codemirror/autocomplete'
import { highlightSelectionMatches, searchKeymap } from '@codemirror/search'
import { markdown, markdownLanguage } from '@codemirror/lang-markdown'
import { javascript } from '@codemirror/lang-javascript'
import { css } from '@codemirror/lang-css'
import { html } from '@codemirror/lang-html'
import { tags as t, styleTags } from '@lezer/highlight'
import { Strikethrough } from '@lezer/markdown'
import { detectActiveFormats } from './formatting.js'
import { markdownListKeymap } from './markdownLists.js'
import { markdownCodeBlocks } from './markdownCodeBlocks.js'

export const editorTheme = EditorView.theme({
  '&': {
    height: '100%',
    color: 'var(--color-ink)',
    backgroundColor: 'var(--color-chrome)',
    fontSize: 'var(--editor-size)',
  },
  '.cm-scroller': {
    fontFamily: 'var(--font-mono)',
    fontWeight: 'var(--editor-font-weight)',
    lineHeight: 'var(--editor-line-height)',
    letterSpacing: '0',
    fontFeatureSettings: "'liga' 0, 'calt' 0",
    fontSynthesis: 'none',
    WebkitFontSmoothing: 'auto',
    backgroundColor: 'var(--editor-paper)',
  },
  '.cm-content': {
    caretColor: 'var(--color-accent)',
    maxWidth: 'var(--editor-max-width, none)',
    boxSizing: 'border-box',
    minHeight: '100%',
    margin: '0',
    padding: '16px clamp(10px, 2vw, 16px) clamp(56px, 15vh, 80px)',
    color: 'var(--color-ink)',
    textAlign: 'left',
  },
  '.cm-line': {
    padding: '0 2px',
  },
  '.cm-activeLine': {
    backgroundColor: 'var(--active-line)',
  },
  '.cm-gutters': {
    backgroundColor: 'var(--editor-paper)',
    color: 'var(--color-ink-3)',
    border: 'none',
    fontFamily: 'var(--font-mono)',
    fontSize: '0.78em',
    fontWeight: 'var(--editor-font-weight)',
    lineHeight: 'var(--editor-line-height)',
    fontVariantNumeric: 'tabular-nums',
    userSelect: 'none',
  },
  '.cm-lineNumbers .cm-gutterElement': {
    padding: '0 8px 0 10px',
    minWidth: '38px',
  },
  '.cm-activeLineGutter': {
    backgroundColor: 'var(--active-line)',
    color: 'var(--color-ink)',
  },
  '.cm-selectionBackground, &.cm-focused .cm-selectionBackground': {
    backgroundColor: 'var(--selection) !important',
  },
  '&.cm-focused': {
    outline: 'none',
  },
  '.cm-cursor': {
    borderLeftColor: 'var(--color-accent)',
    borderLeftWidth: '1px',
  },
  '.cm-tooltip': {
    border: '1px solid var(--line-strong)',
    background: 'var(--panel)',
    color: 'var(--color-ink)',
    borderRadius: '3px',
    boxShadow: 'var(--shadow-low)',
    overflow: 'hidden',
  },
  '.cm-tooltip-autocomplete': {
    padding: '2px',
  },
  '.cm-tooltip-autocomplete ul': {
    fontFamily: 'var(--font-sans)',
    fontSize: '12px',
  },
  '.cm-tooltip-autocomplete ul li': {
    borderRadius: '2px',
    padding: '6px 8px',
  },
  '.cm-tooltip-autocomplete ul li[aria-selected]': {
    background: 'var(--color-accent)',
    color: 'var(--color-accent-ink)',
  },
  '.cm-panels': {
    backgroundColor: 'var(--color-chrome)',
    color: 'var(--color-ink)',
    fontFamily: 'var(--font-sans)',
    fontSize: '12px',
  },
  '.cm-panels.cm-panels-top': {
    borderBottom: '1px solid var(--color-rule-light)',
  },
  '.cm-panels.cm-panels-bottom': {
    borderTop: '1px solid var(--color-rule-light)',
  },
  '.cm-search label': {
    color: 'var(--color-ink-2)',
  },
  '.cm-textfield': {
    backgroundColor: 'var(--color-surface)',
    color: 'var(--color-ink)',
    border: '1px solid var(--color-rule)',
    borderRadius: '3px',
    outline: 'none',
  },
  '.cm-textfield:focus': {
    borderColor: 'var(--color-accent)',
  },
  '.cm-button': {
    backgroundColor: 'var(--color-chrome-mid)',
    color: 'var(--color-ink-2)',
    border: '1px solid var(--color-rule)',
    borderRadius: '3px',
    backgroundImage: 'none',
  },
  '.cm-button:hover': {
    backgroundColor: 'var(--color-chrome)',
    color: 'var(--color-ink)',
  },
  '.cm-button:active, .cm-button[aria-checked="true"]': {
    backgroundColor: 'var(--color-accent-soft)',
  },
  '.cm-search .cm-button': {
    fontSize: '85%',
  },
}, { dark: false })

export const editorHighlightStyle = HighlightStyle.define([
  { tag: t.heading1, fontWeight: '700', fontSize: '1.3em', lineHeight: '1.1', color: 'var(--editor-heading-1)' },
  { tag: t.heading2, fontWeight: '650', fontSize: '1.15em', color: 'var(--editor-heading-2, var(--color-ink))' },
  { tag: t.heading3, fontWeight: '560', fontSize: '1.05em', color: 'var(--editor-heading-3, var(--color-ink-3))' },
  { tag: [t.strong], fontWeight: '700', color: 'var(--ink-strong)' },
  { tag: [t.emphasis], fontStyle: 'italic', color: 'var(--ink-emphasis)' },
  { tag: [t.monospace], fontFamily: 'var(--font-mono)', backgroundColor: 'var(--inline-code-bg)', color: 'var(--code)' },
  { tag: [t.link], color: 'var(--color-accent)', textDecoration: 'underline', textUnderlineOffset: '3px' },
  { tag: [t.quote], color: 'var(--quote)', fontStyle: 'italic' },
  { tag: [t.heading4, t.heading5, t.heading6], fontWeight: '600', fontSize: '1em', color: 'var(--editor-heading-small, var(--color-ink-2))' },
  { tag: t.heading, fontWeight: '600' },
  { tag: t.special(t.heading), color: 'var(--editor-heading-1)' },
  { tag: t.strikethrough, textDecoration: 'line-through', color: 'var(--color-ink-3)' },
  { tag: t.labelName, color: 'var(--color-ink-3)' },
  { tag: t.contentSeparator, color: 'var(--color-ink-4)' },
  { tag: t.processingInstruction, color: 'var(--editor-marker)' },
  { tag: t.special(t.monospace), color: 'var(--color-ink-2)', fontFamily: 'var(--font-mono)' },
  { tag: [t.keyword, t.atom, t.bool], color: 'var(--syntax-keyword)' },
  { tag: [t.function(t.variableName), t.function(t.propertyName)], color: 'var(--syntax-property)' },
  { tag: [t.typeName, t.className, t.namespace], color: 'var(--syntax-tag)' },
  { tag: [t.propertyName], color: 'var(--syntax-property)' },
  { tag: [t.string, t.regexp], color: 'var(--syntax-string)' },
  { tag: [t.number], color: 'var(--syntax-number)' },
  { tag: [t.comment], color: 'var(--muted)' },
  { tag: [t.tagName], color: 'var(--syntax-tag)' },
  { tag: [t.attributeName], color: 'var(--syntax-property)' },
  { tag: [t.angleBracket, t.definitionOperator], color: 'var(--color-ink-4)' },
  { tag: [t.documentMeta], color: 'var(--color-ink-3)' },
  { tag: [t.character], color: 'var(--syntax-keyword)' },
  { tag: [t.invalid], color: 'var(--color-rem)' },
])

export const wrapCompartment = new Compartment()
export const spellcheckCompartment = new Compartment()
export const lineIndicatorCompartment = new Compartment()
export const languageCompartment = new Compartment()
export const darkModeCompartment = new Compartment()

export function lineIndicatorExtensions(showLineNumbers = false) {
  return showLineNumbers
    ? [lineNumbers(), highlightActiveLine(), highlightActiveLineGutter()]
    : highlightActiveLine()
}

const editorContentAttributes = EditorView.contentAttributes.of({
  ...manualTextInputAttributes,
  translate: 'no',
  'data-gramm': 'false',
  'data-gramm_editor': 'false',
  'data-enable-grammarly': 'false',
})
const editorInputAttributesOff = [editorContentAttributes]
let editorInputAttributesOn = null

export function editorInputAttributesExtension(spellcheck = false) {
  if (!spellcheck) return editorInputAttributesOff
  if (!editorInputAttributesOn) {
    editorInputAttributesOn = [editorContentAttributes, spellingExtension()]
  }
  return editorInputAttributesOn
}

// Remap Markdown node tags: HeaderMark gets the heading colour, CodeText
// drops the inline-code background, TaskMarker loses the keyword colour, and
// a URL reads as a link. Context rules such as "Link/URL" cannot be used
// here: ruleNodeProp.combine keeps the parser's context-free rule ahead of
// any deeper remap, so only same-depth overrides take effect.
const markdownStyleRemap = {
  props: [styleTags({
    HeaderMark: t.special(t.heading),
    CodeText: t.special(t.monospace),
    TaskMarker: t.processingInstruction,
    URL: t.link,
  })],
}

// Map a fence info string to a Language or LanguageDescription, or null.
const infoAliases = {
  js: 'javascript', javascript: 'javascript', mjs: 'javascript', cjs: 'javascript', jsx: 'jsx',
  ts: 'typescript', typescript: 'typescript', tsx: 'tsx',
  json: 'json', css: 'css', html: 'html',
  py: 'python', python: 'python',
  sql: 'sql', yaml: 'yaml', yml: 'yaml', xml: 'xml',
  rs: 'rust', rust: 'rust', r: 'r',
  sh: 'shell', bash: 'shell', zsh: 'shell', shell: 'shell',
  toml: 'toml', dockerfile: 'docker', docker: 'docker',
}

// @codemirror/lang-markdown already statically imports html -> css + javascript,
// so keeping these three eager adds zero bundle cost and avoids Rollup
// static+dynamic import warnings. All other languages load dynamically on demand.
const eagerLanguageFactories = {
  javascript: () => javascript(),
  jsx: () => javascript({ jsx: true }),
  typescript: () => javascript({ typescript: true }),
  tsx: () => javascript({ typescript: true, jsx: true }),
  css: () => css(),
  html: () => html(),
}

const lazyLanguageLoaders = {
  json: async () => (await import('@codemirror/lang-json')).json(),
  python: async () => (await import('@codemirror/lang-python')).python(),
  sql: async () => (await import('@codemirror/lang-sql')).sql(),
  yaml: async () => (await import('@codemirror/lang-yaml')).yaml(),
  xml: async () => (await import('@codemirror/lang-xml')).xml(),
  rust: async () => (await import('@codemirror/lang-rust')).rust(),
  r: async () => StreamLanguage.define((await import('@codemirror/legacy-modes/mode/r')).r),
  shell: async () => StreamLanguage.define((await import('@codemirror/legacy-modes/mode/shell')).shell),
  toml: async () => StreamLanguage.define((await import('@codemirror/legacy-modes/mode/toml')).toml),
  docker: async () => StreamLanguage.define((await import('@codemirror/legacy-modes/mode/dockerfile')).dockerFile),
}

const languageSupportCache = new Map()
const languageLoadPromises = new Map()
const languageDescriptions = new Map()

function loadLanguageByAlias(alias) {
  if (languageSupportCache.has(alias)) return Promise.resolve(languageSupportCache.get(alias))
  if (eagerLanguageFactories[alias]) {
    const ext = eagerLanguageFactories[alias]()
    languageSupportCache.set(alias, ext)
    return Promise.resolve(ext)
  }
  const loader = lazyLanguageLoaders[alias]
  if (!loader) return Promise.resolve(null)
  if (!languageLoadPromises.has(alias)) {
    const promise = loader().then((ext) => {
      languageSupportCache.set(alias, ext)
      return ext
    }).catch((error) => {
      languageLoadPromises.delete(alias)
      throw error
    })
    languageLoadPromises.set(alias, promise)
  }
  return languageLoadPromises.get(alias)
}

function descriptionForAlias(alias) {
  if (!languageDescriptions.has(alias)) {
    languageDescriptions.set(alias, LanguageDescription.of({
      name: alias,
      async load() {
        const ext = await loadLanguageByAlias(alias)
        return ext instanceof LanguageSupport ? ext : new LanguageSupport(ext)
      },
    }))
  }
  return languageDescriptions.get(alias)
}

export function codeLanguageForInfo(info) {
  const word = (info || '').split(/\s/)[0].toLowerCase()
  if (!word) return null
  const alias = infoAliases[word]
  if (!alias) return null
  if (languageSupportCache.has(alias)) {
    const cached = languageSupportCache.get(alias)
    return cached instanceof LanguageSupport ? cached.language : cached
  }
  if (eagerLanguageFactories[alias]) {
    const ext = eagerLanguageFactories[alias]()
    languageSupportCache.set(alias, ext)
    return ext instanceof LanguageSupport ? ext.language : ext
  }
  if (lazyLanguageLoaders[alias]) {
    return descriptionForAlias(alias)
  }
  return null
}

const markdownExtension = markdown({
  base: markdownLanguage,
  extensions: [Strikethrough, markdownStyleRemap],
  codeLanguages: codeLanguageForInfo,
})

function aliasForPath(path = '') {
  const filename = String(path || '').split('/').pop() || ''
  const lower = filename.toLowerCase()
  const ext = lower.includes('.') ? lower.split('.').pop() : lower

  if (['md', 'markdown', 'mdown', 'mkd'].includes(ext)) return 'markdown'
  if (['js', 'mjs', 'cjs'].includes(ext)) return 'javascript'
  if (ext === 'jsx') return 'jsx'
  if (['ts', 'mts', 'cts'].includes(ext)) return 'typescript'
  if (ext === 'tsx') return 'tsx'
  if (['json', 'jsonc', 'map'].includes(ext)) return 'json'
  if (ext === 'css') return 'css'
  if (['html', 'htm'].includes(ext)) return 'html'
  if (['py', 'pyw'].includes(ext)) return 'python'
  if (ext === 'sql') return 'sql'
  if (['yaml', 'yml'].includes(ext)) return 'yaml'
  if (['xml', 'svg', 'xhtml'].includes(ext)) return 'xml'
  if (ext === 'rs') return 'rust'
  if (['r', 'rprofile', 'rmd', 'qmd'].includes(ext)) return 'r'
  if (['sh', 'bash', 'zsh', 'fish', 'env'].includes(ext) || lower === 'makefile') return 'shell'
  if (ext === 'toml') return 'toml'
  if (lower === 'dockerfile' || ext === 'dockerfile') return 'docker'
  return null
}

export function languageExtensionForPath(path = '') {
  const alias = aliasForPath(path)
  if (!alias) return []
  if (alias === 'markdown') return markdownExtension
  if (languageSupportCache.has(alias)) return languageSupportCache.get(alias)
  if (eagerLanguageFactories[alias]) {
    const ext = eagerLanguageFactories[alias]()
    languageSupportCache.set(alias, ext)
    return ext
  }
  return []
}

export function hasPendingLanguageForPath(path = '') {
  const alias = aliasForPath(path)
  return Boolean(alias && lazyLanguageLoaders[alias] && !languageSupportCache.has(alias))
}

export async function loadLanguageExtensionForPath(path = '') {
  const alias = aliasForPath(path)
  if (!alias) return []
  if (alias === 'markdown') return markdownExtension
  return (await loadLanguageByAlias(alias)) ?? []
}

export function createEditorState({ doc, path = '', extensions = [], onChange, onCursor, onStats, onSelectionCommand, onActiveFormats, isSelectionRewriteEnabled = () => true, initialSettings }) {
  const updateListener = EditorView.updateListener.of((update) => {
    if (update.docChanged) {
      onChange?.(update)
      onStats?.(computeStats(update.state))
    }
    if (update.selectionSet || update.docChanged) {
      const selection = update.state.selection.main
      const line = update.state.doc.lineAt(selection.head)
      onCursor?.({
        line: line.number,
        column: selection.head - line.from + 1,
        offset: selection.head,
        hasSelection: selection.from !== selection.to,
      })
      if (selection.from !== selection.to) {
        onSelectionCommand?.({
          from: selection.from,
          to: selection.to,
          text: update.state.sliceDoc(selection.from, selection.to),
          coords: update.view.coordsAtPos(selection.to),
        })
      }
      onActiveFormats?.(detectActiveFormats(update.state))
    }
  })

  const selectionRewriteKeymap = Prec.highest(keymap.of([
    {
      key: editorKeyBinding('inline-ai'),
      run(view) {
        if (!isSelectionRewriteEnabled()) return false
        const selection = view.state.selection.main
        onSelectionCommand?.({
          from: selection.from,
          to: selection.to,
          text: selection.from === selection.to ? '' : view.state.sliceDoc(selection.from, selection.to),
          coords: view.coordsAtPos(selection.to),
          force: true,
        })
        return true
      },
    },
  ]))

  const showWordWrap = initialSettings?.wordWrap ?? true
  const showSpellcheck = initialSettings?.spellCheck ?? false
  const showLineNumbers = initialSettings?.lineNumbers ?? false
  const isDark = initialSettings?.isDark ?? false

  const state = EditorState.create({
    doc,
    extensions: [
      wrapCompartment.of(showWordWrap ? EditorView.lineWrapping : []),
      spellcheckCompartment.of(editorInputAttributesExtension(showSpellcheck)),
      lineIndicatorCompartment.of(lineIndicatorExtensions(showLineNumbers)),
      history(),
      drawSelection(),
      dropCursor(),
      indentOnInput(),
      bracketMatching(),
      closeBrackets(),
      rectangularSelection(),
      crosshairCursor(),
      highlightSelectionMatches(),
      languageCompartment.of(languageExtensionForPath(path)),
      editorTheme,
      darkModeCompartment.of(isDark ? EditorView.darkTheme.of(true) : []),
      syntaxHighlighting(editorHighlightStyle),
      keymap.of([
        indentWithTab,
        ...closeBracketsKeymap,
        ...defaultKeymap,
        ...searchKeymap,
        ...historyKeymap,
        ...foldKeymap,
      ]),
      selectionRewriteKeymap,
      // Inert outside markdown: the command declines when the cursor is not in
      // a markdown context, so Enter falls through to the default keymap.
      markdownListKeymap,
      markdownCodeBlocks(),
      updateListener,
      ...extensions,
    ],
  })

  return state
}

export function createEditor({ parent, ...stateOptions }) {
  return new EditorView({ state: createEditorState(stateOptions), parent })
}

export function computeStats(state) {
  const text = state.doc.toString()
  const words = text.trim() ? text.trim().split(/\s+/).length : 0
  const characters = text.length
  const readingMinutes = Math.max(1, Math.round(words / 230))
  return { words, characters, readingMinutes }
}
