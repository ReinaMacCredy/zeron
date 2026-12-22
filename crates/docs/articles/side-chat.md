A thread from a chat lets you ask about it without interrupting it. The main agent keeps working while a separate agent answers you on the side, in a tab of the right pane.

## Open one

- Type `/btw` followed by your question in the composer and send it. Zeron opens a new thread in the right pane and sends the question as its first message. `/sidechat` still works when you type it, but the `/` list shows only `/btw`.
- Press Cmd+;, or send `/btw` on its own. Each brings back the thread you last asked in within the day, else starts a new one; when its tab is already showing, Cmd+; hides it. Rebind the shortcut as **New thread from this chat** in [Settings > General > Shortcuts](zeron://settings/shortcuts).
- Hover the **Chats** header in the Files tab, or **Your threads** in the Threads tab, for a button that always starts a new one. Nothing is saved until you send its first message.

You need an existing chat first. A thread can open threads of its own.

![A thread open in the right pane, beside its chat](side-chat-pane.jpg)

## Working in it

The thread is named after its first question (**New thread** until you send one) and has its own composer, so the main composer keeps your draft. The Threads tab lists it under **Your threads**. See [Mission](zeron://docs/mission).

It runs in the same project and branch with the same agent and model as its chat, but in its own session. It receives a copy of the chat's conversation as reference. It is told to answer your question rather than continue the chat's task, and not to change files or git unless you ask it to. When you ask for more than an answer it works like any other chat of yours: it can plan, delegate, and run a mission.

Images or appshots you attached in the main composer move into the thread when you send `/btw` with a question.

A thread does not expire. It goes with its chat: it stays out of the sidebar, and deleting the chat deletes it too. Questions you asked with `/btw` before this version leave the lists after a day without messages; open one from the command palette and write to it, and it is back.

## Keep it, hand it over, or take one over

The **…** menu of a row in the Threads tab changes whom the thread works for. Point at a row to see it, or right-click the row; on iPhone and Android, tap **…** or touch and hold.

| Choice | On | What it does |
| --- | --- | --- |
| **Take it over** | A thread your chat's agent delegated | It works for you from now on, and its current turn goes on. The agent is told once, so it stops waiting for the result. The row moves to **Your threads** and reads **Taken over from the lead**. |
| **Keep in the sidebar** | A thread of yours | It gets a row in the sidebar, under the chat it came from, and stays when the chat it came from is deleted. **Take out of the sidebar** undoes it. |
| **Hand to this chat** | A thread of yours with at least one message | It works for the chat it came from. The agent there gets its answer when the thread is done, or at once when it already is. A thread you started stays under **Ready for review** until you archive it. |

Reviews, Compare answers and Tandem threads cannot be taken over.

## A thread or a fork

| Name | Where you start it | What you get |
| --- | --- | --- |
| Thread | `/btw`, Cmd+;, or **New thread** on the right pane's own page | A separate session that answers you about this chat, with a copy of its conversation as reference. |
| Fork | Hover a reply and click **Fork chat from here**, or **Fork this chat** (**Fork** when empty) in the Files tab's **Chats** section | A copy of this conversation through that reply (or the latest completed one), as a new chat that carries on by itself. |

Both open as tabs in the right pane. See [Right pane](zeron://docs/right-pane).
