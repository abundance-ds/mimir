# Design system

Mimir is direct, dense, and quiet. Structure, spacing, type, and stable signals
must explain the interface without decorative copy or motion.

## Rules

- Remove an element before adding an explanation.
- Every state change has a visible control; shortcuts only accelerate it.
- Active filters are named and clearable in one action.
- Hover never reveals required content or moves geometry. Selection uses
  `accent-soft`, with neutral Files sidebar selection as specified in
  [chrome-ui.md](chrome-ui.md). Selection must not resemble a filled card.
- Color never carries state alone. Pair it with a word, glyph, or stable
  instrument position.
- Keep normal UI at 9 px or larger and row data at 10 px or larger.
- Use the system UI font for interface and prose, system mono for technical
  values, and Commit Mono for Editor content.
- Editor bold and italic pair weight or slant with ink tinted by the theme
  syntax colours (`--ink-strong`, `--ink-emphasis`). High contrast themes
  use the button accent for syntax and links; other themes reserve it for links.
- Each theme defines `--editor-heading` and five `--syntax-*` colours in
  `themes.css`. Derived palettes keep OKLCH lightness within 0.05 and chroma
  within 0.09 to 0.12 for light themes; canonical dark ports and high contrast
  themes keep their own values. Every colour reaches 5:1 against `surface`
  (`themes.test.js`). Markdown markers use `ink-4`; the heading colour is
  the only hue on heading marks. Judge changes in
  `harness/editor-themes.html`, which mounts the real editor on one sample
  document across all themes.
- Workbench surfaces are square with one-pixel rules. Shadows and rounded
  corners are reserved for functional overlays.
- Raw ids, revisions, counters, and technical state do not belong in normal UI.

## Tokens

Tokens live in `src/shared/styles/app.css`; theme overrides live in
`themes.css`. Use semantic utilities instead of raw CSS variables.

| Family | Purpose |
|---|---|
| `bg-chrome`, `bg-chrome-mid`, `bg-chrome-high`, `bg-surface` | Shell depth |
| `text-ink` through `text-ink-4` | Text hierarchy |
| `accent`, `accent-soft` | Selection, focus, primary action |
| `add`, `rem`, `attn`, `info` | Success, failure, intervention, new information |
| `rule`, `rule-light` | Pane and row separation |

Do not invent ad-hoc gray values. Every theme must preserve these roles and
readable contrast.

Dark Contrast (`slate-contrast`) uses a near-black content canvas, bright text,
and steel-grey shell layers. Light Contrast (`light-contrast`) uses white
paper, near-black ink, pale steel shell layers, and dark drafting rules. In
both themes, secondary text reaches 7:1 on the four base surfaces; structural
rules reach 3.5:1. Row rules remain quieter. Selection, code blocks, and diff
fills have explicit colours. Syntax colours reach 7:1 on the content canvas
and 4.5:1 on these fills. Main headings, bold, and keywords use
`--color-accent`. Subheadings, functions, properties, strings, code, and
quotes use the warm secondary; numbers, types, and italic use the tertiary.
Dark Contrast pairs teal with amber and peach. Light Contrast pairs cobalt
with sienna and plum: at 7:1 on white only blue, red-orange, and magenta
hues keep high chroma, while teal, amber, and orange turn muddy. These
colours have no neutral text mixing. The terminal has an explicit ANSI
palette and a 7:1 text contrast floor, which updates when the theme changes.
Fonts, geometry, border widths, and link styles keep their existing
treatment.

## Controls

- Controls have visible hover, `focus-visible` rings, accessible names, and
  legible disabled states.
- Use a filled accent button only for the primary action in a local flow.
- Inputs use surface background, rule border, and accent focus.
- Disable automatic correction, capitalization, completion, and native spelling
  popups in every text field. Keep explicit spelling help in prose editors;
  [Editor](editor-system.md#spelling-and-automatic-text-input) owns the behavior.
- Do not use system `<select>` menus. Use [GraphSelect](../src/mimir/apps/business-graph/GraphSelect.vue)
  for dropdown fields, including fields in dialogs. It supports arrow keys,
  Home, End, Enter, Space, Escape, and Tab.
- Keep the base button reset inside `@layer base`.
- Native UI is non-selectable; authored text, code, terminal output, and input
  fields opt back into selection.
- Use live/status roles for asynchronous feedback.

## Pane chrome

Bars are sized by row, not by role, so neighbouring panes line up. The
classes live in `src/shared/styles/pane-chrome.css`, the inventory in
`src/mimir/paneChromeInventory.js`, and `PaneChrome.test.js` fails when a
listed bar sizes or colours itself. [chrome-ui.md](chrome-ui.md) owns the
full map: every bar, band, canvas, footer, and overlay, its layer, and the
rules that relate them.

## Graph and rows

- Projection rows use full-width hover and stable geometry. The Graph entry
  table has no row lines and uses 11.5 px type. Other projection rows use hairlines.
- Tools and Activities rows are 24 px in the Sidebar and rail. File rows are 28 px.
- Graph property controls are borderless at rest and gain a quiet hover wash
  and focus ring. Visible labels explain editable values. The issue composer
  uses compact bordered controls with a symbol and the current value. Empty
  controls name the property or action; accessible names include the property
  and value. Storage keeps the explicit **Save to** label.
- Graph notes are unframed document text. Dialog fields can remain boxed.
- Work rows: Board cards are 84 px `chrome-high` plates on a `chrome`
  column with a 1 px `rule-light` edge, a 2 px radius, and a 4 px gap; hover
  is `chrome-mid`. This stack is raised in every theme; `surface` is not,
  because it is the darkest layer in dracula, zenith, and synthwave. The
  cards are the one rounded workbench surface. Slots are fixed: title 13 px/600 on
  up to two lines in a fixed 36 px slot, with the owner at its top right,
  project beneath, then the due date
  and waiting reason at 11 px, and the priority control at the bottom right.
  List rows are one 12 px line in aligned columns. Due dates are words
  relative to today; overdue pairs `rem` with the word. Column and group
  headers are 12 px/700 ink on `chrome-high` over a `rule`.
- Priority glyphs: urgent is an exclamation in `rem`, high is full bars in
  ink, normal and low stay quiet in `ink-4`. No state is color-only.
- Do not add colored edge bars, gradients, meter decoration, suggestion chips,
  personas, chat-like AI surfaces, or hover transforms.

Vendor DOM from CodeMirror and xterm is styled through shared bridge CSS or
component `:deep()` rules. Terminal colors derive from theme tokens.
