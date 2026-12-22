An agent can hand part of its work to a child agent on any agent and model you have installed, not only its own. A Claude Code chat can hand a task to Codex, Grok, OpenCode or an ACP agent, and a Codex chat can hand one to Claude Code. Zeron shows each child in the transcript and in the **Live state** column next to the chat, under **Beside this thread**, so you can follow or stop it.

## Ask for a delegated task

Ask in your own words, and name the agent and model you want when it matters:

- "Delegate the security audit to Codex."
- "Have Grok review this diff while you keep going."
- "Run the migration with a Claude Code child on its strongest model, and wait for it."

Without a name, the child runs where [Settings > Agents > Routing](zeron://settings/routing) sends its role, or, when that role is **Off**, on this chat's agent, model and reasoning level. The agent gives each child a role: **worker** to write and change code, **validator** to review and test, **research** to read and report, **design** to shape an approach, or **general**. See [Routing](zeron://docs/routing).

The agent looks up what it can use with Zeron's `orchestrator_capabilities` tool: every agent installed and turned on in [Settings > Providers](zeron://settings/providers), with its models from the same list as the model picker, your agent profiles, and the limits below. For each agent it lists the models in use and the first eight, says how many it left out, and searches the rest when the agent asks for one by name; any model in the list can be used. An agent that is not installed or is turned off cannot run a child. Each model comes with its one-line note from [Settings > Agents > Routing](zeron://settings/routing), so the agent can pick the cheapest model and effort that fits the task rather than its own. When the agent picks another agent without naming a model, the child gets that agent's default model; a model that agent does not offer is refused.

For work on its own agent and model, an agent such as Claude Code may still use its built-in subagents. It uses a Zeron child for another agent, for a model its own subagents cannot run, or when you ask for one.

The child starts with only the task the agent writes for it, not this chat's history, and works in this chat's project and folder. It runs at this chat's access mode or a lower one, never higher, and keeps off every tool this chat has off.

## How an agent splits work

Zeron gives agents the same rules for when a child is worth it, by the shape of the job, in the reply of orchestrator_capabilities and in a Bot's instructions. One connected job, parts that share files or build on each other included, the agent does itself. Parts that touch different files and need nothing from each other get one child each, unless a few quick edits finish all of it. A job a command scores, such as tests or a benchmark, the agent tries itself first; if its second version still fails the command or misses your target, three children do the same job at once, each in its own worktree, and the agent keeps the best. A design you ask for and will build on, with nothing to check it against, gets three proposals from different models, ranked by three fresh children that do not know who wrote which. A change that is more than a small fix and that no test proves is read by one fresh child on another agent; a large change gets four reviewers at once, each with one job, for at most two rounds. A child does the job it was given itself and does not split it further. Which shape a job has is the agent's call: name the way you want in your own words and it follows you.

## A child in its own worktree

When children do the same job side by side, the agent starts each with `create_chat` and `worktree: true`. Zeron makes a new git worktree of the folder's repository for that child, on its own `zeron/<name>` branch off the folder's last commit, and the child works there. Changes you have not committed and files git does not track, such as installed dependencies or a `.env`, are not in it. The agent is told each child's folder and branch, so it can run a check there and merge the branch it keeps. Zeron does not remove these worktrees or their branches: delete the ones you no longer need. A worktree is made only for a child on this device, in a folder that is a git repository with a commit.

## A child on another device

With more than one device in your workspace, an agent can start a child on another of them: it passes `device` to `create_chat`, or to `create_thread` for a chat of its own standing. `list_devices` tells it what each device has: its system, the toolchains installed there with their versions, which agents are installed and signed in, the projects it keeps, and whether it takes work at all.

The code goes along. Before the child exists, Zeron sends this chat's folder to that device: its branch, the commits you have not pushed, your uncommitted changes and the new files git does not ignore. A device that never had the project clones it first, from the repository's remotes or, when none answers, from this device, and keeps it as one of its projects under Zeron's own folder. The child starts in the project's main folder there when that folder is clean and no chat is using it, so its build output is already warm, and in a new worktree otherwise.

Before a launch like this, the agent can check where the chat would land with `preview_launch`. Given the same device, project, folder, agent and model, it answers with the device and whether it is online and takes work, the project and exact folder, the model, and whether this chat's folder would be sent there. It starts nothing and sends nothing. A device or project name that fits none or several, a device that does not answer or takes no work, a folder that does not exist, and a model that device's agent does not list come back as errors there, so the agent learns the place is wrong before anything runs instead of landing somewhere else.

If the device has stopped accepting work, does not have the agent installed, or the agent is not signed in there, the call is refused with that reason and no chat is made.

When the child settles, its work comes back to this device as a branch named `zeron/<device>/<branch>`, and the message that wakes the agent names it. The branch is not merged and not checked out, and this chat's folder is not touched: the agent reads it with git and merges what it wants. For a chat it opened with `create_thread`, the agent calls `fetch_work` to bring the work back; calling it again moves the same branch forward. If the device cannot be reached when the child settles, the wake says the work could not be brought back, and `fetch_work` tries again.

The folder on the other device stays as the child left it until the child's chat is archived, so a later message to the child carries on in the same place. Archiving the chat brings its work back once more, removes its worktree, or puts a borrowed main folder back on the branch it was on.

A child on another device is a delegated task like one on this device, in either direction (a chat on a Windows PC delegates to a Mac the same way): `task_status` shows how its work stands, `list_threads` names the chat that delegated it, and its `report_progress` notes reach the agent's `task_status`, though they wake nobody across devices.

No code travels when the agent names a `project` or a folder on that device, or when the device runs an older Zeron or is a Cloud machine: the child then works on that device's own copy, as before, and the result says so.

## Run a command on another device

`run_on_device` runs one command on another of your devices without moving the chat: a Windows build from a chat on a Mac, or a long test run on a faster machine. Zeron first syncs this chat's folder to a copy it keeps on that device, uncommitted changes included, then runs the command there and returns its output and exit code. The copy stays between calls, so files git ignores, such as build output, survive and the next build is incremental.

A command runs for up to 10 minutes; a longer one is started in the background. The agent can end its turn while it runs: the chat reads as waiting, and Zeron wakes it once when the command ends, with the exit code and the end of the output. It is also woken when Zeron restarts on that device, which ends the command, or when the device has been out of reach for 10 minutes. **Stop waiting** in the chat's menu takes the wait back and leaves the command running. Files the command changed stay in the copy, and the agent can ask for them back as a branch. The tool works only in a chat at **Full access**.


## Forward your message

When your message is itself the task, the agent can forward it instead of writing its own version: `create_chat` with `forward: true`. The child gets your last message in this chat word for word, with the files you attached. In the child's transcript it shows as your own bubble under **Forwarded by** and the name of the chat that forwarded it; a click on the name opens that chat. Anything the agent adds shows as a note between that line and your bubble, so you can tell its words from yours.

A message is forwarded only to a child on this device, since attached files stay here. An answer you gave to an agent's question is not forwarded; the message before it is. In a chat a schedule opened, the last message may be the schedule's prompt, and that is what gets forwarded. On iPhone the forwarded bubble shows **Forwarded by** and the chat's name, without the note.

## Pick a profile

When you have [agent profiles](zeron://docs/agent-profiles), the agent reads each one's **When to use** note and can start the child on the profile that fits. The child then runs on that profile's agent, model, reasoning, model options and instructions, with the profile's tools turned off as well. The profile's mode applies only when it is no higher than this chat's. Without a profile, the child never gets this chat's instructions.

A clear **When to use** note, such as "Security reviews of Rust code", is what lets an agent pick the right profile without being told.

## In the background or waiting

A child always runs in the background. The agent gets the task's id and carries on, or ends its turn: its chat then reads **Waiting** and Zeron wakes it once with the results, children that settle within a moment of each other in one message. With `wake: "all"` the agent is woken once, when every child its turn started has settled. A child working on another of your devices (`device`) is watched the same way; while that device can't be reached the task reads **unreachable**, never failed. A wake cut off by a restart is sent again. To start several children at once the agent calls `create_chats`, which starts its requests together.

If the parent is in the middle of a turn when a child settles, the result waits for that turn to end. When the parent is a mission lead, the wake also names the plan step each child ran and what to do next.

When the agent needs the result before it can go on, it can wait for the child instead: up to 10 minutes by default, 30 at most. If that time runs out, the child keeps running and the parent's agent is woken when the result is ready.

Stopping the parent ends its own turn only: its children keep running, on every device, and their results still wake it. A result that was already back when you pressed Stop waits for your next message, or for the next child to finish. To stop the children too, right-click the waiting parent in the sidebar and choose **Stop subagents**, or use **Stop all** (see **Stop agents** below). Archiving the parent stops its running children on every device, and their results no longer wake it.

## Delegated task chips

When an agent delegates, the transcript shows a row for each child with its title, agent and device, and how it stands now: running, waiting, completed, failed or stopped. Click it to open the child. A child on another device shows that device as a chip, with **Working**, **Finished** or **Failed** beside it. Once its work came back, the row also shows the branch as a chip and **View diff**, which opens what the child changed in the Git panel. If the work could not be brought back, the row reads **Its work didn't come back:** and the reason. Chats from before this keep their chips, with the child's agent, title, model and status, and **Open subagent** on their finished rows.

Messages a delegated thread sends back while it works are grouped: consecutive messages from one thread are one card in the parent's transcript, with the thread's title, its model, a live dot or its outcome, and the newest message's first two lines. Click the card's header to read every message in order, or its title to open the thread.

![A delegated task's finished row with Open subagent](delegation-finished.jpg)

Click the chip to open the child chat as a tab in the right pane, with an **Agent** badge; clicking the chip again, or the child's row in the **Live state** column, brings back the same tab. The chip of a child that is open in the pane has an accent border. The tab has its own composer, so you can talk to the child directly. A line above that composer reads **Subagent of** the parent chat, with **Open parent** to jump back. A delegated chat has a row in the sidebar group of its parent chat (see [Sessions in the sidebar](zeron://docs/sessions-sidebar)); taken out of the group, it has no row while its parent chat is listed, and you find it in the parent's **Live state** column.

Built-in subagents of agents such as Claude Code get a chip too; it opens the subagent's transcript as a tab in the right pane. The tab is for reading, except that a Claude Code subagent started in the background takes messages while it runs: see **Message a running subagent** below.

## When a child asks

A child can stop on a question or on a tool approval. After a few seconds, and once the parent is not in the middle of a turn, Zeron wakes the parent's agent with the question, its options and its request id, even when the parent is waiting for that child.

The parent's agent answers with Zeron's `respond_to_input` tool when the answer follows from the task or from an earlier decision. It can grant a tool approval only when the parent chat runs at **Full access**. Anything else, and anything only you can decide, it asks you or leaves to you. Computer use consent is always yours to give.

The question waits for you as well, so you can answer it yourself. If you answer first, the parent's agent finds nothing left to answer. See [When an agent asks](zeron://docs/agent-questions).

## When you write to a child

You can talk to a child yourself in its tab. When you send a message to a delegated task that is still running, its parent's agent gets a note that names the child and quotes what you wrote, so it knows the child's plan may have changed. A step of a plan is a delegated task too (see [Mission](zeron://docs/mission)), so its lead gets the same note. The note is only news: it does not change the child's result, and the parent's agent does not need to answer it. A thread another chat merely opened with `create_thread` sends no note.

## Message a running subagent

While a Claude Code subagent that was started in the background is running, its tab has a **Message this agent** box under the transcript. Type and press Enter, or click the send button. Zeron asks the chat's agent, the lead, to pass your words on to the subagent word for word, and the subagent reads them at its next step. The line under the box says what it costs: **Goes through the lead: one lead turn per message.**

- Your words show in the subagent's tab at once, with **Sending through the lead**. When the lead has passed them on, the caption reads **Sent through the lead · arrives at its next step**, and then **Sent through the lead** once the subagent has gone on.
- While the lead is in the middle of a turn, the message waits in the lead's queue and the tab reads **Waiting for the lead to finish its step**. In the queue the row shows your words; you can remove it there, but not edit it.
- In the lead's conversation the message is one line: **You to**, the subagent's title, and your words. What the lead says about it follows as usual.
- **Not sent** means the lead's turn ended without passing the message on, Claude Code refused the lead's send, Zeron restarted before the message reached the subagent, or you removed it from the queue. Its words stay with it so you can send them again, and when Zeron turns it down while the box is empty they go back into the box. When Zeron turns the message down itself, the reason shows under **Not sent**, such as **This agent had already finished.**
- After you stop the lead, a message to the subagent still goes when the lead's queue is empty. With other messages held in that queue it reads **Not sent** with **The lead's queue is paused: send or remove its messages first.**
- When the subagent finishes, the box gives way to **This agent has finished. Message the lead to change what it did.** Words left in the box show above that line as **Not sent**.

There is no box for a subagent that holds the lead's turn (one not started in the background), for subagents of other agents, for subagents that were already running when you updated Zeron, or in a chat you continued on another device.

## Check on or stop a task

With Zeron's `task_status` tool, the agent lists the tasks it delegated, newest first, or reads one: where it stands, on which device, and whether that device can be reached now: still working, waiting on children of its own, or done, with the child's final result, or the error when it failed. It can read a task another chat delegated too, without affecting that chat.

`cancel_task` stops a running child, and its result no longer wakes the agent. A result the child already finished stays readable. `resume_task` starts a stopped child again in its own chat, as the Resume button does: the task reads running again, and its result wakes the agent again. It takes only this chat's own children, and refuses one that finished; `send_message_to_thread` gives a finished child more work. A message the agent sends its own child is that child's next instruction, as if its user wrote it, and it also picks up a stopped task again.

## The Live state column

The **Live state** column on the right of a chat has three sections: **Workspace**, **Beside this thread** and **Actions**. **Beside this thread** lists the chat's children, with a count of running agents in its header, such as **Beside this thread · 2 agents running**. Running agents come first. Each row shows the agent's icon and its task. A running row shows its elapsed time; a failed one reads **Failed**, and one that was stopped reads **Stopped**. Finished agents fold under **Previous agents**. Side chats, forks and threads an agent started follow, then background shells. Click any row to open that child as a tab in the right pane; the row of the open one reads **Open**. A thread an agent started opens as a chat of its own.

The chevron at the top folds the column to a narrow rail, and the rail's top button expands it again. While a tab is open in the right pane, the column shows as the rail: its **Workspace**, **Beside this thread** and **Actions** buttons each open that section as a popover, and the **Beside this thread** button counts the running agents.

## Stop agents

While child agents or background shells run, **Stop all** at the foot of **Beside this thread** stops them all: delegated tasks, Claude Code's own subagents and shells. Hover a background shell's row for its own **Stop**.

## Limits

The **Delegation** section at the bottom of [Settings > Agents > Routing](zeron://settings/routing) has two limits for agents that delegate:

| Setting | Default | Range |
| --- | --- | --- |
| **Delegation depth**: how many levels of delegated tasks an agent may nest | 2 | 1 to 5 |
| **Delegated tasks per chat**: how many threads one chat may run at once | 8 | 1 to 32 |

**Delegated tasks per chat** is one limit for everything a chat has running: its delegated tasks, the steps of its plan (see [Mission](zeron://docs/mission)), and the chats it started with `create_thread` that are still working.

An agent that hits a limit is told so and cannot start the task.

An agent works with its own children. To message, answer, stop or archive any other chat it has to say why (`peer: true`): you asked for it, it is answering a message that chat sent, or there is no other way. Reading other chats stays open. To have an agent work with your other chats instead of its own children, see [Agents and other threads](zeron://docs/threads).

> To stop agents from delegating at all, turn off **create_chat** in the **Delegation** group of [Settings > Context & tools > Tools](zeron://settings/tools).
