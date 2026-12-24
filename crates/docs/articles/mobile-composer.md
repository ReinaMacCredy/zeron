The composer sits at the bottom of every open session on the iPhone, and on the **New session** canvas. It works like the [composer](zeron://docs/composer) on your computer: what you pick here is saved with the chat, and the agent runs on the computer that hosts the session.

![A staged quote above the composer's chips](ios-composer.jpg)

## Writing a message

The field reads "Message" followed by the agent's name. With a keyboard attached, Cmd+Return sends.

- **+** opens the attach card in place of the keyboard: **Camera**, **Photos**, **Files**, and **Paste image** when your clipboard holds an image. **Photos** shows your recent photos; select several and tap **Add**, or open **All Photos**. Tap **+** again, or the text, to get the keyboard back.
- Paste a picture into the text like words: hold the field and tap **Paste**, press Cmd+V on a keyboard, or tap the picture your keyboard suggests.
- A long paste becomes a **Pasted text** tile instead of filling the field. After you send, tap its pill in the transcript to read the text.
- Touch and hold text in the transcript and choose **Quote in reply** to stage it as a quote above the field.
- Type `/` for commands and `$` for skills. Both lists open above the keyboard and match the ones on your computer for every agent, Zeron's own commands included (their descriptions start with **Zeron:**); those run on the phone. Commands that only run in Claude Code's terminal sit at the bottom with a **Terminal** tag. See [Commands and mentions](zeron://docs/commands-and-mentions).
- In a Claude Code chat, `/config` opens Claude Code's settings as a sheet, and `/context`, `/usage`, `/model` and `/mcp` answer with the same cards as on your computer, without starting a turn. See [Claude Code's commands](zeron://docs/commands-and-mentions).
- Type `@` to mention a thread or a file. Threads come first, each with its status, then files from the project.
- When Zeron predicts your next message, it shows in grey in an empty field with **Accept**. See [Composer predictions](zeron://docs/composer).

![The / list on iPhone, and Claude Code's terminal-only commands at the bottom](ios-slash-popup.jpg)

![Claude Code's settings sheet, the /context card and the summary row on iPhone](ios-claude-config.jpg)

## The chips

The chips under the field change this chat's settings.

- **Model** reads the agent profile and the model. A dot after the profile name means you changed the profile's settings in this chat. The menu opens on your [agent profiles](zeron://docs/agent-profiles): apply one, **Revert** or **Save** an edited one, or choose **No profile**. Below them come the models of the current provider and of each provider instance; an instance that fails to load shows why, with **Retry**. On the **New session** canvas, each model shows its agent's mark, and a profile applies to the draft once its Mac is online. Switching models on a chat that already has messages asks **Switch model?** first, and the transcript notes the change.
- **The line under the model's name**, at the top of the model sheet, says how much of the account in use is spent: the limit closest to running out, or when a used-up one resets. Tap it for every account signed in to the chat's computer, or to Cloud, with what each has used and when its limits reset. Tap another account to switch to it: the change applies to that whole computer, not only to this chat. The eye shows or hides the addresses, and **Manage…** opens **Providers**.
- **Effort** offers **Low** to **Max**, plus **Fast** where the model has it. See [Models and reasoning effort](zeron://docs/models-and-effort).
- **Access** sets the chat's access mode: **Supervised**, **Auto-accept edits**, or **Full access**. It offers only the modes the agent supports, and the chip shows the mode the chat runs with. For an agent that supports it, the menu also has **Plan mode** ("Explore and propose a plan before changing anything."), and the chip reads, for example, **Full access · Plan** while it is on. The **New session** composer has the same chip, and the session starts with that access and plan.
- **Context** shows how full the context is, such as "92% context". It opens **Context and stats**.

![The permission menu, Context and stats, and the Hand off thread menu](ios-composer-menus.jpg)

## Context and stats

**Context and stats** has:

- **Long context**, with the window sizes the model offers and a warning before the context grows past 200K.
- **Idle compaction**: when the prompt cache expires and when the chat compacts. See [Compaction](zeron://docs/compaction).
- The session's cost and tokens (input, cache read, cache write, output), estimated from public API prices.
- **Session statistics**: LLM time, tool time, time to first token, tokens per second, the cache countdown and the cache hit rate.

**Compact Context** in the session's **…** menu, or `/compact`, compacts now; a **Compacting** pill shows while it runs, then the transcript notes how many tokens it went from and to. When you open a large chat that sat idle, a pill offers to compact it, with **Compact** or **Keep full history**.

## While the agent works

A message you send while the agent is working is queued for the next turn or steers the running turn, as set in **Settings** > **Chats** > **Follow-ups**. Agents that cannot be steered say so and queue it instead.

Touch and hold the send button for **While the agent works**: **Queue for next turn**, **Steer now** (deliver into the running turn), or **Stop and send**. With nothing typed, the button stops the run (**Stop response**). When the turn only waits on background agents, the next message goes straight through.

Queued messages wait in a list above the composer. Tap the arrow on one to send it now, or open its **…** menu to **Edit**, **Move Up**, **Move Down**, or **Remove** it. If another device is editing that message, or it was just sent, the phone says **Can't edit right now**.

## Threads, agents and hand-offs

The session's **…** menu has:

- **Activity**: the same list of threads as [on the desktop](zeron://docs/mission), in the same order: **Waiting on you**, **Ready for review**, **Stopped**, **Working**, **Watching** for chats this one only watches, then your terminals and **Your threads**. Answer a question in its row, tap **Stop** to end a thread, or swipe a finished one to archive it. The turn's own subagents and background shells stand under **Agents in this turn**; a shell shows its live output. **+** on **Your threads** starts a new thread from this chat or forks it. **…** on a row, or touch and hold, takes a delegated thread over, keeps one of yours in the sidebar, or hands it to this chat; see [Side questions with /btw](zeron://docs/side-chat). Session rows also name background work, for example "1 shell" in place of **Working**.
- **New thread from this chat**: a [thread](zeron://docs/side-chat) that reads this chat and changes no files unless you ask. `/btw` and `/sidechat` start one too.
- **Hand off thread**: continue in this thread with another agent and model, in a new thread, hand it to a project, or continue on another device with the chat's code. See [Hand off a thread](zeron://docs/handoff).

While a chat runs subagents or background shells, a pill on the row above the composer, beside the thread and terminal chips, counts them, such as "2 of 3 working · 1 shell". Tap it for a card with each run, its state and how long it has run. **Stop** ends one; tap a row to open its output, its review findings or its chat.

![The subagents pill, and its roster card](ios-agents-pill.jpg)

## Answering the agent

When the agent asks you something, a question panel opens at the composer. Pick an option, or type your own answer in **Other…**. With several questions, step through them with **Back** and **Next**, then tap **Submit**. See [When an agent asks you something](zeron://docs/agent-questions).
