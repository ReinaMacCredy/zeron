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

The source chat stays where it is, with a note reading **Continued on** and the device and new chat. Its checkout is not changed. The move is refused while the chat's agent, its subagents, or its background tasks are still running. A side chat, and a chat another chat delegated work to, stays with the chat that opened it.

You can also tell the agent to move the work. It asks you in a card which device to continue on, with **Stay on this device** as the last choice, and the move runs when its turn ends; what the agent says is left to do becomes the new chat's first message. Stopping the turn, or sending a message before it ends, cancels the move, and the chat notes that it was not moved.

On iPhone and Android, the devices are in the **Hand off thread** menu under **Continue on another device**.

## The handoff divider

The new thread opens with a divider reading **Continued from** and the source title, with chips naming the agent it came from and the agent it went to. Click the divider to expand it and see **From**, **To**, **Context**, and the **Transferred context** itself.

![The handoff divider](handoff-divider.jpg)

> Handoff keeps the conversation, not the runtime: open files, tool output, and the old agent's prompt cache stay behind. Only **Continue on another device** also brings the code.
