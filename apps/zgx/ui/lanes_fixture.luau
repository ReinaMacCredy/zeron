ui.theme.strict("warn")
local ds = require("@ds")
ds.setup()
local _stub = require("@app/files_stub")
local sessions = require("@account/sessions")
local store = require("@app/screens/chat/store")
local route = require("@app/screens/shell/route")
local lanes = require("@app/screens/chat/lanes")
local Panel = require("@app/screens/panel")
local Activity = require("@ds/activity")

local said = ui.state("calls", "")
local function note(what: string)
	said:set(if said:peek() == "" then what else `{said:peek()},{what}`)
end
do
	local stub_agents = require("@account/agents") :: any
	stub_agents.watch_device = function(key: string)
		note(`watch_device:{key}`)
	end
	stub_agents.refresh_device = function(key: string)
		note(`refresh_device:{key}`)
	end
	stub_agents.switch_on = function(key: string, id: string, account: string): any
		note(`switch_on:{key}:{id}:{account}`)
		return { after = function(_: any, done: (any) -> ()) done(nil) end }
	end
end

local function settled(ok: boolean, value: any): any
	return {
		after = function(_self: any, done: (any) -> (), failed: ((any) -> ())?)
			if ok then
				done(value)
			elseif failed then
				failed(value)
			end
		end,
	}
end

