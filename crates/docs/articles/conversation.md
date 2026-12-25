The open chat shows your prompts on the right and the agent's replies, tool calls, and status rows below each other. This page covers reading that transcript and acting on it. To write and send, see [The composer](zeron://docs/composer).

## Messages

Hover a message to see the strip under it:

| Item | What it does |
| --- | --- |
| Time | When the message was sent, such as **Oct 20, 3:45 PM**. Replies show it once the turn has finished. |
| **Copy message** | Copies the message text. For a reply, that is the agent's written text as Markdown, without tool output. The icon turns into a check for a moment. |
| Branch icon (replies) | Forks the chat from this reply. See Fork or rewind below. |
| Restart icon (your prompts) | Rewinds the chat to before this prompt. |

![Hovering a reply shows its time, Copy message, and fork](conversation-hover.jpg)

A long prompt (more than five lines, or about 400 characters) is clipped. Click **Show more** under it to read the rest and **Show less** to fold it again, or press and hold the bubble.

Images you attached show as thumbnails above your message. Click one to see it full size.

Some rows are not ordinary messages:

- A message another chat sent here reads **From** and the sender's name. See [Agents and other threads](zeron://docs/threads).
- Rows about delegated tasks and subagent chips are covered in [Delegation and subagents](zeron://docs/delegation).
- Compaction rows are covered in [Compaction and context](zeron://docs/compaction).
- A handoff starts with a divider covered in [Hand off a thread](zeron://docs/handoff).

## Move around

With two or more prompts and a wide enough window, short ticks run down the left edge of the transcript, one per prompt you sent. The tick for the part you are reading is brighter. Hover the ticks to open a list of every prompt, each with the first line of its reply; click a row to jump there. With the pointer in the list, Up and Down move, Return jumps and Escape closes it, and the keys go back to the composer. A prompt another chat sent starts with that chat's mark; hover the mark for the chat's name.

While you are at the end of the chat, it follows new output as it arrives. Scroll up and it stays where you are. Once you are well above the end, a **Scroll to bottom** pill floats above the composer; click it to return.

## Fork or rewind

**Fork from a reply.** Hover a reply and click the branch icon (**Fork chat from here**). Zeron copies the conversation up to and including that reply into a new chat and opens it right away as a **Fork** tab in the [right pane](zeron://docs/right-pane); there is no dialog, and the original chat stays as it is. The fork starts a fresh session with the agent. Its transcript starts with a **Forked from** marker naming the source chat. Click the marker to go back to the source.

**Rewind to a prompt.** Hover one of your prompts and click the restart icon. The **Rewind to here** dialog offers **Restore conversation**: it removes this prompt and everything after it and puts the prompt back in the composer so you can edit and resend it. Files on disk stay as they are; only the conversation is rewound.

When the rewind icon is dimmed, rewind is not available, and clicking it shows the reason in the composer:

- **Cursor does not support rewind** (or the name of your agent): this agent cannot rewind a conversation.
- **Stop the running turn before rewinding**: rewind waits until the agent is idle.

Fork is always offered. Forking a reply that is still being written fails with **Wait for the reply to finish.**

Prompts that have not been sent yet and subagent transcripts have no fork or rewind.

Two other ways to branch a chat:

- **Fork this chat**, on the **Chats** header of the right pane's **Files** tab, copies the conversation through the latest finished reply into a new chat in a **Fork** tab. The **+** next to it (**New thread**) starts a thread that reads this chat.
- A thread from this chat answers a question on the side without changing it. Open one with `/btw` or Cmd+;, it opens as a tab in the right pane. See [Side questions with /btw](zeron://docs/side-chat). Its transcript starts with a **Reads** line that names this chat.

## Links

| You do | What happens |
| --- | --- |
| Click a link to a file in the project | The file opens in the right pane. |
| Click a web link | It opens in a Browser tab in the right pane, or in your default browser if **Open links in Zeron** is off. |
| Cmd+click a web link | It opens in your default browser. |
| Hover a link | Its destination shows. File links show their path, relative to the project when the file is inside it. |
| Right-click a link, or press Shift+F10 on a focused link | The link menu opens. |

Clicking a link while text is selected does nothing, so you can select across links. Press Tab to move focus between links.

The link menu for a web link has **Open in Zeron**, **Open in external browser**, **Copy link address**, and a checkable **Open links in Zeron**. That last row sets what a plain click does, for every chat; it is on by default, and this menu is the only place to change it.

The menu for a file link has **Open in Zeron**, **Open with default app**, **Show in folder** (files on this device), and **Copy file path**, which copies the full path.

When an agent names a file in inline code, such as `SOURCES.md`, and that file exists, the name becomes a link to it.

## Files in a reply

When a paragraph or list in a reply only names files, or a sentence ends in a colon followed by whole paths ("The mockup is in two files: /a.html /b.css"), those files show as one list: the folder, the number of files and **Reveal in Finder** at its head, then a line per file with its kind and size.

| You do | What happens |
| --- | --- |
| Click a file's line | The file opens in the right pane. The line of the file the pane shows is filled. |
| Hover a line and click the eye (**Quick look**) | The start of the file opens under its line, inside the list, and the line stays where it is: an HTML file as its page, a Markdown file as it reads, a CSV file as a table, a picture as itself. Its top has the file's kind and size, **Open in right pane** and a close button; **Show all N lines** under a long file shows the whole file there, **Show fewer lines** folds it back. |
| Hover an HTML file's line and click the globe (**Open in browser**) | The page opens in your default app for web pages. |
| Hover a line and click the copy button (**Copy contents**, or **Copy image** for a picture) | The file's text goes to the clipboard, or a picture's pixels. The button is left off for a PDF, an archive, other binary files and files over 8 MB. |
| Right-click a line | The file link menu. |

A file named before it was written joins the list once it exists, and one that has gone says **No longer on this machine**. An HTML file linked in the reply's words has **Open in browser** in its link menu. A whole path to a file, written among the reply's words, is a link: click it to open the file in the right pane. Paths that start with ~/ resolve on this Mac. In a list, a run of two or more items that are only a file makes one group, and an item with words after its file stays a bullet.

## Code and diagrams

Code blocks show their language in the header and have two buttons. In a block longer than the view they stay at the top of the chat as you scroll through it:

- **Copy code** copies the block. It reads **Copied** for a moment.
- The wrap button switches between **Fit content** (long lines wrap) and **Use horizontal scrolling**. The choice applies to every code block and is remembered.

A `mermaid` code block draws as a diagram once the agent has finished writing it. **Show source** swaps the diagram for its text and **Show diagram** swaps it back. Click the diagram to enlarge it. If a diagram cannot be drawn, the source stays with a warning icon; hover it to see why, such as **Diagram could not be rendered**.

Wide tables scroll sideways. Math is covered in [Appearance](zeron://docs/appearance).

## Images

Click an image in the transcript (an attachment, an image the agent made, or a picture in a tool result) to open it full size:

- Pinch, or Ctrl+scroll, to zoom. Scroll or drag to pan.
- Press Escape or click to close.

Right-click an image for **Copy path** and **Copy image**.

A picture an agent names by a whole path shows in the reply, also from outside the chat's folder when the chat runs on this Mac. A chat on another device only shows pictures from its own folder.

## Annotate a reply

Drag across the transcript to select text; selections can span messages. Double-click selects a word and triple-click a block. Cmd+C copies the selection (Ctrl+C on Windows and Linux). With **Copy on select** on in [Settings > General > Chat](zeron://settings/chat), text you select with the pointer goes to the clipboard as you let go. It is off by default.

When you let go, a pill appears at the selection with **Add to chat** and **Ask in a thread**.

- **Add to chat** opens a field, **Add an optional comment...**. Press Enter or the arrow to save it. The text stays highlighted with a numbered badge, which shows your comment when you point at it, and stays on the text as you scroll.
- **Ask in a thread** opens a [thread from this chat](zeron://docs/side-chat) on that text.

The composer shows a **1 annotation** chip (or **N annotations**). Hover it to see each one, with buttons to edit or remove it, and click the × on the chip to drop them all. When you send, the agent gets each quote with its number, your comment and the file it came from. Sending annotations with no text of your own asks the agent to refer to them.

Text selected in a Markdown file's rendered view, in the [right pane](zeron://docs/right-pane), annotates the same way and names the file.

**Add to chat** works in threads beside a chat and in split panes, but not in a read-only subagent transcript. To quote from the terminal, see [Terminal](zeron://docs/terminal).

## The agent's work

The agent's tool calls fold into groups. Each group's title sums up what happened, such as **Ran 3 commands · edited 2 files**, **Read 1 file · searched 2 times**, or **Thought 2 times**. A group stays open while the agent is still working in it, then folds to its title. Click the title to open or close it. Subagent chips and **Started thread** rows stay outside the groups. So does what the agent does in the browser or in an app on your Mac: it has a card of its own, live while it works. See [Browser](zeron://docs/browser) and [Computer use](zeron://docs/computer-use).

![The agent's tool calls grouped under one summary](conversation-tools.jpg)

Inside a group, each chip names one call. Click a chip to see exactly what ran and its output or diff. A command's chip shows it short: a leading `cd` into a folder is left out, and a full path shows only its last name. Claude Code's PowerShell calls show as commands, as its Bash calls do. It opens into one box: its top line holds the whole command after a `$`, which scrolls sideways when it is long, with a copy button for the command. Below it is the command's whole output. When the agent was given only part of it, Zeron loads the rest by itself, and the foot of the box reads **Loading all N lines…** meanwhile. Output longer than 14 lines scrolls inside the box, and JSON output and a file the agent read are colored as code. The foot shows the number of lines, or **Exit code N** in red when the command failed, and **Copy** copies the output. When the rest of the output can't be loaded, the foot says why, such as **The device that ran this command is offline. Try again when it's back.**, with **Try again**. A long line in a diff or in the output scrolls sideways.

A tool from a connected server (an MCP tool) opens to what it was called with and what it gave back, loaded from the device that ran it: JSON shows as a tree whose levels open and fold, text as formatted text, and Zeron's own **orchestrator_capabilities** as a **Summary** table of agents, models, quota and effort, with a **JSON** tab beside it. Neither is synced to your other devices; while the device that ran it is offline, the row shows only the tool's name.

When Claude Code runs a script (Code Mode), the script is one row in the group: what the script does, as the agent described it, then how many commands and tools it ran and how many failed. It shows **Script** until Claude Code has written the description down, usually by the time the first call ends. Click it to see each of its calls one level in, each opening as it would on its own. A script that ran no tool shows no row.

| On a chip | What it does |
| --- | --- |
| A file name | Opens the file in the right pane: the **Changes** tab on its **Working tree** diff, scrolled to the file, when the file has uncommitted changes, otherwise the file itself. |
| A violet skill name | Opens that skill's `SKILL.md`. See [Commands and mentions](zeron://docs/commands-and-mentions). |
| **Show full output** / **Show full diff** | A long diff, or output Zeron did not load by itself, is cut short; this loads the rest. The label may include the size, such as **Show full output (12 KB)**. |

The agent's reasoning shows as a **Thought process** chip; click it to read it.

When the agent asked you a question, a **Question** row stays in the transcript with the question's header, or **Awaiting your answer…** until you answer. Answering is covered in [When an agent asks](zeron://docs/agent-questions).

## Compact mode

Turn on **Compact mode** ("Collapse thinking and tools.") in [Settings > General > Chat](zeron://settings/chat) to see less of the work. Each turn's tool calls, thinking, subagent chips, and in-between text fold under one header, and only the final reply stays in view. Text the agent wrote along the way becomes **Wrote** chips. Nothing opens by itself; click the header to look inside.

While the turn runs, the header sums up the work. When the turn finishes, it changes to **Worked for** and the time, such as **Worked for 1m 35s**.

## While the agent works

Under the reply that is streaming, a working row shows a small drawing and a word for what the agent is doing, how long the turn has run, and the speed in tokens per second (**· 42 tok/s**). While a tool runs the word is **Running…**, **Reading…**, **Searching…**, **Editing…**, **Planning…**, **Delegating…**, **Calling a tool…** or **Waiting…**; while the reply itself is being written it is **Writing…**, and while a question or an approval waits for you it is **Waiting…**. While the agent thinks, the word changes every few seconds (**Zeroning…**, **Thinking…**, **Pondering…**, and others).

The row can also read:

| Label | Meaning |
| --- | --- |
| **Sending…** | Your message is on its way and the turn has not started yet. |
| **Consulting advisor…** | The agent is waiting on an advisor's answer. For agents other than Claude Code, see [Advisor for other agents](zeron://docs/agent-tools). |
| **Queued — will send automatically** | You are offline. Your message is saved and goes out when the connection is back. |
| **Not delivered — click to retry** | The message did not reach the agent. Click to send it again. |

The agent can run shell commands in the background. While any run, each shows as a row under **Beside this thread** in the [Live state](zeron://docs/live-state) column, with how long it has run; hover a row and click **Stop** to end it, or click **Stop all** at the foot of the section to stop every agent and shell. Subagents are covered in [Delegation and subagents](zeron://docs/delegation).

To stop the agent, see [The composer](zeron://docs/composer).

## When a turn stops

If a run fails, **Run failed** shows above the composer and the error appears in the transcript as an **Error** tile with the message.

When the last turn was stopped or failed and nothing is running, the send button on an empty composer becomes a play button (**Resume**). Click it to have the agent carry on without asking. The transcript marks this with a **Resumed** divider.

## The todo list

When the agent keeps a checklist, it docks above the composer. The header reads **Todo** and how many items are done, such as 2/5, followed by the current item, or **All done**. Click the header to show or hide the full list. Long lists fold around the current item; click **N earlier** or **N later** to see the rest.

While the agent is idle, the × (**Dismiss**) hides the list. It comes back when the agent writes a different one.

## Pages and visuals

An agent can publish an HTML page into the chat. See "Pages rendered in the chat" in [Browser](zeron://docs/browser).

Agents can also show native visuals in a reply: stats, tables, charts, diagrams, quizzes, drawings, and 3D scenes. These are interactive (buttons, tabs, toggles, and sliders change what they show) and, unlike HTML pages, they render on every platform.

Stats, tables, charts, diagrams and quizzes are drawn inside the reply while the agent writes it. A line reads **Building visual…** until there is something to draw, then the visual fills in. Its tabs, sliders and toggles respond once it is complete, and **Reset** puts it back as it started. If one cannot be drawn, or the reply stops halfway through it, its code shows instead. A reply can hold several.

The column to the right of the chat is covered in [The Live state column](zeron://docs/live-state).
