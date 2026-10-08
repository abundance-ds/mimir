// The six valid layouts share one header expansion policy.
export function paneControls(layout, pane) {
  const visible = layout[pane].state === 'expanded'
  return {
    expanded: visible && layout[pane === 'activity' ? 'editor' : 'activity'].state === 'rail',
  }
}