local NOW = os.time()
local parent_place: { branch: string?, cwd: string } = { branch = "main", cwd = "/proj" }
local children = {
	{ id = "side-a", parent = "chat-1", title = "Looking at the tests", device = "d", status = "working", updated = NOW - 60, created = NOW - 120, agent = "openai" },
	{ id = "side-b", parent = "chat-1", title = "New side chat", device = "d", updated = NOW - 600, created = NOW - 700 },
}
local function publish()
	sessions.now:set({
		state = "ready",
		here = "d",
		devices = { { id = "d", name = "Mac", platform = "macos", here = true }, { id = "box", name = "Box", platform = "linux", here = false } },
		projects = {
			{ id = "p1", name = "atlas", device = "d", path = "/proj", git = true },
			{ id = "p2", name = "zephyr", device = "d", path = "/zephyr", git = true },
		},
		chats = {
			{ id = "chat-1", title = "Parent", project = "p1", device = "d", branch = parent_place.branch, cwd = parent_place.cwd, updated = NOW, created = NOW - 3600, running_subagents = 1, side_chats = #children, working_side_chats = 1 },
		},
		archived = {},
		children = { ["chat-1"] = table.clone(children) },
		places = { pinned = {}, sections = {} },
		places_ready = true,
	} :: any)
end
publish()

store.session:set({ id = "chat-1", state = "ready", title = "Parent", harness = "claude-code", model = "claude-code/opus-5.5", effort = "high", access = "supervised", project = "p1", device = "d", branch = "main", cwd = "/proj" } :: any)
ui.command { id = "parent_in_worktree", title = "The parent works in an existing worktree", run = function()
	parent_place = { branch = "feature", cwd = "/proj/.zeron/worktrees/feature" }
	local parent = table.clone(store.session:peek() :: any)
	parent.branch, parent.cwd = parent_place.branch, parent_place.cwd
	store.session:set(parent)
	publish()
end }
store.catalog:set({
	state = "ready",
	harnesses = {
		{ id = "claude-code", label = "Claude Code", mark = "claude" },
		{ id = "codex", label = "Codex", mark = "openai" },
	},
	models = {
		{ value = "claude-code/opus-5.5", label = "Opus 5.5", harness = "claude-code" },
		{ value = "claude-code/sonnet-5", label = "Sonnet 5", harness = "claude-code" },
		{ value = "codex/gpt-6.1", label = "GPT-6.1", harness = "codex" },
		{ value = "codex/gpt-6.1-mini", label = "GPT-6.1 mini", harness = "codex" },
		{ value = "codex/gpt-6.1-pro", label = "GPT-6.1 pro", harness = "codex", efforts = { { value = "low", label = "Low" }, { value = "medium", label = "Medium" }, { value = "high", label = "High" } } },
	},
} :: any)
store.messages:set({
	{ id = "m1", role = "user", text = "Scan it" },
	{
		id = "m2",
		role = "assistant",
		text = "",
		started = NOW - 300,
		tools = {
			{ id = "t1", kind = "agent", verb = "Ran a subagent", subagent = { ref = "chat-1--sub--1", title = "scan the repo", status = "running" } },
			{ id = "t2", kind = "agent", verb = "Ran a subagent", subagent = { ref = "chat-1--sub--2", title = "read the docs", status = "done" } },
			{ id = "t3", kind = "read", verb = "Read", target = "a.rs" },
		},
	},
} :: any)

local stub_sessions = sessions :: any
stub_sessions.create = function(req: any): any
	note(`create:{req.parent}:{req.id}`)
	if req.project or req.device or req.no_project then
		note(`place:{req.id}:{req.project or ""}:{req.device or ""}:{req.branch or ""}:{req.cwd or ""}:{if req.no_project then "none" else ""}`)
	end
	table.insert(children, 1, { id = req.id, parent = req.parent, title = "New side chat", device = "d", updated = os.time(), created = os.time() })
	publish()
	return settled(true, req.id)
end
local fork_fails = ui.state("test_fork_fails", false)
local fork_hold = ui.state("test_fork_hold", false)
local held: { () -> () } = {}
stub_sessions.archive = function(id: string): any
	note(`archive:{id}`)
	return settled(true, nil)
end
stub_sessions.unarchive = function(id: string)
	note(`unarchive:{id}`)
end
stub_sessions.archive_all = function(ids: { string }, _failed: any)
	note(`archive:{table.concat(ids, "+")}`)
end
stub_sessions.settle = function(id: string, on: boolean): any
	note(`settle:{id}:{on}`)
	return settled(true, nil)
end
stub_sessions.link = function(id: string): any
	note(`link:{id}`)
	return settled(true, `https://zeron.sh/c/{id}`)
end
stub_sessions.fork = function(source: string, _parent: string?, id: string?): any
	note(`fork:{source}:{id}`)
	if fork_fails:peek() then
		return settled(false, { message = "Wait for a completed response before starting a side chat" })
	end
	if fork_hold:peek() then
		return {
			after = function(_self: any, done: (any) -> (), _failed: any)
				table.insert(held, function()
					done(id)
				end)
			end,
		}
	end
	return settled(true, id)
end
-- A side chat on an agent from the ACP registry (named by its harness
-- alone, its icon among `agent_icons`).
ui.command { id = "side_a_expires", title = "The first side chat's day is over", run = function()
	children[1].expires = NOW - 1
	publish()
end }
ui.command { id = "side_on_registry", title = "A side chat on Factory Droid", run = function()
	ui.shared("agent_icons", {} :: { [string]: string }):set({
		["acp.factory-droid"] = '<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16"><path fill="currentColor" d="M8 1l2 5 5 2-5 2-2 5-2-5-5-2 5-2z"/></svg>',
	})
	children[1].agent = "acp.factory-droid"
	publish()
end }
ui.command { id = "thread_delegating", title = "A thread its parent opened runs four subagents", run = function()
	table.insert(children, 1, { id = "side-t", parent = "chat-1", title = "Audit the settings", device = "d", status = "working", updated = NOW - 30, created = NOW - 90, harness = "claude-code", agent = "claude", mark = "claude", model = "claude-opus-5-5", kind = "agent", created_by = "chat-1" })
	publish()
end }
ui.command { id = "thread_fan", title = "What the thread's agents' pill shows", run = function()
	local Pills = require("@app/screens/chat/pills")
	local Roster = require("@app/screens/chat/roster")
	local subs = {}
	for i, part in { "accounts", "cloud", "updates", "misc" } do
		table.insert(subs, { ref = `side-t--sub--{i}`, call = `call-{i}`, title = `Audit: {part}`, status = "running", model = "sonnet", at = NOW - 30 })
	end
	local runs = Pills.runs_of({
		id = function(): string?
			return "side-t"
		end,
		session = function(): any
			return { id = "side-t", harness = "claude-code" }
		end,
		subs = function(): { any }
			return subs
		end,
	}):peek()
	local out = {}
	for _, t in Roster.tiles(runs.listed) do
		table.insert(out, `{t.key}:{t.mark or ""}:{t.count}`)
	end
	ui.state("thread_fan", ""):set(table.concat(out, ","))
end }
ui.command { id = "fork_hold", title = "Forks wait", run = function()
	fork_hold:set(true)
end }
ui.command { id = "fork_settle", title = "Held forks finish", run = function()
	local now = held
	held = {}
	for _, f in now do
		f()
	end
end }
ui.command { id = "fork_ok", title = "Forks work", run = function()
	fork_fails:set(false)
end }
local stub_store = store :: any
local send_fails = ui.state("test_send_fails", false)
stub_store.send = function(req: any): any
	note(`send:{req.session}:{req.text}{if req.fresh then ":fresh" else ""}`)
	note(`pick:{req.session}:{req.model or ""}:{req.harness or ""}:{req.effort or ""}:{req.access or ""}{if req.worktree then ":worktree" else ""}`)
	note(`mode:{req.session}:{if req.fast then "fast" else ""}:{if req.plan then "plan" else ""}`)
	for _, a in req.attachments or {} do
		note(`attach:{req.session}:{a.kind}:{a.name}{if a.on_host then "@" else ""}`)
	end
	if send_fails:peek() then
		return {
			after = function(_self: any, _done: any, failed: ((any) -> ())?)
				ui.after(0, function()
					if failed then
						failed("failed")
					end
				end)
			end,
		}
	end
	return settled(true, nil)
end
ui.command { id = "send_fails", title = "Sends fail", run = function()
	send_fails:set(true)
end }
stub_store.refs = function(path: string, _device: string?): any
	local worktree = if path == "/proj" and parent_place.cwd ~= "/proj" then parent_place.cwd else nil
	return settled(true, { { name = "main", current = true }, { name = "feature", current = false, worktree = worktree } })
end
stub_store.configure = function(id: string, patch: any)
	local keys = {}
	for k, v in patch do
		table.insert(keys, `{k}={tostring(v)}`)
	end
	table.sort(keys)
	note(`configure:{id}:{table.concat(keys, ";")}`)
end
stub_store.interrupt = function(id: string)
	note(`stop:{id}`)
end
stub_store.open = function(_id: string?) end
-- The host's lane views: a watched chat says its id in its transcript.
local stub_lanes = lanes :: any
stub_lanes.on_screen = function(slot: string, shown: boolean)
	note(`on_screen:{slot}:{shown}`)
end
local SLOTS: { [string]: string } = {}
stub_lanes.watch = function(slot: string, id: string?, frozen: boolean?, _chat: string?)
	note(`watch:{id or "none"}{if frozen then ":frozen" else ""}`)
	if id then
		SLOTS[id] = slot
		-- (A subagent's doc as the host publishes it: no chat, so no folder or device; its reply names a file in its parent's.)
		local sub = string.find(id, "--sub--", 1, true) ~= nil
		lanes.view(slot).messages:set({ { id = `{id}-m`, role = "assistant", text = if sub then `This is {id}\n\n/proj/notes.md` else `This is {id}` } })
		if sub then
			lanes.view(slot).session:set({ id = id, state = "ready" })
		-- (A side chat as the host publishes it: side-a runs Codex's GPT-6.1.)
		elseif id == "side-a" then
			lanes.view(slot).session:set({ id = id, state = "ready", harness = "codex", model = "codex/gpt-6.1", effort = "medium", access = "edits", project = "p1", device = "d", branch = "feature", cwd = "/proj/.zeron/worktrees/feature", running = false, steers = true, context_tokens = 52000, context_window = 200000 })
			lanes.view(slot).stats:set({ turns = 2, last = { tps = "48", output = "900" } })
		elseif id == "side-t" then
			lanes.view(slot).session:set({ id = id, state = "ready", harness = "claude-code", model = "claude-code/opus-5.5", project = "p1", device = "d", running = true })
			local subs = {}
			for i, part in { "accounts", "cloud", "updates", "misc" } do
				table.insert(subs, { ref = `side-t--sub--{i}`, call = `call-{i}`, title = `Audit: {part}`, status = "running", model = "sonnet", at = NOW - 30 })
			end
			lanes.view(slot).subagents:set(subs)
		end
	end
end
local function side_says(fields: { [string]: any })
	local session = lanes.view("tab1").session
	local now = table.clone(session:peek() or {})
	for k, v in fields do
		now[k] = v
	end
	session:set(now)
end
ui.command { id = "side_running", title = "The side chat runs", run = function()
	side_says({ running = true })
end }
ui.command { id = "side_stopped", title = "Its turn stopped short", run = function()
	side_says({ stopped = true })
end }
ui.command { id = "lane_mentions_subagent", title = "The side chat's reply names its own subagent", run = function()
	ui.shared("chat.subagents", {} :: { any }):set({ { ref = "chat-1--sub--1", title = "Scan the whole repository", status = "running", agent = "claude", kind = "Explore" } })
	lanes.view("tab1").subagents:set({ { ref = "side-a--sub--1", title = "Find every goal card renderer", status = "running", agent = "claude", kind = "Explore", model = "claude-haiku-5-5" } })
	lanes.view("tab1").messages:set({ { id = "lm1", role = "assistant", text = "**Find every goal card renderer** looks for where the card draws, and Scan the whole repository is the page's." } })
end }
ui.command { id = "side_compacts", title = "It compacts", run = function()
	side_says({ compaction_wait = { phase = "compacting" } })
end }
ui.command { id = "side_queue_with_file", title = "A message with a file waits in its queue", run = function()
	side_says({ queue = { { id = "q2", text = "Queued words" } } })
end }
ui.command { id = "side_queue_one", title = "A message waits in its queue", run = function()
	side_says({ queue = { { id = "q1", text = "Queued words" } } })
end }
ui.command { id = "side_steer_lands", title = "Its steered message joins its transcript", run = function()
	lanes.view("tab1").messages:push({ id = "q1", role = "user", text = "Queued words" })
	side_says({ queue = {} })
end }
ui.command { id = "side_approval", title = "It asks for approval", run = function()
	side_says({ ask = { request = "r1", kind = "approval", approval = { title = "Run this command?", command = "rm -rf build", cwd = "/proj" } } })
end }
ui.command { id = "side_question", title = "It asks a question", run = function()
	side_says({ ask = { request = "r2", kind = "question", question = { header = "Question", text = "Which branch?", options = { { value = "main", label = "main" }, { value = "fix", label = "A new branch" } } } } })
end }
ui.command { id = "side_todos", title = "It has todos", run = function()
	side_says({ todos = { { id = "t1", text = "Read the tests", status = "in_progress" } } })
end }
ui.command { id = "side_attach_passage", title = "A passage attached to it", run = function()
	require("@app/screens/chat/shared").attach_quote({ text = "the whole passage", who = "Reply" }, "side-a")
end }
-- A passage mentioned in its draft (upstream's `chat_lane_quotes_*`, now its chat's draft): its line, the whole passage kept by it.
ui.command { id = "side_quote_in_draft", title = "A passage mentioned in its draft", run = function()
	local shared = require("@app/screens/chat/shared")
	shared.set_draft_of("side-a", "quotes", { ["> the whole…"] = "the whole passage" })
	shared.set_draft_of("side-a", "text", "> the whole…")
end }
-- What's selected (the host reads it, which a fixture can't): a test sets
-- `fake_selection` to `{ text, top, bottom }`, each line `{ x, y, w, h }`.
local SelectionMenu = require("@ds/selection_menu")
local fake_selection = ui.state("fake_selection", nil :: any)
SelectionMenu.read = function(): any
	local sel = fake_selection:peek()
	return if type(sel) == "table" and type(sel.text) == "string" and string.find(sel.text, "%S") then sel else nil
end
SelectionMenu.clear = function()
	fake_selection:set(nil)
end
ui.command { id = "side_edit_lost", title = "Its edit let go", run = function()
	side_says({ queue = { { id = "q1", text = "Queued words" } } })
end }
ui.command { id = "side_on_box", title = "It runs on another computer", run = function()
	side_says({ device = "box" })
end }
ui.command { id = "side_offline", title = "Its device goes away", run = function()
	side_says({ state = "offline" })
end }
ui.command { id = "side_fast", title = "It runs on Fast, in plan mode", run = function()
	side_says({ fast = true, plan = true })
end }
ui.command { id = "side_failed", title = "A message of its didn't go", run = function()
	lanes.view("tab1").messages:push({ id = "lost1", role = "user", text = "Lost on the way", waiting = "failed" })
end }
ui.command { id = "side_long", title = "Its conversation runs long", run = function()
	for i = 1, 30 do
		lanes.view("tab1").messages:push({ id = `long-u{i}`, role = "user", text = `Question {i}` })
		lanes.view("tab1").messages:push({ id = `long-a{i}`, role = "assistant", text = `Answer {i}, a line of reply.` })
	end
end }
ui.command { id = "side_renamed", title = "It's renamed", run = function()
	children[#children - 1].title = "Renamed by a person"
	publish()
end }
ui.command { id = "side_rests", title = "It rests", run = function()
	children[#children - 1].status = nil
	publish()
end }
ui.command { id = "side_no_project", title = "It works in no project", run = function()
	side_says({ project = ui.null })
end }
ui.command { id = "send_mod_enter", title = "⌘↩ sends", run = function()
	require("@app/screens/settings/prefs").send_with:set("mod_enter")
end }
ui.command { id = "escape_stops", title = "Escape stops the agent", run = function()
	require("@app/screens/settings/prefs").escape_stops:set(true)
end }
ui.command { id = "lane_find", title = "⌘F", run = function()
	note(`find:{Panel.find_in_lane()}`)
end }
ui.command { id = "lane_model", title = "⌘/", run = function()
	note(`model:{Panel.model_in_lane()}`)
end }
local test_parent_branch = ui.state("test_parent_branch", "feature")
ui.command { id = "parent_on_branch", title = "The parent works on another branch", run = function()
	local b = test_parent_branch:peek()
	parent_place = { branch = if b == "" then nil else b, cwd = parent_place.cwd }
	publish()
end }
ui.command { id = "lane_effort_up", title = "⌘=", run = function()
	note(`effort:{Panel.effort_in_lane(1)}`)
end }
stub_store.retry = function(id: string, message: string)
	note(`retry:{id}:{message}`)
end
local function spawned(status: string)
	local msgs = table.clone(store.messages:peek() :: any)
	local reply = table.clone(msgs[2])
	local tools = table.clone(reply.tools)
	local spawn = { id = "t4", kind = "agent", verb = "Ran a subagent", subagent = { ref = "chat-1--sub--3", title = "Label Orion and Taurus", status = status, background = "true" } }
	local at: number? = nil
	for i, t in tools do
		if t.id == "t4" then
			at = i
		end
	end
	if at then
		tools[at] = spawn
	else
		table.insert(tools, spawn)
	end
	reply.tools = tools
	msgs[2] = reply
	store.messages:set(msgs)
end
ui.command { id = "agent_background", title = "A background agent runs", run = function()
	spawned("running")
end }
ui.command { id = "agent_done", title = "The background agent finished", run = function()
	spawned("done")
end }
ui.command { id = "lead_busy", title = "The lead's turn runs", run = function()
	local s = table.clone(store.session:peek() :: any)
	s.running = true
	s.in_flight = true
	store.session:set(s)
end }
ui.command { id = "relay_queued", title = "The first message waits in the lead's queue", run = function()
	local s = table.clone(store.session:peek() :: any)
	s.queue = { { id = "r1", text = "Use the Latin names", relay = true } }
	store.session:set(s)
end }
local relayed = 0
local refused = 0
stub_store.message_agent = function(session: string, subagent: string, title: string, text: string): any
	note(`message_agent:{session}:{subagent}:{title}:{text}`)
	if text == "Too late" then
		refused += 1
		return settled(false, if refused == 1 then "agent_message.finished" else "failed")
	end
	relayed += 1
	return settled(true, `relay-r{relayed}`)
end
local function agent_says(row: any)
	local slot = SLOTS["chat-1--sub--3"]
	if slot then
		lanes.view(slot).messages:push(row)
	end
end
ui.command { id = "relay_sent", title = "The lead passed the first message on", run = function()
	agent_says({ id = "relay-r1", role = "user", text = "Use the Latin names", relay = "sent" })
end }
ui.command { id = "agent_replies", title = "The agent answers", run = function()
	agent_says({ id = "a-r1", role = "assistant", text = "Latin names it is." })
end }
ui.command { id = "relay_reworded", title = "The lead passed the second message on in its own words", run = function()
	agent_says({ id = "relay-r2", role = "user", text = "Please use the Latin names.", relay = "sent" })
end }
ui.command { id = "relay_missed", title = "The lead's turn ended without passing the third on", run = function()
	agent_says({ id = "relay-r3", role = "user", text = "Sort them too", relay = "not_sent" })
end }
ui.command { id = "side_find", title = "Find in the side chat", run = function()
	local slot = SLOTS["side-a"]
	if slot then
		require("@app/screens/chat/lane_tab").open_find({ id = slot })
	end
end }
ui.command { id = "side_relay", title = "The side chat's transcript holds a relay", run = function()
	local slot = SLOTS["side-a"]
	if slot then
		lanes.view(slot).messages:push({ id = "relay-row", role = "system", line = "relay", title = "Label Orion and Taurus", text = "Use the Latin names", created = ui.now() / 1000 })
	end
end }

-- `@` and `/`: what's in the project, what the agent lists.
local files_stub = require("@app/screens/files/api") :: any
files_stub.search = function(target: any, query: string): any
	note(`search:{target.chat or target.space or "?"}:{query}`)
	note(`search_on:{target.device or "here"}`)
	local found = {}
	for _, path in { "src/lib.rs", "README.md" } do
		if query == "" or string.find(string.lower(path), string.lower(query), 1, true) then
			table.insert(found, { path = path, dir = false })
		end
	end
	return settled(true, found)
end
local invocations_stub = require("@app/screens/chat/invocations") :: any
invocations_stub.read = function(harness: string, target: any): any
	note(`invocations:{harness}:{target.chat or target.space or "?"}`)
	return settled(true, {
		rows = {
			{ kind = "command", name = "review", label = "/review", detail = "Review the diff", link = "[/review](zeron-invoke:review)" },
			{ kind = "command", name = "config", label = "/config", detail = "Open config panel", link = "[/config](zeron-invoke:config)" },
		},
	})
end
stub_store.queue = function(id: string, op: any)
	note(`queue:{id}:{op.op}:{op.item}`)
end
stub_store.queue_edit = function(id: string, item: string): any
	note(`queue_edit:{id}:{item}`)
	side_says({ queue = { { id = item, text = "Queued words", editing = true } } })
	return settled(true, {
		text = "Queued words",
		attachments = if item == "q2"
			then { { path = "/host/uploads/ea958e1e-note.txt", name = "note.txt", kind = "file", on_host = true } }
			else nil,
	})
end
stub_store.queue_finish = function(id: string, item: string, action: string, text: string?, attachments: { any }?): any
	local files = ""
	if attachments then
		local paths = {}
		for _, a in attachments do
			table.insert(paths, `{a.path}{if a.on_host then "@host" else ""}`)
		end
		files = `:files={table.concat(paths, ",")}`
	end
	note(`queue_finish:{id}:{item}:{action}:{text or ""}{files}`)
	side_says({ queue = { { id = item, text = if action == "commit" then text else "Queued words" } } })
	return settled(true, nil)
end
stub_store.approve = function(id: string, request: string, scope: string)
	note(`approve:{id}:{request}:{scope}`)
end
stub_store.answer = function(id: string, request: string, _answer: any)
	note(`answer:{id}:{request}`)
end
local stub_toast = ds.toast :: any
stub_toast.show = function(t: any): number
	note(`toast:{t.title}`)
	return 0
end

local menu_of = ui.state("test_menu_of", "")
local menu_labels = ui.state("test_menu_labels", "")
local menu_pick = ui.state("test_menu_pick", "")
local function tab_entries(): { any }
	for _, t in require("@app/screens/panel/state").of("chat:chat-1").tabs do
		if t.chat == menu_of:peek() then
			return Panel.tab_menu(t)
		end
	end
	return {}
end
ui.command { id = "tab_menu", title = "Tab menu", run = function()
	local out = {}
	for _, e in tab_entries() do
		table.insert(out, if e.separator then "---" elseif e.heading then `#{e.heading}` else e.label)
	end
	menu_labels:set(table.concat(out, ","))
end }
ui.command { id = "tab_menu_pick", title = "Tab menu pick", run = function()
	for _, e in tab_entries() do
		if e.label == menu_pick:peek() and e.on_select then
			e.on_select()
		end
	end
end }
local panel_state = require("@app/screens/panel/state")
do
	local said = ui.shared("chat.subagents", {} :: { any })
	ui.effect(function()
		said:set(require("@app/screens/chat/lanes").subagents_of(require("@app/screens/chat/store").messages:get()))
	end)
end
local was_active: string? = nil
ui.command { id = "panel_home", title = "Panel home", run = function()
	was_active = panel_state.of("chat:chat-1").active
	panel_state.activate("chat:chat-1", nil)
end }
ui.command { id = "panel_back", title = "Back to the tab", run = function()
	panel_state.activate("chat:chat-1", was_active)
end }
ui.command { id = "fork_fails", title = "Forks fail", run = function()
	fork_fails:set(true)
end }
ui.command { id = "many", title = "Many side chats", run = function()
	for i = 1, 10 do
		table.insert(children, { id = `side-{i}`, parent = "chat-1", title = `Side {i}`, device = "d", updated = NOW - 1000 - i, created = NOW - 2000 })
	end
	publish()
end }
ui.command { id = "open_delegate", title = "Open a delegated child", run = function()
	table.insert(children, { id = "dg-1", parent = "chat-1", title = "Port the parser", kind = "agent", delegation = "running", delegated_by = "chat-1", harness = "codex", mark = "openai", agent = "openai", device = "d", updated = NOW, created = NOW })
	publish()
	lanes.open_child("chat-1", "dg-1")
end }
do
	local Threads = require("@app/screens/chat/threads")
	local edits = ui.state("threads_edit_args", nil :: any)
	local refuse = false
	Threads.host = {
		follow = function(chats: { string })
			note(`follow:{table.concat(chats, "+")}`)
		end,
		call = function(name: string, args: any): any
			note(`{name}:{args.step or ""}:{args.state or ""}`)
			if name == "threads.edit" then
				edits:set(args)
				if refuse then
					return settled(false, { message = "Step no longer exists" })
				end
			end
			return settled(true, nil)
		end,
	}
	local published = ui.shared("chat.threads", {} :: any)
	local function publish_threads(all: any)
		published:set(require("@app/threads_listed").leads(all))
	end
	ui.command { id = "threads_refuse", title = "The engine refuses a plan edit", run = function()
		refuse = true
	end }
	ui.command { id = "threads_pending", title = "chat-1's plan waits for approval", run = function()
		local all = table.clone(published:peek())
		local entry = table.clone(all["chat-1"])
		entry.plan = table.clone(entry.plan)
		entry.plan.pending = true
		all["chat-1"] = entry
		publish_threads(all)
	end }
	ui.command { id = "threads_ask", title = "dg-ask's question is pending", run = function()
		ui.shared("chat.waiting", {} :: any):set({
			{ key = "w-ask", chat = "dg-ask", request = "r-ask", kind = "ask", title = "Add rate limiting to checkout", ask = { kind = "question", question = { text = "Redis or in memory for the counts?" } } },
		})
	end }
	local function owned(id: string, status: string, delegation: string): any
		return { id = id, parent = "chat-1", title = id, kind = "agent", status = status, delegation = delegation, delegated_by = "chat-1", harness = "codex", mark = "openai", agent = "openai", device = "d", updated = NOW, created = NOW }
	end
	ui.command { id = "threads_seed", title = "chat-1 owns threads in every group", run = function()
		for _, c in { owned("dg-review", "idle", "completed"), owned("dg-ask", "input", "running"), owned("dg-fail", "failed", "failed"), owned("dg-run", "working", "running"), owned("dg-done", "idle", "completed") } do
			table.insert(children, c)
		end
		publish()
		publish_threads({ ["chat-1"] = { plan = { overview = "Four changes", pending = false, order = { "s1", "s2", "s5", "s6" }, progress = { done = 0, total = 3 } }, rows = {
			{ key = "step:s1", kind = "owned", read_only = false, chat = "dg-review", step = "s1", number = 1, title = "Add CSV export to orders", spec = "Export orders as CSV", role = "worker", locked = true, state = "readyForReview", line = "PR is ready for review", mark = "claude", model = "sonnet", updated = NOW - 2400 },
			{ key = "owned:dg-ask", kind = "owned", read_only = false, chat = "dg-ask", step = "s2", number = 2, title = "Add rate limiting to checkout", spec = "Limit checkout requests", role = "worker", locked = true, state = "waitingOnYou", line = "Where should the rate limiter keep its counts?", mark = "claude", updated = NOW - 780 },
			{ key = "owned:dg-fail", kind = "owned", read_only = false, chat = "dg-fail", title = "Fix flaky cart total test", state = "failed", line = "The suite would not start", mark = "openai", updated = NOW - 660 },
			{ key = "owned:dg-run", kind = "owned", read_only = false, chat = "dg-run", title = "Upgrade the date library", state = "working", line = "Update 23 call sites", mark = "openai", model = "gpt-6.1", updated = NOW - 900 },
			{ key = "step:s5", kind = "step", read_only = false, step = "s5", number = 5, title = "Write the release notes", spec = "Notes for the release", role = "general", state = "planned", line = "After the four changes land" },
			{ key = "owned:dg-done", kind = "owned", read_only = false, chat = "dg-done", title = "Docs refresh", state = "done", updated = NOW - 5000 },
			{ key = "step:s6", kind = "step", read_only = false, step = "s6", number = 6, title = "An old idea", spec = "", role = "research", state = "skipped" },
			{ key = "peer:peer-1", kind = "peer", read_only = true, chat = "peer-1", title = "A peer thread", state = "readyForReview", updated = NOW - 120 },
		} } })
	end }
	ui.command { id = "theme_dark", title = "Dark theme", run = function() ui.theme.follow_system(false); ui.theme.current:set("zeron-dark") end }
	ui.command { id = "threads_many", title = "chat-1 owns two hundred threads, most of them in batches", run = function()
		local rows: { any } = {}
		local function add(id: string, title: string, st: string, ago: number, line: string?)
			table.insert(rows, { key = `owned:{id}`, kind = "owned", read_only = false, chat = id, title = title, state = st, line = line, mark = "openai", updated = NOW - ago })
		end
		add("m-run", "Translate guides: finish batch 10 (resume the interrupted run)", "working", 180, "Checking lineup 214")
		for i = 1, 60 do
			add(`m-verify-{i}`, string.format("Translate guides: verify batch %02d", i), if i % 9 == 0 then "failed" else "waitingOnYou", 1200 + i * 180, if i % 9 == 0 then "The run stopped" else "Two lineups disagree on the carry unit")
		end
		for i = 1, 48 do
			add(`m-page-{i}`, string.format("Ship the shop: product page %02d", i), "waitingOnYou", 12000 + i * 120, "Approve a run of the image resizer?")
		end
		for i = 1, 50 do
			add(`m-draft-{i}`, string.format("Translate guides: draft batch %02d", i), "readyForReview", 3600 + i * 240)
		end
		for i, t in { "Pricing page copy pass", "Migrate settings to v2", "Sketch onboarding flow", "Audit image sizes", "Write release notes" } do
			add(`m-one-{i}`, t, "readyForReview", 1800 + i * 660, "Ready, 3 files changed")
		end
		for i = 1, 3 do
			add(`m-old-{i}`, `Translate guides: verify batch 9{i}`, "cancelled", 14400 + i)
		end
		publish_threads({ ["chat-1"] = { rows = rows } })
	end }
	ui.command { id = "threads_away", title = "Finished threads are archived; one is kept, one is being read", run = function()
		local all = table.clone(published:peek())
		local entry = table.clone(all["chat-1"])
		entry.rows = table.clone(entry.rows)
		for i, r in entry.rows do
			if r.step == "s1" then
				entry.rows[i] = table.clone(r)
				entry.rows[i].kept = "the CSV columns need your eye"
			elseif r.chat == "dg-run" then
				entry.rows[i] = table.clone(r)
				entry.rows[i].state, entry.rows[i].reading = "readyForReview", true
			end
		end
		entry.archived_count = 2
		entry.archived = {
			{ chat = "dg-gone", title = "Rename the cart module", at = os.time() - 60, created = NOW - 9000, settled = true },
			{ chat = "dg-older", title = "Check the old links", at = os.time() - 3 * 86400, created = NOW - 90000, settled = false },
		}
		all["chat-1"] = entry
		publish_threads(all)
	end }
	ui.command { id = "threads_open", title = "Open chat-1's Threads tab", run = function()
		Threads.open("chat-1")
	end }
	local function patch_rows(f: (r: any) -> any?)
		local all = table.clone(published:peek())
		local entry = table.clone(all["chat-1"])
		local rows = {}
		for _, r in entry.rows do
			table.insert(rows, f(table.clone(r)) or r)
		end
		entry.rows = rows
		all["chat-1"] = entry
		publish_threads(all)
	end
	ui.command { id = "threads_move", title = "Step 5 starts; step 2 fails", run = function()
		patch_rows(function(r: any): any?
			if r.step == "s5" then
				r.state = "working"
				r.chat = "dg-five"
				r.key = "owned:dg-five"
				r.line = "Drafting the notes"
				r.turn_started_at = os.time() - 3725
				return r
			elseif r.step == "s2" then
				r.state = "failed"
				r.line = "The limiter would not build"
				return r
			end
			return nil
		end)
	end }
	ui.command { id = "threads_new_turn", title = "Step 5's thread starts another turn", run = function()
		patch_rows(function(r: any): any?
			if r.step == "s5" then
				r.turn_started_at = os.time() - 5
				return r
			end
			return nil
		end)
	end }
	ui.command { id = "threads_fixed", title = "The flaky test's thread is ready for review", run = function()
		patch_rows(function(r: any): any?
			if r.chat == "dg-fail" then
				r.state = "readyForReview"
				return r
			end
			return nil
		end)
	end }
	ui.command { id = "threads_rerun", title = "Step 1 runs again on a new thread", run = function()
		patch_rows(function(r: any): any?
			if r.step == "s1" then
				r.state = "working"
				r.chat = "dg-review-2"
				r.attempt = 2
				r.earlier = { { id = "dg-review", title = "Add CSV export to orders" } }
				r.line = "Second try"
				return r
			end
			return nil
		end)
	end }
	ui.command { id = "threads_rounds", title = "chat-1's first plan closed when a new goal came; its review step is left", run = function()
		for _, c in { owned("dg-old1", "idle", "completed"), owned("dg-old2", "idle", "completed") } do
			table.insert(children, c)
		end
		publish()
		local all = table.clone(published:peek())
		local entry = table.clone(all["chat-1"])
		entry.plan = table.clone(entry.plan)
		entry.plan.number = 2
		entry.plan.review = 1
		entry.plan.closed = {
			{ number = 1, done = 1, total = 3, review = 1, overview = "Port the parser first", written = NOW - 7200, closed = NOW - 1200, ran = 6120, ["until"] = "u-goal2", order = { "c1", "c2", "c3" }, rows = {
				{ key = "step:c1", kind = "owned", read_only = false, chat = "dg-old1", step = "c1", plan = 1, number = 1, title = "Port the old parser", state = "readyForReview", line = "Ready to look at", mark = "claude", updated = NOW - 3000 },
				{ key = "step:c2", kind = "owned", read_only = false, chat = "dg-old2", step = "c2", plan = 1, number = 2, title = "Retire the old docs", state = "done", mark = "claude", updated = NOW - 2000 },
				{ key = "step:c3", kind = "step", read_only = false, step = "c3", plan = 1, number = 3, title = "Bench the new parser", spec = "", state = "planned", mark = "claude", model = "claude-opus-5-5" },
			} },
		}
		all["chat-1"] = entry
		publish_threads(all)
	end }
	ui.command { id = "threads_long", title = "chat-1's plan grows to eleven steps", run = function()
		local all = table.clone(published:peek())
		local entry = table.clone(all["chat-1"])
		entry.plan = table.clone(entry.plan)
		entry.plan.order = table.clone(entry.plan.order)
		entry.rows = table.clone(entry.rows)
		for i = 1, 7 do
			table.insert(entry.plan.order, `n{i}`)
			table.insert(entry.rows, { key = `step:n{i}`, kind = "step", read_only = false, step = `n{i}`, number = 4 + i, title = `Later step {i}`, spec = "", role = "worker", state = "planned" })
		end
		all["chat-1"] = entry
		publish_threads(all)
	end }
	ui.command { id = "threads_extras", title = "Rows carry attempts, turn facts and a quiet spell", run = function()
		patch_rows(function(r: any): any?
			if r.step == "s1" then
				r.attempt = 2
				r.earlier = { { id = "dg-old", title = "Add CSV export, first try" } }
				r.turn = { ms = 125000, tools = 3, failed = 1 }
				return r
			elseif r.chat == "dg-run" then
				r.quiet_since = NOW - 360
				return r
			end
			return nil
		end)
	end }
end
ui.command { id = "open_late", title = "Open a child not yet listed", run = function()
	lanes.open_child("chat-1", "late-1")
end }
ui.command { id = "late_arrives", title = "The late child is listed", run = function()
	table.insert(children, { id = "late-1", parent = "chat-1", title = "Late thread", kind = "agent", created_by = "chat-1", device = "d", updated = NOW, created = NOW })
	publish()
end }
ui.command { id = "open_agent_label", title = "Open an agent by its label", run = function()
	lanes.open_agent_of("chat-1", "read  the docs")
end }
ui.command { id = "route_away", title = "Another chat open", run = function()
	route.open_session("chat-2")
end }
ui.command { id = "panel_hide", title = "Hide the panel", run = function()
	require("@app/screens/shell/view").set_files(false)
end }
ui.command { id = "panel_show", title = "Show the panel", run = function()
	require("@app/screens/shell/view").set_files(true)
end }
local plan_shown = ui.state("test_plan_card", false)
ui.command { id = "show_plan", title = "A lead's plan in its transcript", run = function()
	plan_shown:set(true)
end }
local function plan_tool(id: string): any
	return { id = id, kind = "mcp", verb = "Wrote the plan", plan = "write", call = 'zeron · plan\n{\n  "action": "write"\n}' }
end
local plan_messages = ui.state("test_plan_messages", {
	{ id = "lead-0", role = "assistant", text = "", blocks = {
		{ id = "b0", kind = "tools", tools = { { id = "t-read", kind = "read", verb = "Read", target = "README.md" }, plan_tool("t-old") } },
	} },
	{ id = "lead-1", role = "assistant", text = "", blocks = {
		{ id = "b1", kind = "text", text = "Here's the plan. Nothing starts until you approve it." },
		{ id = "b2", kind = "tools", tools = { plan_tool("t-new") } },
	} },
} :: any)
local function delegate_tool(id: string, ref: string, title: string, step: string?): any
	local input = if step then `\n  "stepId": "{step}",` else ""
	return { id = id, kind = "delegate", verb = "Delegated", target = title, call = `zeron · delegate_task\n\{{input}\n  "title": "{title}"\n\}`, delegate = { ref = ref, title = title } }
end
local RUN: { any } = {
	{ id = "lead-2", role = "assistant", text = "", blocks = {
		{ id = "b3", kind = "tools", tools = { delegate_tool("d-1", "dg-review", "Add CSV export to orders", "s1"), delegate_tool("d-2", "dg-ask", "Add rate limiting to checkout", "s2"), delegate_tool("d-3", "dg-fail", "Fix flaky cart total test", nil) } },
	} },
	{ id = "p-review", role = "user", from_chat = "dg-review", clock = "4:19 PM", text = "A note from the export thread." },
	{ id = "h-review", role = "user", from_chat = "dg-review", steps = { "dg-review" }, clock = "4:20 PM", text = 'Step "Add CSV export to orders" (stepId s1) finished a turn on its thread dg-review.\nTurn: 2m 5s, 3 tool calls, 1 failed.\n\n> The export works for orders and refunds.\n\nRead it with read_thread, then mark the step done or skipped with the plan tool, action "step", or tell the thread what is still missing with send_message_to_thread.' },
	{ id = "p-fail", role = "user", from_chat = "dg-fail", clock = "4:21 PM", text = "The suite would not start." },
}
ui.command { id = "plan_run", title = "The lead runs two steps and hears back", run = function()
	local now = table.clone(plan_messages:peek())
	for _, m in RUN do
		table.insert(now, m)
	end
	plan_messages:set(now)
end }
ui.command { id = "plan_forget", title = "The plan write is compacted away", run = function()
	local now = {}
	for _, m in plan_messages:peek() do
		if m.id ~= "lead-0" and m.id ~= "lead-1" then
			table.insert(now, m)
		end
	end
	plan_messages:set(now)
end }
ui.command { id = "plan_rounds", title = "The first plan's write and its step's handback, then the goal that closed it", run = function()
	local now = {}
	for _, m in plan_messages:peek() do
		if m.id == "lead-1" then
			table.insert(now, { id = "lead-old", role = "assistant", text = "", blocks = {
				{ id = "bo", kind = "tools", tools = { delegate_tool("d-old", "dg-old1", "Port the old parser", "c1") } },
			} })
			table.insert(now, { id = "h-old", role = "user", from_chat = "dg-old1", steps = { "dg-old1" }, clock = "3:10 PM", text = 'Step "Port the old parser" (stepId c1) finished a turn on its thread dg-old1.\n\n> The old parser is ported.\n\nRead it with read_thread, then mark the step done or skipped with the plan tool, action "step", or tell the thread what is still missing with send_message_to_thread.' })
			table.insert(now, { id = "u-goal2", role = "user", text = "Now make the bench run on release day." })
			table.insert(now, { id = "h-late", role = "user", from_chat = "dg-old1", steps = { "dg-old1" }, clock = "3:40 PM", text = 'Step "Port the old parser" (stepId c1; Plan 1, step 1) finished a turn on its thread dg-old1.\n\n> The tests for the old parser pass too.\n\nRead it with read_thread, then mark the step done or skipped with the plan tool, action "step", or tell the thread what is still missing with send_message_to_thread.' })
		end
		table.insert(now, m)
	end
	plan_messages:set(now)
end }
ui.command { id = "plan_forget_old", title = "The first plan's write is compacted away", run = function()
	local now = {}
	for _, m in plan_messages:peek() do
		if m.id ~= "lead-0" then
			table.insert(now, m)
		end
	end
	plan_messages:set(now)
end }
local MORE: { any } = {
	{ id = "h-many", role = "user", from_chat = "dg-ask", steps = { "dg-review", "dg-ask" }, clock = "4:30 PM", text = 'Step "Add CSV export to orders" (stepId s1) finished a turn on its thread dg-review.\nTurn: 1m 2s, 2 tool calls, 0 failed.\n\n> The CSV has a header row now.\n\nStep "Add rate \\"limiting\\"" (taskStepId s2) was cancelled on its thread dg-ask.\n\nRead them with read_thread, then mark each step done or skipped with the plan tool, action "step", or tell its thread what is still missing with send_message_to_thread.' },
	{ id = "h-mixed", role = "user", from_chat = "dg-ask", steps = { "dg-ask" }, wake = { "dg-fail" }, clock = "4:31 PM", text = 'Step "Add rate limiting to checkout" (stepId s2) failed on its thread dg-ask.\n\n> Redis is not reachable.\n\nDelegated task dg-fail ("Fix flaky cart total test") completed.\n\n> The flaky test is fixed.\n\nRead it with read_thread, then send the thread a fix with send_message_to_thread, run the step again with delegate_task and stepId s2, or mark it skipped with the plan tool. Use task_status with taskId dg-fail to read the result.' },
}
ui.command { id = "plan_retry", title = "The lead starts step 2 twice, then a start of step 5 fails", run = function()
	local now = table.clone(plan_messages:peek())
	local failed = delegate_tool("d-6", "", "Write the release notes", "s5")
	failed.delegate = nil
	failed.failed = true
	table.insert(now, { id = "lead-3", role = "assistant", text = "", blocks = {
		{ id = "b4", kind = "tools", tools = { delegate_tool("d-4", "dg-ask", "Add rate limiting to checkout", "s2"), delegate_tool("d-5", "dg-ask", "Add rate limiting to checkout", "s2") } },
		{ id = "b5", kind = "text", text = "Step 5 next." },
		{ id = "b6", kind = "tools", tools = { failed } },
		{ id = "b7", kind = "tools", summary = "Called 1 tool", tools = { { id = "m-1", kind = "mcp", verb = "Marked step done", step = "s2", step_state = "done" } } },
	} })
	plan_messages:set(now)
end }
ui.command { id = "plan_long", title = "The plan's reply says a lot before the plan, and the chat goes on after it", run = function()
	local words = {}
	for i = 1, 40 do
		table.insert(words, `Paragraph {i} of why the plan is shaped this way.`)
	end
	local now = {}
	for _, m in plan_messages:peek() do
		if m.id == "lead-1" then
			m = table.clone(m)
			m.blocks = table.clone(m.blocks)
			m.blocks[1] = { id = "b1", kind = "text", text = table.concat(words, "\n\n") }
		end
		table.insert(now, m)
	end
	for i = 1, 12 do
		table.insert(now, { id = `after-{i}`, role = "assistant", text = "", blocks = { { id = `a{i}`, kind = "text", text = `Later reply {i}.` } } })
	end
	plan_messages:set(now)
end }
local plan_find = require("@app/screens/chat/find").bind("fixture.plan.find", plan_messages, function(): boolean
	return true
end, "plan-find", function(): string?
	return "chat-1"
end)
ui.command { id = "plan_find_open", title = "Find in the plan's transcript", run = function()
	plan_find.open()
end }
ui.command { id = "plan_more", title = "Two steps hear back in one message; a wake mixes a step and a plain task", run = function()
	local now = table.clone(plan_messages:peek())
	for _, m in MORE do
		table.insert(now, m)
	end
	plan_messages:set(now)
end }

-- The spawns as a transcript shows them (cards, with their open state).
local cards_shown = ui.state("test_lanes_cards", false)
ui.command { id = "show_cards", title = "Spawn cards", run = function()
	cards_shown:set(true)
end }
ui.command { id = "open_fork", title = "Open a fork", run = function()
	table.insert(children, { id = "fork-1", parent = "chat-1", title = "Try the other way", kind = "fork", device = "d", updated = NOW, created = NOW })
	publish()
	lanes.open_child("chat-1", "fork-1")
end }
ui.command { id = "finish", title = "Subagent finishes", run = function()
	local now = table.clone(store.messages:peek()) :: any
	local reply = table.clone(now[2])
	local tools = table.clone(reply.tools)
	tools[1] = table.clone(tools[1])
	tools[1].subagent = { ref = "chat-1--sub--1", title = "scan the repo", status = "done" }
	reply.tools = tools
	now[2] = reply
	store.messages:set(now)
end }

-- Agent profiles, as the host lists and applies them (src/agent_profiles.rs):
-- Codex's two, the side chat's agent. Applied, the chat's session says it.
do
	local profiles = require("@app/screens/chat/composer_profiles")
	local function p(id: string, name: string): any
		return { id = id, name = name, harness = "codex", harness_label = "Codex", mark = "openai", options = {}, notes = "", instructions = "", tools_off = {} }
	end
	local LIST = { p("fixer", "Fixer"), p("lean", "Lean") }
	profiles.list:set({ state = "ready", profiles = LIST })
	local function applied(id: string?): any
		for _, x in LIST do
			if x.id == id then
				return { id = x.id, name = x.name, harness = x.harness, mark = x.mark, edited = false, savable = false, drift = {} }
			end
		end
		return ui.null
	end
	local function set_profile(chat: string, id: string?)
		local slot = SLOTS[chat]
		local s = if slot then lanes.view(slot).session:peek() else nil
		if s and s.id == chat then
			local next_s = table.clone(s)
			next_s.profile = applied(id)
			lanes.view(slot :: string).session:set(next_s)
		end
	end
	local host = table.clone(profiles.host)
	host.load = function() end
	host.apply = function(args: any): any
		note(`apply_profile:{args.id}:{args.profile or "none"}`)
		set_profile(args.id, args.profile)
		return settled(true, nil)
	end
	profiles.host = host
	ui.command { id = "side_a_on_fixer", title = "side-a runs on Fixer", run = function()
		set_profile("side-a", "fixer")
	end }
end

route.open_session("chat-1")
lanes.enabled:set(true)
lanes.visible:set(true)

local session = ui.state("test_lanes_session", { id = "chat-1", cwd = "/proj" } :: any)

return ui.row {
	w_full = true,
	h_full = true,
	gap = "$space.4",
	-- (As the shell's: a focus landing outside the panel ends its claim on the keys.)
	on_focus = function()
		Panel.focus_moved()
	end,
	-- (As the shell's root: the selection pill's Escape and Tab, then type to focus.)
	on_key = function(e: any): boolean
		local typing = require("@app/screens/chat/typing")
		if typing.pill_key(e) then
			return true
		end
		typing.key(e)
		return false
	end,
	ui.column {
		shrink = 0,
		p = "$space.3",
		gap = "$space.4",
		lanes.Card(),
		ui.row {
			gap = "$space.2",
			ui.div { id = "carry-session", w = 40, h = 20, on_drag = function(): any
				return { session = "chat-1" }
			end },
			ui.div { id = "carry-paths", w = 40, h = 20, on_drag = function(): any
				return { paths = { "src/lib.rs" }, root = "/proj" }
			end },
		},
		ui.column {
			id = "fixture-chips",
			w = 320,
			Activity {
				key = "fixture-chips",
				tools = function(): { any }
					return (store.messages:get()[2] :: any).tools
				end,
				live = function(): boolean
					return true
				end,
				open_subagent = function(sub: any)
					lanes.open_subagent("chat-1", sub)
				end,
			},
		},
		ui.show(
			cards_shown,
			ui.column {
				id = "fixture-cards",
				w = 320,
				Activity {
					key = "fixture-cards",
					tools = function(): { any }
						local out = {}
						for _, t in (store.messages:get()[2] :: any).tools do
							if t.kind == "agent" then
								table.insert(out, t)
							end
						end
						return out
					end,
					open_subagent = function(sub: any)
						lanes.open_subagent("chat-1", sub)
					end,
					threads = require("@app/screens/chat/shared").threads_for(function(): string?
						return "chat-1"
					end, function(): string?
						return "chat-1"
					end, function(): any
						return store.session:get()
					end),
				},
			}
		),
	},
	ui.presence(function(): string
		return if plan_shown:get() then "plan" else ""
	end, function(shown: string): Node
		if shown == "" then
			return ui.div {}
		end
		return ui.column {
			id = "fixture-plan",
			relative = true,
			w = 420,
			h = 860,
			ui.component(function(): Node
				return require("@ds/transcript").Transcript {
					messages = plan_messages,
					find = plan_find.marks(),
					threads = require("@app/screens/chat/shared").threads_for(function(): string?
						return "chat-1"
					end, function(): string?
						return "chat-1"
					end, function(): any
						return store.session:get()
					end),
				}
			end)({}),
			plan_find.Bar(),
		}
	end),
	ui.button { id = "outside-panel", "Outside the panel" },
	ui.text {
		id = "fixture-route",
		function(): string
			return route.chat:get().session or ""
		end,
	},
	ui.text {
		id = "subagent-count",
		function(): string
			return tostring(#lanes.subagents())
		end,
	},
	Panel.Panel {
		session = session,
		project = { id = "p1", path = "/proj", name = "proj" },
		grow = 1,
		h_full = true,
	},
}
