import { describe, expect, it, vi } from 'vitest'
import { buildNativeEditorMenuItems } from './nativeMenu.js'

describe('native Editor menu', () => {
  it('routes both native tab shortcuts through the focused-panel action', async () => {
    const cycleTab = vi.fn()
    const menu = buildNativeEditorMenuItems([], { cycleTab })
    const windowMenu = menu.find(entry => entry.text === 'Window')
    for (const [id, key, direction] of [['previous', 'ArrowLeft', -1], ['next', 'ArrowRight', 1]]) {
      const command = windowMenu.items.find(entry => entry.id === `editor:${id}-tab`)
      expect(command?.accelerator).toBe(`Alt+CmdOrCtrl+${key}`)
      command.action()
      await Promise.resolve()
      expect(cycleTab).toHaveBeenLastCalledWith(direction)
    }
  })

  it('bridges the macOS Go to accelerator to the embedded Workbench', async () => {
    const openQuickOpen = vi.fn()
    const menu = buildNativeEditorMenuItems([], { openQuickOpen })
    const fileMenu = menu.find((entry) => entry.text === 'File')
    const goToItem = fileMenu.items.find((entry) => entry.id === 'workbench:go-to')

    expect(goToItem.accelerator).toBe('CmdOrCtrl+P')
    goToItem.action()
    await Promise.resolve()
    await Promise.resolve()
    expect(openQuickOpen).toHaveBeenCalledTimes(1)
  })

  it('delegates the macOS close accelerator through the supplied focus-aware action', async () => {
    const closeTab = vi.fn()
    const menu = buildNativeEditorMenuItems([], { closeTab })
    const fileMenu = menu.find((entry) => entry.text === 'File')
    const closeItem = fileMenu.items.find((entry) => entry.id === 'editor:close-tab')

    expect(closeItem.accelerator).toBe('CmdOrCtrl+W')
    closeItem.action()
    await Promise.resolve()
    await Promise.resolve()
    expect(closeTab).toHaveBeenCalledTimes(1)
  })

  it('routes Quit through the asynchronous Editor close guard', async () => {
    const quit = vi.fn()
    const menu = buildNativeEditorMenuItems([], { quit })
    const appMenu = menu.find((entry) => entry.text === 'Mimir')
    const quitItem = appMenu.items.find((entry) => entry.id === 'editor:quit')

    expect(quitItem.accelerator).toBe('CmdOrCtrl+Q')
    quitItem.action()
    await Promise.resolve()
    await Promise.resolve()
    expect(quit).toHaveBeenCalledTimes(1)
  })

  it('opens the Updates settings section from the application menu', async () => {
    const openUpdates = vi.fn()
    const menu = buildNativeEditorMenuItems([], { openUpdates })
    const appMenu = menu.find((entry) => entry.text === 'Mimir')
    const updateItem = appMenu.items.find((entry) => entry.id === 'editor:check-updates')

    updateItem.action()
    await Promise.resolve()
    await Promise.resolve()
    expect(openUpdates).toHaveBeenCalledTimes(1)
  })
})
