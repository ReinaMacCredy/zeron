A Bot is a saved agent with a name, an avatar and its own instructions. You chat with it in ordinary chats, and each chat is listed under its Bot.

## Open Bots

Click **Bots** in the rail. The panel shows your pinned Bots as a grid of tiles, three to a row, and the rest as rows under it. A row shows the Bot's avatar and name, the latest line of its newest chat (or **Working** while one of its chats, or a chat one of them started, runs), and when that was; a blue dot marks a Bot with something unread. Click a Bot to open its page. Option+Shift+1 to 9 open the first nine Bots, pinned ones first, and a tile's tooltip shows its shortcut.

Under the Bots, the panel lists the chats of the Bot you opened:

- **Needs you** lists its chats that wait for your answer or approval. A chat one of them started shows there when it asks for an approval, or asks a question while the chat that started it is not at work, since that chat answers what it can first. It shows only when there is one.
- **Chats** lists all of its chats, newest first. Under each chat sit the chats it started, such as the ones it handed work to, oldest first, with theirs under them; click one to open it. Click the heading to fold the list.

With no Bots yet, the panel reads **No Bots yet. Create one to get started.**

## Make a Bot

Click **+** at the top of the panel. **New Bot** has two steps:

1. **What should this Bot do?** Pick **Blank Bot** or one of the templates, then **Continue**. **Browse all templates** opens the template library instead.
2. **Customize your Bot**: pick a shape and a color, type a name, and click **Create**.

Nothing is made until you click **Create**. The new Bot takes its agent, model, access and folder from your new-chat defaults; a Bot made from a template also gets the template's instructions.

To change a Bot, click the pencil on its page, or **Edit** in its **…** menu. **Set up bot** opens:

| Field | What it sets |
| --- | --- |
| Avatar | Click it to pick a shape and a color, press **Shuffle** for a random pair, or **Upload image** (up to 5 MB). |
| **Name** | The name shown in the panel, on the Bot's page and in its chats. |
| **Instructions** | Added to every turn of the Bot's chats. |
| **Agent**, **Model**, **Effort** | What the Bot's chats run on. **Default** leaves the model or effort to the agent. |
| **Access** | **Supervised**, **Auto-accept edits** or **Full access**, limited to the modes the agent supports. |
| **Folder** | The project the Bot's chats work in, or **No folder**. |
| **Schedules**, **Memory** | Two extras. See below. |

Changes save as you make them; the header reads **Saving…** and then **Saved**. An edit applies to the chats you start after it. A chat that already exists keeps the setup it started with.

## Templates

Click **…** at the top of the panel, then **Template library**. The library lists Zeron's templates, with **Featured** first; the chips at the top filter them by kind. On a card:

- **Create** opens **New Bot** with that template picked.
- The arrow beside **Create** has **New Bot** and **Add to a current Bot**. The second adds the template's instructions to the end of a Bot you already have, and keeps what that Bot's instructions said.
- **Learn more** opens the template's page: what it does, a message to try, what it sets up (**Instructions**, and **Schedules on** or **Memory on** when it uses them), and the instructions it adds, in full.

A template is a starting point. The instructions are yours to edit once the Bot exists.

## All Bots

Click **…** at the top of the panel, then **View all Bots**. **Yours** shows every Bot as a card, and **Archived** the ones you archived. **Tiles** and **Graph** switch the layout: **Graph** places the same Bots on a surface you can drag or scroll to pan and pinch to zoom (or hold Command and scroll), with **Zoom in**, **Zoom out** and **Reset view** in its corner. Click a Bot to open it; a right-click has the same menu as in the panel.

## Chat with a Bot

A Bot's page shows its avatar and name, the agent and model it runs on, its **Instructions** (**Show more** opens the whole text), a composer, and its **Chats**, newest first. The page sits on the same background as a chat. Type a message and send: Zeron starts a new chat with the Bot's agent, model, effort, access and folder, and lists it under the Bot. You can change the model, effort or access in the composer for that one chat.

A Bot's chat is an ordinary chat. It opens in a tab that carries the Bot's avatar. The pill above the transcript shows the Bot's avatar and name; click it to **Pin to top**, **Edit**, **Archive** or **Delete** the Bot.

Each turn, Zeron tells the Bot's chat its name, that it is a Bot, whether Memory and Schedules are on for it, and your instructions. Ask it who it is and it answers as that Bot, even when you wrote no instructions.

## How a Bot works

Zeron tells a Bot to run a job by its shape, and to say in one line which shape it sees before it starts.

