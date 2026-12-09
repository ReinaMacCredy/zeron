Zeron's interface is Luau code in `apps/zgx/ui`. You can run your own copy of it in the window you already use: a branch you are working on, a fork, or a change an agent is making, with your chats, projects and agents left as they are.

## Use a custom interface

1. Choose **View → Use Custom Interface…**. On Windows and Linux, open the command palette and run **Use Custom Interface…**.
2. Pick a folder: a checkout of Zeron, its `apps/zgx` folder, or `apps/zgx/ui` itself. Zeron looks for `app.luau` in it; a folder without one is refused.
3. Read the warning and choose **OK**. The window switches to that folder at once, without restarting.

From then on, every file you save in the folder shows in the window as you save it, the way Zeron's own interface reloads while it is being built. **View** lists the folder you are running.

## Go back

- **View → Use Built-in Interface**, or the same command in the palette.
- **Use Zeron v3** in **View**, or **Command-Option-Shift-Home** (**Ctrl+Alt+Shift+Home** on Windows and Linux), which also works when the window is blank.
- Hold **Option** (**Alt** on Windows and Linux) as Zeron opens.

When the folder's interface hits an error, a notice names the error and offers **Use built-in interface**. Fix the file and save, and the window picks it up.

The last three ways put the folder away, so you choose it again to use it. A folder that closes Zeron twice as it opens is put away the same way, and Zeron says so when it opens. A folder deleted and made again at the same path, such as a worktree you removed and added back, is not run until you choose it again.

## What it can reach

A custom interface runs with everything Zeron's own interface has: your chats and files, your agents, and commands run with your permissions. Use only code you trust. Some parts always come from Zeron's own copy: permission windows for plugins and templates, the built-in plugins, and Zeron's templates. A template you chose still lays over the custom interface.

The folder's code must match this version of Zeron. A checkout much newer or older than the app can call things this version does not have; the error notice shows where.
