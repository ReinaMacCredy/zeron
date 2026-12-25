Every chat is a session in the sidebar. The sidebar shows what each agent is doing and lets you pin, rename, group, and archive sessions.

## Status

Each chat is one line: a mark, the title, and how long ago it was active. The mark is the agent's until the chat has something to say:

| Mark | Meaning |
| --- | --- |
| Small moving figure | The agent is running. Each agent has its own kind of figure (a grid, a ring, a globe, a changing shape or soft drops; past five agents they repeat), and each chat one of the kind, the same on its tab. |
| Grey figure, moving slowly | The chat is only waiting for chats it handed work to. |
| Question | The agent is waiting for you: a question, an approval or a plan. |
| Red cross | The run ended with an error, or your message was never delivered. |
| Green check mark, title in bold | The run finished and you have not looked at it yet. |
| Amber pen | The chat has unsent text in its composer. |

A chat that waits on you or failed has a second line that says why.

A chat that handed work to other chats shows how many, with an arrow. Click the arrow to list them under it. A chat on another device wears that device's mark.

## Row actions

Hover a finished chat for **Mark done** and **Archive**. Mark done says you are through with it: its title fades and it stays where it is. A chat that is working or waiting on you has neither button.

Hover longer and a card shows the chat's project, device, branch, agent and model, which chat opened it, how many subagents are running, and any pull request.