- **One connected job.** The Bot does it itself, in its own chat: a fix, a change in one area, research or an audit of one thing, and parts that share files or build on each other. While it works that chat is busy, so a message you send it waits in the queue or steers the turn.
- **Parts that touch different files and need nothing from each other.** One child chat per part, each told which paths are its own, run like a [Mission](zeron://docs/mission): the Bot writes a plan first, runs each part as a step on its own thread, checks each result and marks the step done, so the plan shows what is left. When a few quick edits finish all of it, the Bot does them itself instead.
- **A design you ask for and will build on, with nothing to check it against**, such as an architecture or a visual design. Three children on different models propose one answer each, three fresh children rank the proposals without knowing who wrote which, and the Bot merges the best ideas into the winner.
- **A job you name a model for**, however small, and any job you tell it to hand over, goes to a child. A job you tell it to do itself, it does itself.

When a command scores the job, such as tests, an eval or a benchmark, the Bot tries it itself first. If its second version still fails the command, or misses the target you set, three children do the same job at once, each in its own [worktree](zeron://docs/delegation); the Bot runs the command on each, keeps the best and merges its branch into its folder in place of its own attempt.

After a change that is more than a small fix and that no test proves, a fresh child on another agent reads the result, changes nothing, and checks it against what you asked. After a large change, one across several areas or some hundreds of lines, four fresh children review it at once, each with one job: correctness, security, edge cases, simplicity. The Bot fixes what they find and runs at most one more round.

Which shape a job has is the Bot's call, and a smaller model leans toward doing the job itself. Name the way you want, such as "run this as best of three" or "have three models propose", and the Bot runs it that way.

A child runs on the agent and model you name, or else the one whose [model note](zeron://docs/routing) fits the job. When your message is itself the task, the Bot [forwards it](zeron://docs/delegation) as you wrote it, files included, instead of rewriting it. It tells you in a line what it handed over and to which model.

After work it did or handed over, the Bot reports in its own words: what landed and where, which chat did it, what it checked itself and what nobody has confirmed yet, and what it does next.

Your **Instructions** come first. Write that the Bot should hand every job over, or never hand one over, and it does. A Bot with the delegation tools turned off works in its own chat, and so does a child chat a Bot started.

## Schedules

With **Schedules** on, the Bot's page has a **Schedules** card. Click **+** and fill in the **Prompt**, the **Time (HH:MM)** and the **Days**; with no day picked it runs every day. At that time Zeron opens a new chat under the Bot and sends the prompt. It runs with no window open, as long as Zeron's engine is running on the Bot's [home device](zeron://docs/bots).

The switch on a schedule pauses it and the bin deletes it. In its chats, the Bot can also add and change its own schedules, except in a chat whose access you set below the Bot's, since a schedule runs at the Bot's access. Schedules of a draft or archived Bot do not run.

## Memory

With **Memory** on, the Bot keeps notes that all of its chats share. The **Memory** card counts them; click it to read or edit a note and **Save**. The Bot reads `MEMORY.md` at the start of each chat and can write notes itself.

## A Bot's home device

A Bot lives on one of your computers: its home keeps the Bot's memory and schedules, and is the only device that runs the schedules. A new Bot's home is the computer you made it on. The Bot's chats can run on any of your devices; wherever one runs, it reads and writes the same memory, on the home.

When the home is not this computer, the Bot's page reads **Memory and schedules are kept on** and the device's name, and the **Schedules** card says they run there. While that device cannot be reached, the two cards say so, a chat of the Bot is told its memory could not be read, and no schedule is lost: the home runs them when it is on.

To move a Bot, open its **…** menu and choose **Move to device**. The list shows your computers with the Bot's home ticked; one that is **Offline**, **not accepting work**, or needs a newer Zeron (**update Zeron there**) cannot be picked. The Bot reads **Moving to** the device while its notes and schedules are copied, then a notice says where it lives now. The computer it left keeps a copy of the files, set aside in Zeron's data folder; nothing is deleted. Moving one of the Bot's chats with **Continue on another device…** takes the Bot's home along when the home was the device the chat left.

A Bot made before Bots had a home lives on the computer that already holds its notes or schedules.

## Pin, archive, delete

The **…** menu on a Bot's page or on its row, or a right-click on the Bot, has **Pin to top**, **Edit**, **Move to device** (with more than one computer in the workspace), **Archive** and **Delete**. Pinning moves the Bot into the grid of tiles at the top of the panel. An archived Bot leaves the panel; find it under **Archived** in **View all Bots**, where **Unarchive** in its menu brings it back. Deleting a Bot keeps its chats; they go back to the sidebar's list.

## On iPhone

The **Bots** tab lists your Bots. Tap one to see its chats and start a **New chat** with its setup. Bots are made and edited on the Mac.
