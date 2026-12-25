Agents sometimes stop to ask you something: a question about the task, or permission to run a command or edit a file. Zeron shows these where you are already looking and marks every chat that is waiting on you.

## Answer in the current chat

When the agent in the open chat asks, a question panel takes the place of the composer. It shows the question, numbered options, and a text box. With several questions, a counter shows which one you are on.

![Answering an agent's question](agent-questions-panel.jpg)

- Click an option, or press its number (1 to 9). A single-choice question moves on by itself.
- A question marked **Select one or more options.** lets you pick several before you continue.
- To answer in your own words, type in the text box instead. Typed text replaces the picked options.
- Click **Next**, or **Submit** on the last question. Enter does the same. From the second question on, **Back** returns to the one before; with the text box empty, Escape does the same.

OpenCode's questions use this panel too. OpenCode 2 asks through a form in its session, and Zeron shows that form here as ordinary questions, single-choice or multiple-choice.

## Questions from other chats

When an agent in another chat asks you something or has a plan waiting for your OK, a **Waiting** pill joins the agent and shell pills above the composer. It says what waits: **1 question waiting**, **2 approvals waiting**, **1 plan waiting**, or **3 waiting for you** when the kinds differ; the number counts everything waiting on you. As a new one comes, the pill opens out for a few seconds with the chat that asks and what it asks, then folds back. Click it to open a card above the pill with one tab per item, named after its chat. A question shows the same question panel as in its chat, and a plan shows its steps with **Approve**. A lead's plan that waits for approval also has **Dismiss**: it leaves the pill and the tray on this Mac without being answered, stays waiting in its own chat, where **Approve** still runs it, and comes back if the lead rewrites it. You stay in your chat; once you answer, the next tab slides in, and when nothing is left the pill fades out. **Open thread** opens the chat that asked. Esc, a click outside or another click on the pill closes the card and keeps your picks and text for later. The chat you are in shows its own question in place, so it is not in the pill.

A question or approval that a child of this chat is stopped on shows under that child's row in the agents pill's card. Answer it there, or stop the child from the same row.

The **Needs you** card under the composer on New chat lists the same items; **Answer** and **Review** open the card on that item. On New chat the card opens below the pill.

![The Waiting card above the composer: a question from another chat, with a tab for each other item](answer-pill.jpg)

## When an agent needs a secret

An agent that needs an API key, a token or a password asks for it with Zeron's `request_secret` tool instead of asking you to paste it into the chat. The transcript shows **Asking for a secret** and a card with what the agent needs and where to get it.

![An agent asking for a secret](agent-secret-card.jpg)

- Type or paste the secret in the field. It shows only dots, and it cannot be copied back out.
- Click **Save securely**, or press Enter. **Decline** tells the agent you chose not to.
- The secret goes to a private file on this Mac that only your user account can read. The agent gets the file's path, never the secret, and reads it inside its commands. The file is deleted after 24 hours.
- The chat records only what happened: **Secret saved**, **Declined**, **Timed out** (no answer within the agent's wait, 10 minutes unless it set another), or **Cancelled** (the turn ended first). The secret never enters the chat, its history on your other devices, or the logs.

Enter the secret on the Mac that runs the chat. Your iPhone shows the request but asks you to enter it on your Mac, since answers typed on a phone travel through the chat itself. A secret request from another chat shows in the **Waiting** card; **Open thread** opens the chat with its card.

## Approvals and access modes

A permission request is a question with fixed answers, such as **Allow** and **Deny** for Claude Code or **Yes** and **No** for Codex.

How often agents ask is set by the access chip in the composer bar, before the model chip. It names the current mode; click it to pick one of the modes under **Permissions**. The chip shows in every composer except a pull request chat, on New chat and in a chat alike. In a narrow chat it shows only its icon, with the mode in its tooltip:

| Mode | What it does |
| --- | --- |
| **Supervised** | Ask before commands and file changes. |
| **Auto-accept edits** | Apply edits, ask before other actions. |
| **Auto** | A model approves safe actions; asks you about the rest. |
| **Full access** | Run commands and edits without asking. |

**Full access** is the default. The mode applies to the selected chat, or to the next new chat. Only the modes the chat's agent supports are listed: Grok, Devin, Hermes and other ACP agents can't ask before acting, so they always run with **Full access**. fx is the exception: it offers **Supervised** and **Full access**.

**Auto-accept edits** applies file changes on its own and still asks before commands.

**Auto** applies file changes on its own too. Anything else it would ask about goes first to a quick check by the chat's agent on its cheapest model, which sees the request, the chat's folder and your latest message, and answers allow or ask. Allowed requests run, and the chat shows them as answered **by Auto**. Everything else, and anything the check can't decide in time, comes to you as usual. In a Claude Code chat, Claude Code's own auto mode decides first. Auto is offered by Claude Code, Codex and OpenCode chats on this Mac and your other devices once they run this version; a Cloud machine's chats don't list it yet.

Chats set to **Ask for approval**, **Approve for me** or **Full** in earlier versions open as **Supervised**, **Auto-accept edits** and **Full access**.

The **Plan** switch next to the access chip, or Shift+Tab, has the agent explore and propose a plan before changing anything. In a Claude Code chat, Send then reads **Start plan**, and the plan arrives as a card with **Approve**, which runs it in this chat in the chat's mode, **Approve as Task**, which tracks its steps in [Tasks](zeron://docs/tasks), and **Edit plan**, which tells the agent no so you can say what to change. Codex and OpenCode write a plan and change nothing; they show no card.

A lead agent that started a thread or subagent can raise that chat's mode while it runs, up to the lead's own mode. The raise reaches the running turn at once: whatever is waiting that the new mode covers is answered. A lead at **Full access** can also approve one of its threads' requests for the rest of that turn, so the same kind of request isn't asked again until the turn ends. Lowering a mode applies from the chat's next turn.

## Where waiting chats show up

- In the sidebar, a waiting chat shows **Asking** (**Asking 1/2** with several questions), or **Plan ready** for a plan that waits for your approval. A message that reaches the chat while it waits, such as another agent's message, does not clear it; **Asking** stays until you answer.
- The **Waiting** pill above the composer counts waiting chats and decisions, and its card lists them.
- On the [Tasks](zeron://tasks) board, a started task whose chat stops working, to ask or to finish, moves to **Needs you**.
- A desktop notification reads **Waiting on your input**; clicking it opens the **Waiting** card on that chat's tab while you are in another chat, or the chat itself. See [Notifications](zeron://docs/notifications) to set it up.

> An agent that wants to open a site, sign in to one, or use an app on your Mac asks on a card of its own over the message box. See [Browser](zeron://docs/browser) and [Computer use](zeron://docs/computer-use).