Right-click a row for the full menu: **Rename**, **Pin** or **Unpin**, **Archive**, **Mark done** or **Not done**, **Copy**, **Move to** (a group), **Continue on another device…** (with more than one device in the workspace; see [Hand off a thread](zeron://docs/handoff)), and **Delete…**, which removes the session for good after you confirm. A thread that goes with another chat has no **Pin**, **Mark done** or **Move to**; keep it in the sidebar first.

**Copy** has:

- **Path**: the chat's folder, when it is known.
- **Zeron conversation link**: a `zeron://` link that opens this chat in Zeron. Its format is in [Command line and servers](zeron://docs/command-line).
- **Codex conversation link**: for Codex chats, a link that opens the conversation in the Codex app.
- **Harness session ID**: the agent's own session ID.

## Chats a chat handed work to

A chat that delegates work, the steps of its plan included, keeps those chats under it, folded until you click the arrow at the end of its row. The list shows the ones that need you, are working or finished last, and the last line opens the rest in that chat's **Threads**; see [Mission](zeron://docs/mission). Zeron archives a finished one by itself once the chat that asked for it has read its report.

## Renaming

Double-click a row, or choose **Rename**. Type the new title, then press Enter or click away to save. Escape cancels.

## Pinning

Pinned sessions sit in a **Pinned** group at the top. Pin from the right-click menu, or drag a row into the group. Drag pinned rows to reorder them, or drag one out to unpin it. You can pin up to 200 sessions. The **Pinned** header shows the count; click it to collapse the group.

## Archiving

Archive with the hover button, the right-click menu, or Cmd+Shift+A for the open session. Archived sessions move to an **Archived** group at the bottom of the sidebar; hover one and click **Unarchive** to bring it back. The group shows ten rows, then a "Show N more" row loads 25 at a time. It is hidden when **Show > Archived** is off or in Inbox mode.

[Settings > General > Archived](zeron://settings/archived) lists everything archived, with an **Unarchive** button on each row and **Delete all** to clear them permanently.

## Finding and grouping

**Search** in the app rail opens the [command palette](zeron://docs/command-palette), which searches every thread, archived ones included. Hold Cmd to see number hints on the first nine rows, and press Cmd+1 to Cmd+9 to open one.

The **…** button at the sidebar's top edge (**Sidebar view options**) changes the layout:

- **Organize**: **By device**, **By project**, **None**, or **Inbox**. The default, **None**, lists every session under one **Sessions** header, or, once you have groups, those in none of them under **Not in a group**. Collapsing a header also takes its rows out of Cmd+1 to Cmd+9. **By device** puts this device's group first. **By project** gives each repository one group, even when it is checked out on several devices, and puts sessions without a project in **Chats** at the top.
- **Sort**: **Last updated** (the default) or **Created**. **Active first** is a separate check that combines with either and lifts every session showing a status (**Working**, **Asking**, **Failed**, or **Done**) above idle ones; it is off by default.
- **Show**: checkmarks for **Pull request** (each chat's pull request number; off by default), **Active when collapsed** (a folded group keeps showing its chats at work; off by default), **Project filter**, **Working** (Inbox mode only), **Archived** and **Empty projects**.
- **New group**: a named group you fill yourself, from any project. See Groups below.

![Sidebar view options](sidebar-view-options.jpg)

In Inbox mode, **Sort** and **Show > Archived** do nothing.

### The project filter

The filter button in the sidebar header (tooltip **Filter by project**) opens a list of your projects, with **Search projects…** at the top, **All projects** first, and **New project** at the bottom. A project with no reachable device shows a crossed-out wifi glyph. Pick a project and the session list, **Drafts**, and **Archived** show only its sessions, **By project** grouping turns into one flat list, and the button's tooltip reads **Filter:** and the project name. **Search** then reads "Search" and the project name, but the palette still searches every thread. Pick **All projects** to clear the filter; hiding the button with **Show > Project filter** clears it too. Right-click a project in the list to rename or remove it (see [Projects and worktrees](zeron://docs/projects)).

## Groups

Groups keep related sessions together, whatever project or device each belongs to: the iOS checks and the server work of one change, say. Each group is a block of its own, under Pinned and Drafts, in the order you put them; chats in none of them are listed last, under **Not in a group**.

1. Click **New group** in the sidebar's header, or in **Sidebar view options**.
2. Type its name and press Enter.
3. Drag sessions onto the group's header or into it. An empty group says "Drop chats here". Drag a session out to take it out of the group.

A session is in one group at most. Sessions in a group keep the order you put them in, not activity order. Click the header to fold the group. A folded group shows its most pressing state: a chat that asks you, one that failed, one at work, or one that is done and not read.

Hover the header for **New chat in this group**, **Mark done** (every finished chat in it) and **Archive** (every finished chat in it, never one that is working, failed or asking, with **Undo**).

Right-click the header for **Rename**, **Move to top**, **Mark all read**, **Archive all threads** and **Ungroup**, which removes the group and keeps its chats.

### Clearing a group

**Archive all threads** archives every thread in the group, with the threads under them, and the group goes. A chat that has its own threads under it has **Archive all but main** in its right-click menu instead: they are archived, and the chat itself stays as a single row. The number beside the entry says how many threads it takes. It happens at once, and **Undo** brings the threads and the group back.

If some of the threads still work, Zeron asks first. **Archive 6, Keep 2 Working** takes the others and leaves the group with those two; **Stop 2 and Archive All 8** stops them. The next thread a cleared chat starts makes its group again. After **Ungroup**, or **Delete Group** on your phone, it does not.

Pinning a session in a group pins its group: the group moves into **Pinned** with all its sessions, and unpinning any of them takes the group out again. A pinned session you drag into a group pins that group; a session you drag out of its group into **Pinned** leaves the group and is pinned on its own. Pinned groups sit at the top of **Pinned**; drag a pinned group's header to reorder them.

In the **Activity** view, a group sits where its newest session would be. While one of its sessions works, the group waits in **Working** with it, until a session in it needs you. Sleeping sessions stay in **Asleep** on their own.

A chat an agent starts or delegates to, on this device or another, joins the group of the chat that started it, and when that chat has no group, both go into a new group named after it. When the chat that started it already sits in another chat's group (a lead that chat opened, say), it goes into a group of its own beside that one, named after the chat that started it and folded at first. A fork does the same with the chat it came from. Such a chat then has a row of its own in the group, and a delegated one shares its lead's tab (see [Getting around](zeron://docs/getting-around)). Take it out and it stays out; delete such a group and what that chat starts next stays out too. A thread you started from a chat joins its group only when you keep it in the sidebar.

Agents can organize groups too: an agent's `set_thread` tool puts chats in a group by name, making it if needed, or takes them out (see [Agents and other threads](zeron://docs/threads)).

Groups and pins follow your account in a synced workspace, and stay on this device in a local one.

## Inbox shelves

With **Organize** set to **Inbox**, the list has the same shelves in the same order on your computer and on your phone: **Pinned**, **Working** for running sessions (unless **Show > Working** is off), **Inbox** for open ones, and **Settled** for those you are done with. Click a shelf's header to collapse it.

Groups stand on the shelves too. A group, or a chat with threads under it, is in **Working** while one of them runs and in **Inbox** otherwise; if one of them asks you something, it stays in **Inbox** until you answer. On a shelf, your own groups come first, in the order you put them.

A session with no activity for three days goes to **Settled** on its own; choose **Mark done** from the hover button or right-click menu to do it now. Sessions that are working or waiting for you never do. On a settled row, **Not done** in the right-click menu brings it back to **Inbox**.

![Sidebar in Inbox mode with the Settled shelf open](sidebar-inbox-shelves.jpg)

The **Settled** shelf shows ten, then a "Show N more" row loads 25 at a time. **Archive all** on its header archives the whole shelf, the rows not shown yet included, and has **Undo**. A settled session with a thread still running under it stays. The **Archived** group is hidden in this mode.

> Unsent drafts wait in a **Drafts** group under Pinned. See [Start a new chat](zeron://docs/new-chat).
