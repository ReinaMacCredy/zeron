Handoff moves a conversation to another agent. You can switch agents in the same chat, continue in a fresh thread with any agent, hand a loose chat to a project, or continue the chat on another of your devices with its code.

## Open the handoff menu

Click **Hand off thread**, the arrows button in the titlebar of a chat. It is available once the chat has a finished message and the agent is not working or waiting on you.

![The Hand off thread menu](handoff-menu.jpg)

The menu has up to three sections:

| Section | What it does |
| --- | --- |
| **Continue in this thread** | Switches this chat to another agent. Lists every agent except the current one. |
| **Continue in a new thread** | Opens a new chat with the agent you pick, the current one included. |
| **Hand off to project** | Shown for a chat without a project. Starts a thread in the project you pick. |

Each row names the agent and the model it will use: the model you picked last for that agent, or its default. Change the model afterwards in the model picker.

## Continue in this thread

Zeron asks **Switch provider?** first. Confirm, and the conversation so far goes to the new agent as plain text with your next message. A divider marks where the previous agent stopped. See [Models and effort](zeron://docs/models-and-effort) for more on switching.

## Continue in a new thread

The new chat opens in the same folder and branch, titled after the source with **(cont.)** added. It starts from a handoff packet: the earlier conversation as plain text, without tool results or file state. Long conversations are trimmed to fit.

## Hand off to project

The new thread runs in the project's folder. Instead of a text copy, it gets a link to the source chat, and the agent reads the source with Zeron's thread tools. The source chat notes where it was handed off to.

## Continue on another device

With more than one device in your workspace, right-click a chat in the sidebar and choose **Continue on another device…**. The dialog lists your other devices; pick one and click **Continue on** and its name. A device that is **Offline**, or that does not have this chat's repository as a project yet, is listed with the reason and cannot be picked.

Zeron opens a new chat on that device, titled after the source with **(cont.)** added, and switches to it. Unlike the other handoffs, the code goes along:

- The chat runs in a new worktree of that device's project, with the source chat's branch, the commits you have not pushed, and your uncommitted changes.
- The branch keeps its name when it is free on that device and only moves forward. Otherwise the work lands on a new `zeron/` branch.
- Changes arrive unstaged. Files git ignores stay behind, and a move carries up to 50 MB of work that origin does not have.
- Submodules are checked out on that device at the commits the chat's work records. A submodule with uncommitted changes, or at a commit that is on none of its remote branches, stops the move with a message naming it: commit and push in the submodule, then move again.
- A repository with Git LFS files cannot be moved.

The source chat becomes a read-only copy. A line over its composer reads **This chat continues on** and the device, **This copy is read-only.**, with **Open on** and the device to go to the new chat. Its composer takes no more messages, and nothing queued, scheduled or sent by another chat starts a turn in it. The copy leaves the sidebar while the new chat is listed; archive the new chat and the copy is back, and a copy stays while a thread from it is still under it. Its transcript keeps a note reading **Continued on** and the device and new chat, and its checkout is not changed.

While the move is under way the line reads **Moving to** and the device, and the chat is already closed. If the move fails, the chat reopens and a red card over the composer reads **Could not move to** the device with the reason; click the card to put it away. If the other device stops answering in the middle of a move, the chat stays closed and Zeron keeps trying until it knows whether the new chat exists.

When the chat belongs to a [Bot](zeron://docs/bots) whose memory and schedules are kept on the device the chat leaves, they move to the new device with it.

The move is refused while the chat's agent, its subagents, or its background tasks are still running, or while a message waits in its queue. A thread that goes with another chat, and a chat another chat delegated work to, stays with the chat that opened it.

You can also tell the agent to move the work. It asks you in a card which device to continue on, with **Stay on this device** as the last choice, and the move runs when its turn ends; what the agent says is left to do becomes the new chat's first message. Until then the line over the composer reads **Moves to** the device **when this turn ends**, with **Keep it here**. **Keep it here**, stopping the turn, or sending a message before it ends cancels the move; after a stop or a new message the chat notes that it was not moved. A move that is waiting for its turn, or under way, carries on after Zeron restarts.

On iPhone and Android, the devices are in the **Hand off thread** menu under **Continue on another device**, and a chat's move shows in a banner over its composer, with **Open on** the device, **Keep it here**, or **Dismiss** for a move that failed.

## The handoff divider

The new thread opens with a divider reading **Continued from** and the source title, with chips naming the agent it came from and the agent it went to. Click the divider to expand it and see **From**, **To**, **Context**, and the **Transferred context** itself.

![The handoff divider](handoff-divider.jpg)

> Handoff keeps the conversation, not the runtime: open files, tool output, and the old agent's prompt cache stay behind. Only **Continue on another device** also brings the code.
