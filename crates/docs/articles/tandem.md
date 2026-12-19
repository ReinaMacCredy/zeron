Tandem pairs two models in one chat: the chat's own model plans and changes nothing, and a second model runs each plan. They hand the work back and forth by themselves, so you do not switch models mid-task.

## Turn it on

1. In the composer, open the **+** menu and choose **Tandem** under **Mode**. Its hint names the pair, such as "Fable 5.2 plans, Haiku 5.5 runs". A **Tandem** token sits at the start of the draft.
2. A row of options opens over the draft. **Runs on** is the model that runs each plan, with its effort: open it to pick any model of any agent you have set up. It starts on another model of the chat's own agent, or on the one you picked last.
3. **on** is the device that runs the plan: **This computer**, or another of your devices that takes work and has the project or can clone it.
4. Send as usual.

Tandem stays on for the chat until you turn it off with the token's **×** (**Back to One**). Turning it on turns Plan and Mission off. It is offered in chats you started yourself, not in side chats, a bot's chats, or chats an agent opened or delegated.

## Who does what

- **The planner** is the chat's model, the one on the model chip. It reads, searches and asks, writes a plan, and hands it over. The plan starts by itself: there is no approval step.
- **The executor** is the **Runs on** model. It makes the changes, runs the commands, and hands back when it is done or stuck, with a short report.
- The planner then reads the report and either answers you or hands over a revised plan. One message of yours allows up to 12 hand-offs.

While the executor works, the composer's placeholder says where a message goes: to the planner, which plans again.

The planner is told not to change anything. On Claude Code, Zeron also refuses its file edits while it plans; with other agents, and for shell commands, this rests on the instruction alone.

## In the transcript

Each change of hands is a line across the transcript: who hands to whom and why, such as "Fable 5.2 → Haiku 5.5 · plan ready", "plan revised" for a later plan, and "finished" or the executor's own reason on the way back.

- The plan sits in a card above its hand-off line, marked **Started automatically**, or **Revised** for a later one. **Plans again if** carries what the planner asked the executor to hand back on.
- A hand-back with a report shows it in a **Report** row.

## An executor on another agent or device

When the **Runs on** model belongs to the chat's own agent on this device, the two share the chat and its context. When it belongs to another agent, or runs on another device, it works in one chat of its own, titled **Tandem executor**, and keeps that chat across every hand-off. It gets the plan, not your chat. **Open** on a hand-off line opens that chat.

On another device your branch and unsaved changes go with the first plan, and the work comes back as a branch: the hand-back line says **Not merged**, with **View diff**.
