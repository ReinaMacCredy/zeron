Compare sends one prompt to several agents at once. Each answers in a chat of its own, and a card in your chat lines them up so you can keep the answer you like.

## Ask several agents

1. In the composer, open the **+** menu and choose **Compare** under **Mode** ("Several agents answer; you keep one"). A **Compare** token sits at the start of the draft.
2. A row of options opens above the composer's controls. **Agents** lists the agents that will answer, each an agent and one of its models; this chat's agent and one more are picked to start. Open it to tick more; the list stays open while you pick. The footer's model chip becomes a stack of their marks.
3. The row also says where each works: **Each in its own worktree** for a git project, or **Same folder, no git**.
4. Send. The button reads **Compare**.

Send holds while fewer than two agents are picked or while the chat is still working. Compare sends text only: with files attached, a notice says to take them off. Each agent also gets this chat's latest messages and its newest tool calls, up to a limit, as background. The results of commands and MCP tools and the diffs of edits go along, with passwords and keys taken out. For a file read, a search or a web page the agent sees only the call, and makes it again if it needs the result. Compare runs the agents on this device, so it is not offered for a new chat set to start in a worktree, and a new chat being sent to the Cloud keeps Send held. From the new chat page, the chat is made first, titled after the prompt's first line.

The composer goes back to **One** after it sends. If Compare is refused, your draft, the mode and the agents come back as they were, and agents that did not start are named in a notice.

## The Compare card

Under your message, a card titled **Compare** follows the agents live, with a column for each:

- whether it is **Working**, **Done** with how long it took, **Failed** with the reason, or **Stopped**
- the start of its answer, or **No answer.**
- how many files it changed, such as **+3 files**
- **Open**, which opens that agent's chat in the right pane, **Keep**, and **Retry** for one that failed or stopped

Once every agent is done, the card reads **Done · keep one**.

**Keep** merges the agent's branch into your checkout. Zeron merges only into a checkout with no uncommitted changes: with changes, or when git refuses the merge (an untracked file in the way, say), the card offers to keep the answer without merging, and when the merge would conflict, it says which files and merges nothing. When every agent failed, the card says there is **No answer to keep**. **Retry** runs a failed agent again, in a fresh worktree if its folder is gone. Kept, the card folds to one line, such as **Kept Codex's answer**, with **Open** and **Undo**. **Undo** takes the merge back while it is still the latest commit and nothing has changed since.

On its next turn, the chat you asked from learns what you asked and which answer you kept.

## Where the chats are

Compare's chats are listed together in the sidebar, in a section named after the request, and open from the card rather than as tabs of their own. Your prompt shows in your chat with no edit or resend: it went to the agents, not to this chat's agent.
