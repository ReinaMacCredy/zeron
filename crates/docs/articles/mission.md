A mission is a chat that hands work out. Each piece it hands out runs on a thread: an agent of its own, on its own chat, that reports back to the chat that started it. The chat that hands the work out is the lead. You keep talking to the lead, and the **Threads** tab beside it shows every thread and where it stands.

A chat becomes a lead the moment its agent delegates a task, writes a plan, or starts another chat. Ask for that in your own words, or turn on **Mission** in the composer.

![A lead chat and its Threads tab on Waiting on you: twelve numbered verify threads folded into one row, opened, with two of them picked](mission-threads.jpg)

## Ask for it

Ask in your own words:

- "Split this into steps, show me the plan, then run it."
- "Hand the test fix to a worker and keep going on the export."
- "Run these four changes in parallel and review each one before you report."

The agent hands work out with `create_chat` and plans with `plan`; see [Delegation and subagents](zeron://docs/delegation) for how a child is started, which agent and model it runs on, and what it may do.

## Mission in the composer

Choose **Mission** under **Mode** in the composer's **+** menu, or press **⇧⇥** (Shift+Tab) until it shows, to turn Mission on. While Mission is on, a **Mission** token with a **×** sits at the start of the draft; click the **×** (**Back to One**), or step on with **⇧⇥**, to turn Mission off. With **Mission** on, every message you type starts a mission turn: the agent writes a plan before it does anything else, and the steps run on threads. The composer takes the accent ring, and until the chat has a plan the send button reads **Start mission**.

A row of options opens above the composer's controls while Mission is on:

- **Agents**: **By role** sends each step where its role says (see [Routing](zeron://docs/routing)); **Same as this chat** runs every step on this chat's agent and model.
- **Approve**: **before it runs** holds the plan until you approve it; **not needed** lets the lead start the steps as soon as the plan is written.

Mission stays on for the chat until you turn it off, and each chat has its own. A `/` command you type is not a mission turn. Messages the lead gets from its threads, and the note it gets when you approve or edit the plan, never ask for a new plan.

Mission and **Plan** are modes of their own, so one turns the other off: Plan is the agent's native read-only planning, Mission is Zeron's plan with steps on threads. Mission is not offered where a chat cannot lead: a side chat, a thread's own composer, and a chat whose `plan` or `create_chat` tool is off.

## The Threads tab

**Threads** is the first tab of the right panel. Open it with the **Threads** button in the titlebar, or with the **N Working** pill above the composer, which counts the threads that are running:

- with one thread running, the pill opens that thread in the tab, and a second click hides the panel;
- with 2 to 6 running, it opens a small menu, **N threads working**, that lists them with how long ago each changed; click one to open it, or **Show in Threads** for the list;
- with more, it opens the list on the **Working** chip.

The tab's head reads the number of threads and has a **Find a thread** field that keeps the threads whose titles hold what you type. Under it, a row of chips shows one group at a time, each with its count:

| Chip | Holds |
| --- | --- |
| **Working** | Threads whose agent is running |
| **Waiting on you** | Threads that stopped on a question, and threads that failed |
| **Ready for review** | Threads that finished a run and wait for someone to look at the result |
| **Planned** | Steps of the plan that have not started; the chip shows only while there are some |
| **Done** | Threads marked done, and steps that were skipped or cancelled |

The tab opens on the first chip that has threads, in the order **Waiting on you**, **Ready for review**, **Working**, **Planned**, **Done**, and keeps the chip you click for that chat. A chip with nothing in it reads **No threads here.**

Each row is one line: the thread's state, its title, the last thing it said, how long ago it changed, and its agent's mark. A row in **Waiting on you** shows the question it asks. A step of the plan carries its number. The list shows 50 rows, then **Show N more**.

Three or more threads whose titles differ only by a number at the end, such as **Translate guides: verify batch 01** to **batch 60**, fold into one row: the shared title, how many there are, a bar colored by their states, and how long ago the newest changed. Click it to open the fold; it shows 10 threads, then **Show N more**.

A chat the lead watches with `watch_threads` is listed too, as a **Peer** row marked **read-only**. The agent's built-in subagents are not threads: they stay on the composer's agents pill and its roster.

With no threads yet, the tab reads **No threads yet. Hand work out in this chat and each piece becomes a thread.**

## Act on several threads at once

Hover a row and tick the box that takes the place of its state, or click **Select all** at the top of the chip. While any row is picked, clicking a row picks it or lets it go, and a bar at the foot of the tab reads **N selected** with:

- **Mark done**, which moves the picked threads and steps to **Done**
- **Stop**, for picked threads that are working or waiting on you
- **Archive**
- **Clear**, which lets them all go

Switching chips also lets the picked rows go. A **Peer** row cannot be picked.

## Open a thread

Click a row and the thread opens inside the tab: its transcript, and its own composer, **Message this thread…**, so you can talk to that agent directly. The lead is told what you wrote. A thread that waits on you shows **Waiting on you:** and its question above the transcript.

**Back to threads** returns to the list, and the lead's chat stays beside it the whole time. A thread's chip in the lead's transcript opens the same view.

Right-click a row, or use its **…** button, for:

- **Open thread**
- **Stop**, while it is working
- **Archive**
- **Mark done**, which moves it to **Done**, and **Reopen**, which brings it back
- **Skip**, for a step that has not run
- **Run again**, for a step that failed or was stopped

## A plan

When the work has several parts, the lead writes a plan: an overview and a list of steps, each with a title, a brief, the role that decides where it runs, and usually the model and effort the lead chose from the [model notes](zeron://docs/routing) (see [Routing](zeron://docs/routing)). The plan arrives in the lead's transcript as a card, **Plan · 5 steps**, with the overview and the numbered steps.

![A plan card waiting for approval, and the Plan bar above the Planned steps](mission-plan.jpg)

Nothing runs until you approve. While the plan waits:

- the card has **Edit plan** and **Approve and run**;
- the **Plan** bar at the top of the Threads tab, under the **Planned** chip, reads **Waiting for your approval. No step of this plan has started.**, with **Edit** and **Approve**;
- the **Waiting** pill above the composer counts it, here as **Approve the plan** and in every other chat, where its card shows the steps with **Approve** and **Dismiss**. **Dismiss** takes the plan out of the pill on this Mac and approves nothing: it keeps waiting in the Threads tab, and shows in the pill again if the lead rewrites it.

After you approve, the card reads **Approved**, the lead starts the steps, and each step moves from **Planned** to **Working** as its thread starts. The **Plan** bar counts the steps that are done, such as **Plan 2/5**.

A step is done only when it is marked done, by the lead or by you; a thread that merely finished a run waits in **Ready for review**. A chat has one plan, and the lead can add steps to it as the work goes on.

## Edit the plan

Click **Edit** on the **Plan** bar, or **Edit plan** on the card. The editor opens in the Threads tab, so the lead's chat stays in view.

![The plan editor in the Threads tab](mission-plan-edit.jpg)

- **Overview** is the text every step is read against.
- Under **Steps**, drag a step by its grip to reorder it, type in its title to rename it, pick its role from the menu under the title, click the chevron to edit its brief, and click **×** to remove it. **Add step** adds one at the end.
- The model chip beside the role picks the agent, model and reasoning a step runs on, ahead of its role's route; **Default model** in the role menu hands it back to the route, or to the lead's agent. A started step shows the model its thread runs on.
- A step that has started shows its state in place of the grip. It keeps its place and cannot be removed, and a change to its brief is sent to its thread.
- Images on the overview and on a step stay with them when you save.

The foot counts your changes. **Save** applies them in one go and tells the lead what changed; **Cancel** asks before it discards them.

## How the lead hears back

- When a thread finishes a run, fails, or is stopped, Zeron tells the lead, with the thread's final reply. The lead does not have to wait or poll.
- When a thread stops on a question, the lead is woken with it and answers when the answer follows from the task. Anything else waits for you: in the thread, in **Waiting on you**, and in the **Waiting** pill.
- When you write to a thread yourself, the lead gets a note that quotes you.

## Limits

One setting caps what a lead has running at once: **Delegated tasks per chat** in [Settings > Agents > Routing](zeron://settings/routing), 8 by default. It counts delegated tasks, steps of the plan, and chats the lead started that are still working. **Delegation depth** caps how many levels of threads may nest. A lead at the limit is told so, and the step it tried to start stays in **Planned** until it tries again.

## Missions and Tasks

A task on the [Tasks](zeron://docs/tasks) page is a to-do. Start it with **Plan first** on its card and its chat writes a plan before it does anything; the task then shows that chat's progress, such as **2/5**, and sits in **Needs you** while the plan waits for approval or a step asks or fails. Marking the task done is still yours.
