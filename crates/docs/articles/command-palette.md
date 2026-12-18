The command palette finds threads, files, and commands from one search box. The session switcher flips between recent sessions without touching the mouse.

## Open the palette

Press Cmd+K, or click **Search** at the top of the sidebar. Press Cmd+K again, press Escape, or click outside to close it. The search box reads **Search sessions, commands and files…**.

![The command palette](palette-all.jpg)

Use the arrow keys to move, Enter to open the highlighted row, and Escape to close.

## Tabs

The palette has five scopes, each chip with its count: **All**, **Sessions**, **Commands**, **Files** and **Settings**. Press Cmd+1 to Cmd+5 to jump to one, Tab (**Next scope**) and Shift+Tab to step through them, or click a chip. Each scope has its own placeholder, such as **Search files…**; as you switch, the old placeholder blurs up and out while the next blurs in from below, and the chosen chip's highlight crossfades.

| Tab | Before you type | After you type |
| --- | --- | --- |
| **All** | **Recent Files**, **Quick Actions**, **Recent Threads** | Matching **Threads**, **Commands**, **Files**, and **In Files** |
| **Sessions** | **Recent Threads** | Threads matching the title, project, branch, device, or pull request |
| **Commands** | **Quick Actions** | Matching **Commands** |
| **Files** | **Recent Files** | Matching **Files** and lines **In Files** |
| **Settings** | **Go to**: **Settings** and each of its pages, such as **Settings: Appearance** | Matching settings |

Thread search includes archived threads and ignores the sidebar's project filter. File search covers the workspace of the chat you have open; type at least two characters.

## Commands

The commands include **New chat**, **New terminal**, **New project**, **Open settings**, **Open inbox**, **Open usage**, **Tasks**, and **Archive thread** for the open chat. Each row shows its shortcut when it has one. Light and dark are set in [Settings > Appearance](zeron://settings/appearance), not here.

In a chat, the palette also lists **Add action…** to create a project action, and the actions the project's `zeron.json` offers, tagged **Import**; either opens the action editor. The palette does not run actions: run them from **Actions** in the [Live state](zeron://docs/live-state) column. See [Projects](zeron://docs/projects).

Opening a thread switches to it. A child thread, such as a fork, a side chat or a thread an agent started, opens as a tab in its parent's right pane instead. Opening a file shows it in the right pane; a content match opens the file at that line.

> Drag a thread row out of the palette to drop it where a sidebar row can go, such as a split side or a composer to mention it. If the drop misses, the palette comes back.

## Session switcher

Hold Ctrl and press Tab to open the switcher: a row of cards for your sessions, most recently used first. The first press lands on the previous session. Keep holding Ctrl and press Tab again to move along (add Shift to go back), then release Ctrl to open the highlighted session. Press Escape to cancel, or click a card. A chat an agent delegated has a card only once you have looked at it.

![The Ctrl+Tab session switcher](palette-switcher.jpg)

Each card shows the last view of that session, its title, project and device, and a status: **Working**, **Asking**, **Failed**, or **Done**. When the right pane has focus, Ctrl+Tab cycles the right pane's tabs instead.

[Settings > General](zeron://settings/general) controls the switcher:

- **Session switcher shows**: every session, or only those active within a window from **1h** to **7d**. The open session and any tab that is not idle always appear, whatever the window.
- **Session switcher shows at most**: cap the number of cards at **All** or anywhere from 2 to 50.
- **Ctrl+Tab cycles tabs**: offer only the open tabs, most recently used first, instead of every session. A quick press goes back to the tab used before, and the two settings above do not apply.

## Type to focus

When no text field has focus, you can just start typing: the characters go into the composer. Cmd+V pastes there too. This works after clicking the transcript, a sidebar control, or the app rail.
