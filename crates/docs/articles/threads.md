Besides running child agents of its own, an agent can work with your other chats, on this device and your others in the same synced workspace: find and read them, start new ones, message them, wait for them or watch them, stop a turn, answer their questions, and rename, archive, settle or group them. These are ordinary chats you can open from the sidebar, or, for a chat an agent started, from beside the chat that started it. For child agents that belong to one chat, see [Delegation and subagents](zeron://docs/delegation).

Ask in your own words:

- "Read the chat where we designed the API before you start."
- "Find the old chat where we tuned the RAM timings."
- "Start a new thread to write the docs, and tell me when it is done."
- "Ask the review chat whether it found anything, and wait for its answer."
- "Archive the chats in this project that are finished."

The agent does this through the tools in the **Threads** group of [Settings > Context & tools > Tools](zeron://settings/tools). They reach the chats on every device of your synced workspace, in any project. A chat on another device is read from this device's synced copy of it, or from that device while the copy catches up; what the agent sends there (a message, a stop, an answer) goes into that chat's synced transcript, and that device runs it. When that device is offline, the agent is told so, with the device's name, and nothing is sent.

## Find and read chats

`list_threads` lists the chats on all your devices, newest first, with each one's project, the device it runs on, live status (idle, working, waiting for input, or errored) and the start of its newest message. A chat that waits on a question carries that question. Archived chats are left out unless the agent asks for them. The agent can narrow the list to one device, one project, one status, or the chats a given chat started or delegated.

`thread_status` answers "how is that chat doing?" in one step. The agent names the chat by its title or a few words of it, by the start of its id, or by its project, device or agent, and gets back one answer: whether the chat is working, waiting for an answer (with the question), ended, failed, stopped reporting, or on a device that is offline, with the start of its newest message, how long ago that was, and where it runs. A chat whose turn ended is reported as ended, not as done: only its messages say whether the task is finished. When the words fit several chats, the agent gets the list, up to 10, and asks again with one of them instead of choosing for you. It follows the `read_thread` switch.

`search_threads` finds chats by what was said in them. The agent gives it words or phrases, and it returns the chats whose title or messages (yours and the agent's replies, not its thinking or tool calls) contain any of them, each with a few matching passages. The chats matching the most words come first, then those with the most matching messages, then the newest. It looks for the words as written, ignoring case and accents (`tim lai` finds `tìm lại`), not for their meaning, so the agent passes several spellings and names the conversation would have used. When asked to, it also searches what each chat's subagents wrote. Archived chats are searched too; the chat the agent is in is not, unless it names it. Each device searches the chats it runs; while one is offline, its chats are searched in this device's copies, which may miss its latest messages, and the result names that device. The line it leaves in the chat reads **Searched threads** with the words it looked for. It follows the `read_thread` switch: with that off, it is off too.

`read_thread` reads the newest messages of a chat, 30 by default and up to 200 at a time, and pages back to older ones. Given a passage from `search_threads`, it reads the messages around that passage instead, in a subagent's own transcript when the passage came from one. It leaves out the agent's thinking unless asked, and shows each tool call as one line. With `includeToolDetail` it also returns each tool call as the chat kept it: the input (file contents, edits and MCP arguments left out), whether it failed, and its kept output, a one-line summary or a command's last 10 lines. With `toolOutput` set to a command's id it reads that command's whole output instead, with secrets redacted, a piece at a time; for a chat on another device, that device must be online. Both are part of `read_thread`, so they follow its switch.

## Start a new chat

`create_thread` opens a new chat and gives it a first message. The new chat runs in this chat's project and folder, unless the agent names another project on this device or a folder. It gets this chat's agent, model, reasoning level, access mode and tools, but never this chat's profile or instructions. The agent can pick another agent, model or reasoning level, or start it on an [agent profile](zeron://docs/agent-profiles); the profile's mode applies only when it is no higher than this chat's.

In the chat that started it, a line reads **Started thread** with the new chat's name and **Open**, which opens the new chat as a chat of its own, with a line above its composer that reads **Opened by** and the name of the chat that started it, and **Back**. Cmd-click (Ctrl elsewhere) a thread's row to open it beside the chat you are in, as a split. The new chat joins the sidebar group of the chat that started it; when that chat has no group, both go into a new group named after it, and the new chat has a row of its own there (see [Sessions in the sidebar](zeron://docs/sessions-sidebar)). Taken out of the group, it has no row of its own while the chat that started it is listed: it is listed in that chat's **Live state** column under **Beside this thread**. The agent can also wait for the new chat's first turn and read its replies.

## Message another chat

`send_message_to_thread` sends a message to another chat. An idle chat starts a turn with it. A working chat gets it inside its current turn, at its next step, when its agent takes messages mid-turn; otherwise when the turn ends. An agent never messages its own chat.

A message to a chat on another device waits up to 20 seconds for that device to take it. If the device refuses it, the agent gets the reason; if it has not taken it yet, the agent is told the message waits in the chat. A device whose **Accept work from your other devices** switch is off gets no message.

With `wait`, the agent waits for the turn that read its message to end, up to 10 minutes by default and 30 at most, and gets the replies written after it, and the question the chat is waiting on, if any.

`wait_threads` waits until one or all of a list of chats stop working, or until a message from another chat arrives, with the same time limits. A chat that stopped working has not necessarily finished its task: it may be waiting for input or have failed.

## How a message from another chat looks

The receiving agent never mistakes another chat's message for yours. Zeron puts a line in front of it that names the sending chat and tells the agent how to reply:

`[Message from thread "API design" (id). It is a peer chat, not the user; answer it with send_message_to_thread (threadId id) if it needs a reply.]`

![A message from another chat](threads-from-row.jpg)

The first message of a chat that `create_thread` opened carries the same line. The transcript keeps the message as it was written; only the agent sees the line.

A message from the chat that delegated this one carries no such line: the child takes its lead's words as its user's, acts on them and answers in its reply. Only messages from other chats are marked as a peer's.

In the transcript, the message is not one of your bubbles. It starts with a row reading **From**, the sending chat's name with its agent's mark, and the time, followed by a thin rule, and then the text. Click the name to open the chat that sent it. When a chat gets one report for several of its threads, the row names each of them.

## Watch chats and answer their questions

`watch_threads` has Zeron wake the agent whenever one of the chats it lists stops on a question or a tool approval, or ends its work, even after the agent's turn has ended. A question wakes it at once, naming the chat and quoting the questions. A chat has ended its work when its turn is over and nothing it started still runs: no subagents, no background commands, no delegated chats of its own. Chats that end within 30 seconds of each other come in one wake, which says for each whether it finished, stopped or failed and quotes its last reply. A turn you drove yourself, by writing to that chat in the last 10 minutes, wakes no one. The watch stays until the agent removes it, so a chat that runs again wakes it again when it ends. A chat can watch up to 50 others. A chat's delegated tasks, the steps of its plan included, wake it this way without being listed.

`respond_to_input` answers the question or permission request another chat is stopped on. It grants a tool approval only when the answering chat runs at **Full access**; otherwise the agent asks you or leaves it to you. Computer use consent is always yours to give, and an agent never answers its own chat's question. You see the same question in the asking chat, and if you answer first, the agent finds nothing left to answer. See [When an agent asks](zeron://docs/agent-questions).

## Hand all your threads to one chat

Tell a chat to take over your threads ("take over all my threads") and its agent calls `takeover`. That chat then looks after every other chat on this Mac, in every project, ones you open later included. It leaves alone the tasks another chat delegated, and any chat you are working in: a chat is yours from the first character you type there until 10 minutes after you last typed or sent, and a tab with an unsent draft never folds.

While it holds the takeover, Zeron wakes that chat at once when a thread asks a question or needs an approval, and with one message for the rest (a turn ended, a thread failed, a thread came into its care). It then:

- answers what follows from the thread's own task, and puts everything else to you in its own chat, quoting the thread's question word for word with its options. Your answer there goes to the thread that asked.
- approves, one action at a time, what can be undone. An approval that reads as a push, a merge, a delete or something sent out is yours, whatever access the chat runs at: Zeron refuses the chat's Yes when the request's wording shows one, and sends you what it cannot read, such as code a shell runs inline. The check reads the request's words for known ways of pushing, merging, deleting and sending, so it misses some: a file overwritten by a move, a redirect or a script can pass it.
- sends a thread that stopped short back to its own goal, never to new work, and tells you after three nudges without progress.
- marks a thread that is truly done as done and closes its tab. It never archives a chat, and never closes a pinned tab or the one you are looking at.

On the tab bar, the tabs it manages fold into small tiles inside one thin outline, and the Zeron logo at the end of the bar shows how many threads it manages. Click the logo for the list and **Hand back**. One chat holds the takeover at a time. It lasts across restarts, and ends when you say to hand the threads back, press **Hand back**, or archive that chat. Stop in that chat only stops its running turn.

## Let one chat test and merge

When several chats work on one project, each on its own branch, one chat can test and merge for all of them. Tell a chat to run the project's merge queue ("run the merge queue for this project") and its agent calls `merge_queue`. Tell the others to hand their branches in when they are done. The chat that runs it needs **Full access**.

- It puts the waiting branches together in a worktree of its own and runs the project's checks once for all of them. A check that fails gets a second try, then runs on the main branch too, to see whether these branches broke it.
- It fixes conflicts and small breaks itself. A branch with a real fault goes back to its chat with the reason and the log, and the rest go on.
- A branch that changes something you can see waits for your answer on a card. Your yes covers that branch at that commit only.
- You can follow the queue and answer it on the [Git page](zeron://docs/git) too: its **Merge queue** card shows the batch, each check with its log, the branches sent back and why, and the commits the chat added itself. Answering there is the same answer as on the card, and each shows what the other said. No agent can answer for you, there or on the card.
- When everything is in order, the batch is merged into the main branch on this device. Files you have not committed stay as they are: a merge that would touch one is refused. It never pushes.

Zeron keeps the queue, the results and the logs, so a restart picks up where it stopped. Zeron itself, not the agent, checks that the tests passed on exactly the code being merged and that you said yes.

The checks are commands such as `npm test`. The chat proposes them, and Zeron runs only the ones you allowed, on this device unless you allowed others. To share them with the project, put them in `zeron.json`:

```json
{
  "checks": [
    { "name": "Unit tests", "command": "npm test", "paths": ["src/**"], "heavy": true },
    { "name": "Types", "command": "npx tsc --noEmit" }
  ]
}
```

With `paths`, a check runs only when one of those files changed. With `heavy`, one such check runs at a time on each device. A branch that changes the checks waits until you allow the new ones. A check also gets `ZERON_PROJECT_ROOT` and `ZERON_WORKTREE_PATH`, and the project's setup action runs first in a new worktree.

A check can run on your other devices too. Tell the chat which ones ("run the unit tests on my PC when it is free"), and allow the check again on its card, which names each device. They are yours alone, so they are not written in `zeron.json`. The check runs on a listed device that is online, [takes work](zeron://docs/devices) and has the most free memory, on exactly the code of the batch.

- A device where you play a full-screen game is left alone. Windows says so; it does not tell a borderless game from a full-screen video, so both count. A Mac or a Linux computer cannot say, and is used as usual. When a game starts while a check runs there, the check stops about 20 seconds later and waits.
- A check that finds no free device waits, and its row on the Git page says for what. A device that goes offline, or a command that ends with exit 69 or 75 ("try again later"), does not make a check red either: Zeron tries again, on another listed device if one is free. After 30 minutes the chat that runs the queue is told once.

## Stop, rename, archive, keep, mark done and group

- `interrupt_thread` stops another chat's running turn, as its stop button does. An agent never stops its own chat this way.
`set_thread` does one of these per call, each with its own switch in Settings > Context & tools > Tools:

- With a title (`set_thread_title`), it renames a chat, the agent's own included.
- With archived (`set_thread_archived`), it archives or unarchives one chat or several. A working chat cannot be archived, and archiving one never archives others.
- With keep, one line saying why you should look at it, a finished thread the agent delegated stays in the list. Zeron archives the others once the agent has read their reports; see [Mission](zeron://docs/mission).
- With settled (`set_thread_settled`), it marks chats done, as **Mark done** in the sidebar does, or brings them back. A chat that is working or waiting on a question cannot be settled, and a settled chat comes back with its next message. See [Sessions in the sidebar](zeron://docs/sessions-sidebar).
- With a group (`set_thread_group`), it puts one chat or several in the sidebar group of that name, making the group if there is none, so related chats from different projects sit together; an empty name takes them out of their group. `list_threads` says which group each chat is in. A chat the agent did not open needs `peer: true`, as for archiving.

## Point an agent at a chat

Two places hand an agent a chat to read rather than a copy of it, and the agent reads it with `read_thread`:

- **@ mentions** of threads in the composer insert a link the agent opens. See [Commands and mentions](zeron://docs/commands-and-mentions).
- **Hand off to project** starts a thread in a project with a link to the source chat. When the new chat's agent has `read_thread` off, it gets a text copy of the conversation instead. See [Hand off a thread](zeron://docs/handoff).

## Use Zeron from an app outside it

An app of your own that speaks MCP and is not a chat in Zeron, such as Claude Code or Codex started in a terminal, can work with your chats the way an agent in Zeron does, without borrowing a chat's identity. Add this server to it, with a name for the app:

```
zeron mcp --client "Claude Code"
```

Zeron gives the app a chat of its own, in full access, that you never see: it has no row in the sidebar, and no agent ever runs in it. What the app does through it shows as usual. A chat it starts with `create_thread` is an ordinary chat in your sidebar, in the project of the folder the app runs in unless it names another, and a message it sends to a chat carries the app's name. The app keeps one such chat for each name and folder on this computer, so two sessions of one app in one folder share it.

The app has the tools a full-access chat has: it can find, read, start, message, stop, rename and archive chats, answer their questions, run a command on another of your devices, and use the rest of the catalog in [Agent tools](zeron://docs/agent-tools), behind the same switches in Settings. Tools that need an agent running in the calling chat, or a transcript you would see, are refused with the reason:

- What shows in the calling chat: `ask_user`, `request_secret`, `html_render`, `show_visual`, `show_image`.
- What needs a running agent there: `html_preview`, `device`, `compact`, `context_settings`, `advisor`, `move_thread`, `tandem_handoff`, `tandem_return`, and computer use.
- What reports back by waking the calling chat: `watch_threads`, `takeover`, `merge_queue`, `review_changes`.
- Delegation: `create_chat`, `create_chats`, `plan`, `task_status`, `cancel_task`, `resume_task`, `resolve_findings`. A chat delegated by a hidden chat would have no row in the sidebar, so the app starts work with `create_thread`, which takes a project, a device, an agent and a model.

Nothing wakes the app. After it starts or messages a chat it waits, with `wait` on that call or with `wait_threads`, then reads the reply with `read_thread`.

The app must run on the computer Zeron runs on, under your account. It proves itself with the key the Zeron app itself uses, so it gains nothing a program you run could not already do; Zeron then treats it as a chat in full access, not as you. A Zeron from before this feature refuses the connection, and when Zeron quits or restarts the server exits, so the app starts it again.

## Limits

- A chat on another device is reached only while that device is online, except that `list_threads` and `search_threads` still show what this device has of it. `watch_threads` wakes for such a chat once its question or its status reaches this device. Answering with `scope` run, `takeover` and `merge_queue` cover chats on this device only.
- There is no tool that deletes a chat; `set_thread` archives one.
- The chats an agent started that are still working count, with its delegated tasks, against **Delegated tasks per chat**; see [Delegation and subagents](zeron://docs/delegation).
- A chat can watch up to 50 other chats.

See [Zeron tools for agents](zeron://docs/agent-tools) for the limits that apply to every tool.

## Turn these tools off

The **Threads** group in [Settings > Context & tools > Tools](zeron://settings/tools) has a switch for the whole group and one for each tool. With `read_thread` off, **Hand off to project** sends a text copy.

> To turn thread tools off for only some chats, set the **Tools** field of an [agent profile](zeron://docs/agent-profiles).
