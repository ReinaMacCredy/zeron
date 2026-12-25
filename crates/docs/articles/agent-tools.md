Zeron gives agents extra tools through its own MCP server, so they can work across your chats, use your terminal, ask you questions, and show results inline. You decide which tools are on in [Settings > Context & tools > Tools](zeron://settings/tools). An app of your own outside Zeron can use most of them too, through `zeron mcp --client`: see [Threads](zeron://docs/threads).

## What agents can do for you

The tools come in eight groups, the same ones you see in Settings > Context & tools > Tools:

| Group | What the agent can do |
| --- | --- |
| **Threads** | List, read, and rename your chats on any of your devices, start a new chat, message another chat, wait for or watch chats, stop a chat's turn, archive or settle chats, and answer another chat's pending question. |
| **Questions, terminal, actions and tasks** | Ask you questions and wait for the answers, use this chat's terminals in the terminal panel, manage the project's Actions menu, write and assign tasks on your Tasks list, change this chat's auto-compact window, compact its own context, ask to continue the chat on another device, and read these Docs and the release notes to answer how Zeron works. |
| **Delegation** | Run child agents on any installed provider and model, check on or cancel them, write a plan and run its steps, start a code review, report what it did about review findings, and manage agent profiles when you ask. |
| **Pages and visuals** | Show live HTML pages and native charts, tables, and mockups inline in the thread. |
| **Device hub** | Open iOS Simulators and Android Emulators in the Device panel, take screenshots of them, and close them. |
| **Browser** | Open and use real web pages in the chat's own browser. |
| **Computer** | See and use this Mac's apps, in the background. |
| **Plugins, templates and themes** | Make and install plugins, rewrite Zeron's interface with templates, and change its colors. A plugin's own tools follow this switch. |

## Every tool

Each tool has its own switch in Settings > Context & tools > Tools, under its group. The names are what agents call them. `set_thread` and `device` keep one switch per action, under the names they had before they became one tool, so you can still turn off archiving or closing a device alone. The counts on each group and at the bottom of the page are the tools an agent receives, with actions counted beside their tool: on this Mac, Computer is one tool.

| Group | Tool | What it does |
| --- | --- | --- |
| **Threads** | `list_threads`, `read_thread` | List the chats of all your devices with their live status, and read a chat's transcript. |
| | `search_threads` | Find chats, old and archived ones included, by words in their title or transcript. It follows `read_thread`: with that off, it is off too. |
| | `thread_status` | Find one chat by its title, the start of its id, its project, its device or its agent, and say how it is doing: working, waiting for an answer, ended, failed, or on a device that is offline. When several chats match, it lists them instead of picking one. It follows `read_thread`: with that off, it is off too. |
| | `create_thread`, `send_message_to_thread` | Start a new chat with a first message, and message another chat, on this device or another of yours. |
| | `wait_threads`, `watch_threads` | Wait until chats stop working, or be woken when they ask a question, need an approval or end their work. |
| | `set_thread` (switches `set_thread_title`, `set_thread_archived`, `set_thread_settled`, `set_thread_group`) | Rename, archive, settle or group chats. |
| | `interrupt_thread`, `respond_to_input` | Stop another chat's turn, and answer the question it is waiting on. |
| | `takeover` | Look after all your threads from one chat, and hand them back. See [Agents and other threads](zeron://docs/threads). |
| **Questions, terminal, actions and tasks** | `ask_user` | Ask you one to four questions and wait for the answers. See [When an agent asks](zeron://docs/agent-questions). |
| | `request_secret` | Ask you for a secret in a private card. The agent gets a private file to read in its commands, never the value. See [When an agent asks](zeron://docs/agent-questions). |
| | `terminal` | Use this chat's terminals. See [Terminal](zeron://docs/terminal). |
| | `list_devices`, `run_on_device`, `fetch_work` | See what each of your devices has, run a command on another device in a kept copy of this chat's folder, and bring back, as a branch, the work of a chat this chat opened there. See [Delegation and subagents](zeron://docs/delegation). |
| | `project_actions` | Manage the project's saved Actions. See [Projects and worktrees](zeron://docs/projects). |
| | `merge_queue` | Hand in a finished branch, or run the project's queue: test the waiting branches together, on this device or others you allowed, and merge them. See [Let one chat test and merge](zeron://docs/threads). |
| | `tasks` | Write, update, and assign tasks. See [Tasks](zeron://docs/tasks). |
| | `context_settings`, `compact` | Read the chat's context settings and set its auto-compact window, and compact its own context. See [Compaction and context](zeron://docs/compaction). |
| | `move_thread` | Ask you to continue this chat on another of your devices, with its branch and uncommitted changes. You pick the device in a card, and the move runs when the agent's turn ends. See [Hand off a thread](zeron://docs/handoff). |
| | `docs` | Read these Docs and the release notes to answer how Zeron works and the full reference for `show_visual`. |
| **Delegation** | `list_projects`, `orchestrator_capabilities` | Look up your projects, the agents installed on this device, and their models: a short list per agent (the models in use plus the first eight), with a count of the rest and a search for any of them. |
| | `preview_launch` | Say where a new chat would run before starting it: the device and whether it is online, the project and folder, the agent and model, and whether this chat's folder would be sent to another device. It starts nothing. |
| | `create_chat`, `create_chats`, `task_status`, `cancel_task`, `resume_task` | Start child agents in the background, on this device or another with this chat's code, read how they are doing, and stop or resume one. See [Delegation and subagents](zeron://docs/delegation). |
| | `plan` | Write this chat's plan of steps, mark each step done or skipped, and read the plan. See [Mission](zeron://docs/mission). |
| | `review_changes`, `resolve_findings` | Start a code review, and report what it did about each finding. See [Code review](zeron://docs/review). |
| | `agent_profiles` | Create, change, or remove your agent profiles when you ask. See [Agent profiles](zeron://docs/agent-profiles). |
| **Pages and visuals** | `html_render`, `html_preview` | Show a finished HTML page in the chat, and check a page before showing it: a screenshot, its elements as text, a crop, and clicks or typing step by step. A page also shows in the chat you asked from when a thread that chat opened made it, or when you ask to see another thread's page there: what you pick goes to the thread that made the page, and both chats show it. See [Browser](zeron://docs/browser). |
| | `show_visual` | Show a native drawing, animation, 3D view, or form in the chat. Charts, tables, diagrams and quizzes need no tool: the agent writes them into its reply. See [Reading a conversation](zeron://docs/conversation). |
| | `show_image` | Show an image file (a screenshot, a rendered chart, a photo) in the chat. The file is copied in, so it stays after the original changes. |
| **Device hub** | `device` (switches `device_list`, `device_open`, `device_screenshot`, `device_close`) | List simulators and emulators, open one in the Device panel, capture its screen, and close it. See [Device hub](zeron://docs/device-hub). |
| **Browser** | `browser` | Open a page in the chat's own browser, read it, click, type, choose, scroll, answer dialogs, upload, download, and ask you to sign in. See [Browser](zeron://docs/browser). |
| **Computer** | `computer` and the `computer_*` tools | See and use the apps on your Mac (click, type, scroll, screenshots, windows, menus, clipboard). See [Computer use](zeron://docs/computer-use). |

The threads tools are described from your side in [Agents and other threads](zeron://docs/threads).

## Built-in limits

- Agents reach Zeron with a limited key, not the app's own. They can use the tools on this page, but cannot allow plugins, sign you in or change what a chat may do.
- `terminal`, `run_on_device`, `computer` and saving project Actions work only in a chat at **Full access**. In a chat at **Supervised** or **Auto-accept edits** the call is refused and says so. `browser` works in every access mode.
- If a tool you need is refused, **Agents use the full token** in [Settings > Lab](zeron://settings/experimental) gives new runs everything the app can reach, with no question to you. It is off by default. This key limits what the tools do; a determined shell command in a chat without an OS sandbox can still read the app's own key on disk.
- Project actions only touch the project of the chat that calls them.
- In a Codex chat, the `device` tool runs without asking for approval.
- An agent can answer another chat's permission request only when its own chat runs at **Full access**.
- A child agent, or a profile an agent applies, never gets a higher access mode than the chat that started it.
- A question from an agent waits up to 25 minutes for your answer.
- **Delegated tasks per chat** in Settings > Agents > Routing caps what one chat has running at once: its delegated tasks, the steps of its plan, and the chats it started that are still working.
- A [plan](zeron://docs/mission) belongs to the chat that wrote it: only that chat changes it and runs its steps, and while the plan waits for your approval, it cannot start a step.

## Turn tools off

Open [Settings > Context & tools > Tools](zeron://settings/tools). Each group has a switch, and each tool inside it has its own. Tools are on by default, except the Computer and Device hub groups described below. A group you turn off keeps your per-tool choices for when you turn it back on.

The picture at the top of the page lights a wire for each group that is on, and dims it while only some of the group's tools are on. **Turn all off** turns every group off except Computer and Device hub; **Turn all on** turns every other group on and turns every single tool back on. Computer and Device hub keep their own switches.

Some tools depend on another. When you turn one off, the tools that need it are off too and say so, for example **Off while create_chat is off**.

The **Browser** and **Computer** groups are the same two switches as in [Settings > Browser and computer](zeron://settings/computer), and the **Device hub** group is the same switch as agent access in [Settings > Devices & updates > Device hub](zeron://settings/device-hub). Browser starts on; Computer and Device hub start off. While the Device hub itself is off, the Device hub switch is greyed out. Turning one of these switches here changes that other page's switch, and the reverse.

![The Browser and Computer groups in Settings > Tools](agent-tools-groups.jpg)

A chat that is already running keeps its tool list until its next turn, but a call to a tool you turned off is refused right away.

> To turn tools off for only some chats, set the **Tools** field of an [agent profile](zeron://docs/agent-profiles).

## Advisor for other agents

Claude Code has an advisor of its own: a stronger model it can consult mid-task. **Advisor for other agents**, in the **Advisor** section of [Settings > Tools](zeron://settings/tools), gives Codex, Cursor and the other agents Zeron runs an `advisor` tool too. It is off by default.

When an agent calls it, Zeron hands the advisor the chat's whole transcript and the agent's question, and the advisor answers in one reply without tools of its own. The working row reads **Consulting advisor…** meanwhile, and the call then sits with the chat's other tool calls, opening to its question and answer.

**Advisor model** picks the model every chat asks. The advisor's agent can only be Claude Code or Codex, the agents that answer without running tools, so the list holds only their models. **Automatic**, the default, is Claude's strongest model when Claude Code is on this computer, and otherwise Codex's strongest when the chat runs on Codex.

> While the switch is on, what the advisor reads leaves for the advisor model's provider, which may not be the chat's own: your messages and the agent's replies, the contents of files the agent read, its edit diffs, and command and tool output, with secrets taken out the way a command's kept output is. What was typed on your computer or in a terminal, and prompts handed to other chats, are left out. A long transcript keeps its first part and as much of the newest as fits.
