Every chat is a session in the sidebar. The sidebar shows what each agent is doing and lets you pin, rename, group, and archive sessions.

## Status

Each row shows the session's status in its top-right corner:

| Status | Meaning |
| --- | --- |
| **Working** (blue, with a timer) | The agent is running. |
| **Asking** | The agent is waiting for you: a question or an approval. With several questions it counts them, such as **Asking 1/2**. |
| **Plan ready** | The agent wrote a plan that waits for your approval. |
| **Failed** | The run ended with an error, or your message was never delivered. |
| **Done** | The run finished. |
| **Queued** (amber) | Your message is waiting to be delivered. |
| **Expired** | A side chat older than 24 hours. |

An idle session shows how long ago it was active instead. While the agent runs background work, **Working** gives way to a count such as "2 subagents · 1 shell". **Done** and **Asking** titles stay bright until you open them.

A card row carries more than the title:

- Above the title, the location: the project, or the device for a chat without one (when **Show > Location** is on).
- Below the title, the branch, after a worktree icon when the chat runs in a worktree, then the chat's changes such as **+7 −1** once Review has counted them. A side chat, a fork, or a chat that another chat opened has no row of its own, outside a group, while the chat it came from is listed, even when that chat is itself listed beside another: it is listed in that chat's **Live state** column under **Beside this thread**, and opens as a tab in its right pane. When it does have a row, a chat that another chat opened shows "↳" and the name of the chat that opened it instead (see [Agents and other threads](zeron://docs/threads)).
- On the right of that line: the pull request badge, a bot icon with the number of subagents, and a monitor icon when the chat runs on another device.
- An amber pen and a faint amber wash mean the chat has unsent text in its composer.

## Row actions

Hover a row to get its quick buttons: **Pin chat** and **Archive session**, plus **Settle** in Inbox mode. Hover longer and a card shows the session's project, device, branch, agent and model, which chat opened it, how many subagents are running, and any pull request. **Compact** rows have neither the **Pin chat** button nor the card: hovering shows only the archive button in place of the time.

Right-click a row for the full menu: **Rename**, **Add plan** (on a chat of this computer that has no plan yet), **Pin** or **Unpin**, **Settle** or **Unsettle** (in Inbox mode, on a row that is not pinned, not in a group, and not working or waiting on you), **Archive**, **Copy**, **Continue on another device…** (with more than one device in the workspace; see [Hand off a thread](zeron://docs/handoff)), and **Delete…**, which removes the session for good after you confirm. A Task lead's row also has **Collapse step threads** or **Expand step threads**. A chat that another chat opened gets only **Rename** and **Delete…**, plus **Add plan** when it is not a side chat.

**Copy** has:

- **Path**: the chat's folder, when it is known.
- **Zeron conversation link**: a `zeron://` link that opens this chat in Zeron. Its format is in [Command line and servers](zeron://docs/command-line).
- **Codex conversation link**: for Codex chats, a link that opens the conversation in the Codex app.
- **Harness session ID**: the agent's own session ID.

## Step threads

The threads a chat hands work to, the steps of its plan included, have no sidebar row of their own while that chat has one. They are listed in that chat's **Threads** tab; see [Mission](zeron://docs/mission).

Hover the lead and click the chevron at its left edge, Tab to the chevron and press Space, or use the right-click menu, to fold the steps away. A collapsed lead keeps the chevron showing and sums up its steps, for example **4 · 1 running**: the number of steps, then the most pressing of asking you, failed, or running. When a step needs you, an attention dot appears on the lead. Opening a step, from the Task's page or a link, unfolds its lead again. If you fold a lead while one of its steps is open, the lead row stays shaded to show it holds the open chat. Zeron remembers which leads you collapsed.

## Renaming

Double-click a row, or choose **Rename**. Type the new title, then press Enter or click away to save. Escape cancels.

## Pinning

Pinned sessions sit in a **Pinned** group at the top. Pin from the hover button or the right-click menu, or drag a row into the group. Drag pinned rows to reorder them, or drag one out to unpin it. You can pin up to 200 sessions. The **Pinned** header shows the count; click it to collapse the group.

## Archiving

Archive with the hover button, the right-click menu, or Cmd+Shift+A for the open session. Archived sessions move to an **Archived** group at the bottom of the sidebar; hover one and click **Unarchive** to bring it back. The group shows ten rows, then a "Show N more" row loads 25 at a time. It is hidden when **Show > Archived** is off or in Inbox mode.

[Settings > General > Archived](zeron://settings/archived) lists everything archived, with an **Unarchive** button on each row and **Delete all** to clear them permanently.

## Finding and grouping

**Search** at the top of the sidebar opens the [command palette](zeron://docs/command-palette), which searches every thread, archived ones included. Hold Cmd to see number hints on the first nine rows, and press Cmd+1 to Cmd+9 to open one.

The **…** button at the sidebar's top edge (**Sidebar view options**) changes the layout:

- **Organize**: **By device**, **By project**, **None**, or **Inbox**. The default, **None**, lists every session under one **Sessions** header; collapsing that header also takes its rows out of Cmd+1 to Cmd+9. **By device** puts this device's group first. **By project** gives each repository one group, even when it is checked out on several devices, and puts sessions without a project in **Chats** at the top.
- **Sort**: **Last updated** (the default) or **Created**. **Active first** is a separate check that combines with either and lifts every session showing a status (**Working**, **Asking**, **Failed**, or **Done**) above idle ones; it is off by default.
- **Show**: checkmarks for **Branch**, **Pull request**, **Harness**, **Project icon**, **Location**, **Project filter**, **Working**, and **Archived**. All are on by default except **Working**, which only applies in Inbox mode. Turning off **Pull request** also stops Zeron from looking up pull requests.
- **Compact**: one-line rows with a status glyph instead of cards. Off by default.
- **Create Group**: a named group you fill yourself, from any project. See Groups below.

![Sidebar view options](sidebar-view-options.jpg)

In Inbox mode, **Sort** and **Show > Archived** do nothing.

### The project filter

The filter button in the sidebar header (tooltip **Filter by project**) opens a list of your projects, with **Search projects…** at the top, **All projects** first, and **New project** at the bottom. A project with no reachable device shows a crossed-out wifi glyph. Pick a project and the session list, **Drafts**, and **Archived** show only its sessions, **By project** grouping turns into one flat list, and the button's tooltip reads **Filter:** and the project name. **Search** then reads "Search" and the project name, but the palette still searches every thread. Pick **All projects** to clear the filter; hiding the button with **Show > Project filter** clears it too. Right-click a project in the list to rename or remove it (see [Projects and worktrees](zeron://docs/projects)).

## Groups

Groups keep related sessions together, whatever project or device each belongs to: the iOS checks and the server work of one change, say. They sit under Pinned and Drafts, above the rest of your sessions, the group with the most recently active session first: a group follows its newest session. A group's header has a tree icon, a count, and its sessions hang off a line drawn down from it.

1. Open **Sidebar view options** and click **Create Group**.
2. In the **New group** dialog, type a name (**Group name**, up to 120 characters) and click **Create group**.
3. Drag sessions onto the group's header or into it. An empty group says "Drop sessions here". Drag a session out to take it out of the group.

A session is in one group at most. Sessions in a group keep the order you put them in, not activity order. Click the header to collapse the group; a collapsed group still shows a session that is working, has failed or needs you, and on the desktop the session you have open and each chat that has a group of its own. A session you opened yourself also stays while it reads **Done**, but the **Done** of a chat an agent delegated is only counted: the header shows a green check with how many have finished and not been looked at, beside the number of sessions in the group.

Hover the header for its buttons, which take the place of the two counts:

- The check (**Mark all read**) clears **Done** from every session in the group. It shows while there is one.
- The archive button (**Archive done**) archives the delegated chats that are finished, looked at or not. It leaves the chat that delegated them, and any that is working, has failed or needs you. A notice reads how many it archived, with **Undo** to bring them back.

Click its **…** (**Group options**), or right-click the header, for:

- **Pin group** or **Unpin group**: move the whole group into **Pinned**, or back.
- **Edit group**: rename it, then **Save**.
- **Mark all read** and **Archive done**: the two buttons above, each with its count, while there is something for it to do.
- **Archive all**: archive every session in it.
- **Delete**: remove the group. Its sessions go back to the regular list.

Pinning a session in a group pins its group: the group moves into **Pinned** with all its sessions, and unpinning any of them takes the group out again. A pinned session you drag into a group pins that group; a session you drag out of its group into **Pinned** leaves the group and is pinned on its own. Pinned groups sit at the top of **Pinned**; drag a pinned group's header to reorder them.

In the **Activity** view, a group sits where its newest session would be. While one of its sessions works, the group waits in **Working** with it, until a session in it needs you. Sleeping sessions stay in **Asleep** on their own.

A chat an agent starts or delegates to, on this device or another, joins the group of the chat that started it, and when that chat has no group, both go into a new group named after it. When the chat that started it already sits in another chat's group (a lead that chat opened, say), it goes into a group of its own beside that one, named after the chat that started it and folded at first. A fork does the same with the chat it came from. Such a chat then has a row of its own in the group, and a delegated one shares its lead's tab (see [Getting around](zeron://docs/getting-around)). Take it out and it stays out; delete such a group and what that chat starts next stays out too. Side chats never join groups.

Agents can organize groups too: an agent's `set_thread` tool puts chats in a group by name, making it if needed, or takes them out (see [Agents and other threads](zeron://docs/threads)).

Groups and pins follow your account in a synced workspace, and stay on this device in a local one.

## Inbox shelves

With **Organize** set to **Inbox**, the list splits into shelves: **Inbox** for open sessions, **Working** for running ones (when **Show > Working** is on), and **Settled** for sessions you are done with. Click a shelf's header to collapse it. A session with no activity for three days settles on its own; choose **Settle** from the hover button or right-click menu to do it now. Sessions that are working or waiting for you never settle. On a settled row, the hover button **Un-settle** takes the place of Archive and brings it back to **Inbox**.

![Sidebar in Inbox mode with the Working and Settled shelves open](sidebar-inbox-shelves.jpg)

**Settled** rows are slim one-liners: the shelf shows ten, then a "Show N more" row loads 25 at a time. The **Archived** group is hidden in this mode.

> Unsent drafts wait in a **Drafts** group under Pinned. See [Start a new chat](zeron://docs/new-chat).
