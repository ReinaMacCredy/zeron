ui.theme.strict("warn")
local ds = require("@ds")
ds.setup()
-- A picture whose read comes later (`kinds_image_lands`): stubbed before the page reads any.
local ReplyImages = require("@app/screens/chat/reply_images")
local image_waits: { (any) -> () } = {}
local host_read = ReplyImages.read
ReplyImages.read = function(target: any, path: string): any
	if path ~= "/work/atlas/late.png" then
		return host_read(target, path)
	end
	return {
		after = function(_self: any, ok: (any) -> (), _err: any)
			table.insert(image_waits, ok)
		end,
	}
end
local store = require("@app/screens/chat/store")
local route = require("@app/screens/shell/route")
local chat = require("@app/screens/chat")
local sessions = require("@account/sessions")
local files = require("@app/screens/files/api")
require("./cloud_stub")

local EFFORT = {
	{ value = "low", label = "Low" },
	{ value = "medium", label = "Medium" },
	{ value = "high", label = "High" },
}
store.catalog:set {
	state = "ready",
	harnesses = { { id = "claude-code", label = "Claude", mark = "claude" } },
	models = {
		{ value = "opus", label = "Opus", harness = "claude-code", efforts = EFFORT, effort = "high" },
		{ value = "sonnet", label = "Sonnet", harness = "claude-code", efforts = EFFORT, effort = "medium" },
		{
			value = "fusion",
			label = "Fusion",
			harness = "claude-code",
			efforts = EFFORT,
			effort = "high",
			fast = true,
			options = {
				{ id = "lead", label = "Lead", default = "fable", choices = { { id = "fable", label = "Fable 5.1" }, { id = "sol", label = "GPT-6 Sol" } } },
				{ id = "sidekick", label = "Sidekick", default = "swe-medium", choices = { { id = "swe-medium", label = "SWE-2 Medium" }, { id = "swe-high", label = "SWE-2 High" } } },
			},
		},
	},
}

local function long(n: number): { any }
	local out = {}
	for i = 1, n do
		table.insert(out, { id = `u{i}`, role = "user", text = `Question number {i}: how does part {i} work?` })
		table.insert(out, {
			id = `a{i}`,
			role = "assistant",
			text = `Part {i} works like this.\n\nIt reads its input, then it writes **its answer**, then it stops. That's the whole of part {i}.`,
			model = "Opus",
			at = `Sep 8, 4:{10 + i} PM`,
			copy = `Part {i} works like this.`,
			tools = { { id = `t{i}`, kind = "read", verb = "Read", target = `part{i}.rs` } },
		})
	end
	return out
end
local TRANSCRIPTS: { [string]: { any } } = {
	s1 = long(30),
	s2 = { { id = "x1", role = "user", text = "Hello there" }, { id = "x2", role = "assistant", text = "Hi! What shall we work on?", model = "Opus" } },
}
local META: { [string]: any } = {
	s1 = { title = "Long chat", project = "atlas", model = "opus", effort = "high", access = "full", plan = false },
	s2 = { title = "Short chat", project = "atlas", model = "sonnet", effort = "medium", access = "edits", plan = false },
}

local said: { string } = {}
local calls = ui.state("calls", "")
local function note(what: string)
	table.insert(said, what)
	calls:set(table.concat(said, ","))
end
local function mission_word(m: any): string
	if type(m) ~= "table" then
		return "off"
	end
	local size = if m.size and m.size ~= "medium" then `/{m.size}` else ""
	return `{if m.same_agents then "same" else "by_role"}/{if m.approve == false then "runs" else "asks"}{size}`
end
local function tandem_word(t: any): string
	if type(t) ~= "table" then
		return "off"
	end
	return `{t.model}/{t.effort or ""}{if t.device then `@{t.device}` else ""}`
end
-- (The composer's accounts: `agents.on_device` set by a test, what's asked of
-- the host noted.)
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
	stub_agents.target = function(device: string?)
		note(`target:{device or ""}`)
	end
	stub_agents.sign_in_to = function(id: string, provider: string)
		note(`sign_in_to:{id}:{provider}`)
	end
end
-- (Another device's home, as its engine lists it, a frame later; what's asked noted.)
do
	local stub_projects = require("@account/projects") :: any
	stub_projects.folders = function(device: string, path: string?): any
		note(`folders:{device}:{path or ""}`)
		return {
			after = function(_: any, done: (any) -> ())
				ui.after(0, function()
					done({ path = "/home/builder", entries = {} })
				end)
			end,
		}
	end
end
local function set_goal(id: string, goal: any)
	local now = table.clone(sessions.now:peek() :: any)
	local chats = table.clone(now.chats)
	for i, c in chats do
		if c.id == id then
			local row = table.clone(c)
			row.goal = goal
			chats[i] = row
		end
	end
	now.chats = chats
	sessions.now:set(now)
end
do
	local stub_sessions = sessions :: any
	stub_sessions.clear_goal = function(id: string): any
		note(`clear_goal:{id}`)
		set_goal(id, nil)
		return { after = function(_: any, done: (any) -> ()) done(nil) end }
	end
end

local function publish(id: string, patch: { [string]: any }?)
	local s = table.clone(META[id] or {})
	s.id = id
	s.state = if META[id] then "ready" else "missing"
	for k, v in patch or {} do
		s[k] = v
	end
	META[id] = s
	store.session:set(s)
end

local stub = store :: any
-- The engine says something of the open session: `test_patch`'s fields.
local test_patch = ui.state("test_patch", {} :: { [string]: any })
ui.command {
	id = "patch_open",
	title = "Patch the open session",
	run = function()
		local s = store.session:peek()
		if s and s.id then
			publish(s.id, test_patch:peek())
		end
	end,
}
-- ⌘= and ⌘− as the browser panel's zoom commands hand them on (`stepped`: whether a composer took it).
for name, by in { effort_up = 1, effort_down = -1 } do
	ui.command {
		id = name,
		title = name,
		run = function()
			ui.shared("stepped", false):set(require("@app/screens/chat/shared").step_effort_by(by))
		end,
	}
end
-- How the draft colours a fenced block (`test_fence`).
local test_fence = ui.state("test_fence", "")
ui.command {
	id = "fence_probe",
	title = "Colour a fence",
	run = function()
		local markdown = require("@ds/markdown_edit")
		local _, inside = markdown.highlight("```rust", 0)
		local spans, still = markdown.highlight("fn main() {}", inside)
		local said = {}
		for _, s in spans do
			table.insert(said, s[3])
			table.insert(said, if (s :: any).bg == "$zeron.code.wash" then "wash:yes" else "wash:no")
		end
		local _, closed = markdown.highlight("```", still)
		local _, unknown = markdown.highlight("```nosuchlanguage", 0)
		table.insert(said, `closed:{closed}`)
		table.insert(said, `unknown:{unknown}`)
		test_fence:set(table.concat(said, ","))
	end,
}
-- An agent with no plan mode (⇧Tab walks the window's controls there).
ui.command {
	id = "agent_without_plan",
	title = "An agent with no plan mode",
	run = function()
		local c = store.catalog:peek()
		local harnesses: { any } = {}
		for _, h in c.harnesses do
			local row = table.clone(h)
			row.supports_plan = false
			table.insert(harnesses, row)
		end
		store.catalog:set { state = "ready", harnesses = harnesses, models = c.models }
	end,
}
-- The open session with a dev server running in the background.
ui.command {
	id = "task_running",
	title = "A background process runs",
	run = function()
		local s = store.session:peek()
		if s and s.id then
			publish(s.id, { tasks = { { id = "bg1", kind = "process", name = "npm run dev", detail = ":5173", since = os.time() } } })
		end
	end,
}
do
	local lanes = require("@app/screens/chat/lanes") :: any
	local open_subagent = lanes.open_subagent
	lanes.open_subagent = function(session: string, sub: any)
		note(`open_subagent:{session}:{sub.ref}`)
		open_subagent(session, sub)
	end
	local open_lane = lanes.open
	lanes.open = function(session: string, lane: any)
		note(`open_lane:{session}:{lane.kind}:{lane.id}`)
		open_lane(session, lane)
	end
	ui.command {
		id = "goal",
		title = "s1 has a Claude Code goal, checked twice",
		run = function()
			set_goal("s1", { condition = "Every cart test passes", turns = 2, last_reason = "Two reload tests still time out." })
		end,
	}
	-- s2's child chats, as the host lists them: a subagent and a side chat a
	-- Zeron chat started (through Zeron's tools: `child_kind`), working and
	-- at rest, and a side chat the person started.
	ui.command {
		id = "child_chats",
		title = "s2 has child chats: two a Zeron chat started, one the person did",
		run = function()
			local now = table.clone(sessions.now:peek() :: any)
			local children = table.clone(now.children or {})
			children.s2 = {
				{ id = "k3", parent = "s2", title = "my own side chat", device = "mac", updated = 30, created = 30 },
				{ id = "k2", parent = "s2", title = "draft the release notes", device = "mac", updated = 20, created = 20, child_kind = "side" },
				{ id = "k1", parent = "s2", title = "audit the parser", device = "mac", status = "working", updated = 10, created = 10, child_kind = "subagent" },
			}
			now.children = children
			sessions.now:set(now)
		end,
	}
	-- s2 asked three agents one prompt (Compare): two answered, one of them
	-- changing a file, and one failed.
	ui.command {
		id = "compare",
		title = "s2 compared three agents on one prompt",
		run = function()
			local now = table.clone(sessions.now:peek() :: any)
			local children = table.clone(now.children or {})
			local function child(id: string, order: number, harness: string, name: string, mark: string, model: string, status: string, summary: string?, files: number?): any
				return {
					id = id,
					parent = "s2",
					title = "Review these three hero designs",
					device = "mac",
					updated = 20,
					created = 10,
					harness = harness,
					harness_name = name,
					mark = mark,
					model = model,
					delegation = status,
					delegated_by = "s2",
					delegated_at = 1000,
					delegated_end = if status == "running" then nil else 1000 + 48 + order * 36,
					compare = { id = "c1", order = order, files = files, kept = false, merged = {}, summary = summary },
				}
			end
			children.s2 = {
				child("q1", 0, "claude-code", "Claude Code", "claude", "Opus 5.5", "completed", "Two of the three heroes share one layout, so the set reads as one idea. Three new directions: a split hero, product-in-use, and price-first.", 0),
				child("q2", 1, "codex", "Codex", "openai", "GPT 6.1 Terra", "completed", "Hero 1 wins on clarity; Hero 2 hides the button at 1280×800. I wrote four directions to hero-directions.md, each with a sketch.", 1),
				child("q3", 2, "grok", "Grok", "grok", "Grok 5", "failed", "signed out of Grok", nil),
			}
			now.children = children
			sessions.now:set(now)
			store.messages:set({ { id = "compare-c1", role = "user", text = "Review these three hero designs for the launch page." } })
		end,
	}
	ui.command {
		id = "compare_kept",
		title = "s2's compare kept Codex's answer, merging a file",
		run = function()
			local now = table.clone(sessions.now:peek() :: any)
			local children = table.clone(now.children or {})
			local rows = table.clone(children.s2 or {})
			for i, c in rows do
				if c.id == "q2" then
					local kept = table.clone(c)
					kept.compare = table.clone(c.compare)
					kept.compare.kept = true
					kept.compare.merged = { "hero-directions.md" }
					rows[i] = kept
				end
			end
			children.s2 = rows
			now.children = children
			sessions.now:set(now)
		end,
	}
	-- s2 delegated to two children on other providers, one on another device,
	-- which asks to run a command (as the host says it); answers are noted
	-- (`respond_child:<chat>:<request>:<decision>`).
	ui.command {
		id = "delegated",
		title = "s2 waits on children it delegated to, one asking for approval",
		run = function()
			local now = table.clone(sessions.now:peek() :: any)
			local children = table.clone(now.children or {})
			children.s2 = {
				{ id = "k1", parent = "s2", title = "Audit the parser", device = "box", status = "input", updated = 20, created = 10, since = os.time() - 192, child_kind = "subagent", harness_name = "Codex" },
				{ id = "k2", parent = "s2", title = "Draft the release notes", device = "mac", status = "working", updated = 20, created = 20, since = os.time() - 65, child_kind = "subagent", harness_name = "Cursor" },
			}
			now.children = children
			sessions.now:set(now)
			ui.shared("chat.ask_details", {} :: { [string]: any }):set({
				k1 = { request = "r1", kind = "approval", command = "cargo fuzz run parse -- -max_total_time=60" },
			})
			ui.shared("chat.asks", {} :: { [string]: string }):set({ k1 = "approval" })
		end,
	}
	ui.command {
		id = "delegated_question",
		title = "The asking child asks a question instead",
		run = function()
			ui.shared("chat.ask_details", {} :: { [string]: any }):set({
				k1 = { request = "r2", kind = "question", detail = "Which branch should I audit?", options = { "main", "release/1.9", "The one this chat is on" } },
			})
			ui.shared("chat.asks", {} :: { [string]: string }):set({ k1 = "question" })
		end,
	}
	ui.command {
		id = "delegated_answered",
		title = "The asking child takes its answer and goes on working",
		run = function()
			local now = table.clone(sessions.now:peek() :: any)
			local children = table.clone(now.children or {})
			local kids = {}
			for _, c in children.s2 or {} do
				local kid = table.clone(c)
				if kid.id == "k1" then
					kid.status = "working"
				end
				table.insert(kids, kid)
			end
			children.s2 = kids
			now.children = children
			sessions.now:set(now)
			ui.shared("chat.ask_details", {} :: { [string]: any }):set({})
			ui.shared("chat.asks", {} :: { [string]: string }):set({})
		end,
	}
	-- s2 hands work to them: the call still out, then its chats there.
	local function handing(live: boolean)
		return {
			id = "start1",
			role = "assistant",
			text = "",
			streaming = live,
			model = "Opus",
			blocks = {
				{ id = "t1", kind = "text", text = "I'll have the parser audited and the notes drafted while I look at the benchmark." },
				{
					id = "d:c1",
					kind = "delegated",
					what = "subagents",
					live = live,
					tasks = {
						{ title = "Audit the parser", agent = "openai", chat = if live then nil else "k1", pending = live },
						{ title = "Draft the release notes", agent = "cursor", chat = if live then nil else "k2", pending = live },
					},
				},
				if live then nil else { id = "t2", kind = "text", text = "Both are running. I'll pick this up when they report back." },
			},
		}
	end
	ui.command {
		id = "delegated_many",
		title = "s2 delegated to a dozen, in every state",
		run = function()
			local names = {
				"Audit the parser for panics reachable from untrusted input, and write up each with a reproducer", "Draft the release notes",
				"Time the benchmark", "Port the settings page", "Check the Windows installer signs every binary it ships", "Read the docs",
				"Find the flaky test", "Bisect the regression", "Review the migration", "Translate the new strings", "Profile the cold start", "Tidy the changelog",
			}
			local looks = { { "openai", "Codex" }, { "cursor", "Cursor" }, { "claude", "Claude" } }
			local stands = { "input", "working", "working", nil, "failed", "waiting", "input", nil, "working", nil, "working", nil }
			local now = table.clone(sessions.now:peek() :: any)
			local children = table.clone(now.children or {})
			local rows, handed, results = {}, {}, {}
			for i, name in names do
				local look = looks[i % 3 + 1]
				table.insert(rows, {
					id = `n{i}`, parent = "s2", title = name, device = if i % 4 == 1 then "box" else "mac", status = stands[i], agent = look[1],
					harness_name = look[2], updated = 40, created = i, since = os.time() - 37 * i, child_kind = "subagent",
				})
				table.insert(handed, { title = name, agent = look[1], chat = `n{i}`, pending = false })
				if stands[i] == nil then
					table.insert(results, { chat = `n{i}`, title = name, agent = look[1], status = "done", said = "Done: four files changed, every test passes, and one thing to decide before it merges, which I left in the pull request" })
				end
			end
			children.s2 = rows
			now.children = children
			sessions.now:set(now)
			ui.shared("chat.ask_details", {} :: { [string]: any }):set({
				n1 = { request = "r1", kind = "approval", command = "cargo fuzz run parse -- -max_total_time=60 -max_len=65536 \\\n  -dict=fuzz/dictionaries/parse.dict fuzz/corpus/parse", detail = "Runs for a minute and writes to fuzz/corpus" },
				n7 = { request = "r7", kind = "question", detail = "The test passes alone and fails beside two others. Should I quarantine it, or keep looking?", options = { "Quarantine it", "Keep looking" } },
			})
			ui.shared("chat.asks", {} :: { [string]: string }):set({ n1 = "approval", n7 = "question" })
			store.messages:push { id = "many1", role = "assistant", text = "", model = "Opus", blocks = {
				{ id = "t1", kind = "text", text = "I'll split this up." },
				{ id = "d:many", kind = "delegated", what = "subagents", live = false, tasks = handed },
			} }
			store.messages:push { id = "many2", role = "wake", text = "", wake = { kind = "results", open = 8, tasks = results } }
			store.messages:push { id = "many3", role = "assistant", text = "Four are back.", model = "Opus" }
		end,
	}
	ui.command {
		id = "delegating",
		title = "s2 is handing work to children",
		run = function()
			publish("s2", { running = true })
			store.messages:push(handing(true))
		end,
	}
	ui.command {
		id = "delegating_done",
		title = "s2 handed it over",
		run = function()
			local list = table.clone(store.messages:peek())
			list[#list] = handing(false)
			store.messages:set(list)
			publish("s2", { running = false })
		end,
	}
	ui.command {
		id = "delegated_woke",
		title = "s2 is woken with its children's results",
		run = function()
			store.messages:push {
				id = "wake1",
				role = "wake",
				text = "",
				wake = {
					kind = "results",
					open = 1,
					tasks = {
						{ chat = "k1", title = "Audit the parser", agent = "openai", status = "done", said = "No unsafe paths left: 3 fuzz targets, 41 million inputs, no crash" },
						{ chat = "k2", title = "Draft the release notes", agent = "cursor", status = "failed", said = "Cursor isn't signed in on this device" },
						{ chat = "gone", title = "Time the benchmark", agent = "claude", status = "stopped" },
					},
				},
			}
			store.messages:push { id = "wake2", role = "assistant", text = "The parser audit came back clean. The release notes run failed, so I'm writing those here while the benchmark finishes.", model = "Opus" }
		end,
	}
	-- s2 in Tandem (ds/tandem): Opus plans, Sonnet runs the plan in this chat
	-- and hands back; then Terra, in Codex on Build box, runs a revised plan
	-- in a child chat of its own and hands back its branch.
	ui.command {
		id = "tandem",
		title = "s2 runs in Tandem: a cycle in this chat, then one in a child on Build box",
		run = function()
			local c = store.catalog:peek()
			local harnesses = table.clone(c.harnesses)
			table.insert(harnesses, { id = "codex", label = "Codex", mark = "openai" })
			local models = table.clone(c.models)
			table.insert(models, { value = "codex/terra", label = "GPT 6.1 Terra", harness = "codex", efforts = EFFORT, effort = "medium" })
			store.catalog:set { state = "ready", harnesses = harnesses, models = models }
			local now = table.clone(sessions.now:peek() :: any)
			local children = table.clone(now.children or {})
			children.s2 = {
				{ id = "t1", parent = "s2", title = "Fix quoted keys", device = "box", updated = 20, created = 10, agent = "openai", harness_name = "Codex", child_kind = "subagent" },
			}
			now.children = children
			sessions.now:set(now)
			sessions.work:set({ t1 = { chat = "t1", settled = true, branch = "zeron/build-box/fix-keys", commit = "c0ffee12", base = "ba5e0001" } })
			local opus = { harness = "claude-code", model = "claude-code/opus" }
			local sonnet = { harness = "claude-code", model = "claude-code/sonnet" }
			local terra = { harness = "codex", model = "codex/terra" }
			-- (`standing` is the host's: each hand-off's place among the others.)
			local function hand(id: string, leg: string, executor: any, why: string, text: string?, more: { [string]: any }?, standing: any?): { any }
				local from, to = if leg == "executor" then opus else executor, if leg == "executor" then executor else opus
				local record: { [string]: any } = { leg = leg, planner = opus, executor = executor, why = why, text = text }
				for k, v in more or {} do
					record[k] = v
				end
				return {
					{ id = id, role = "system", line = "tandem", text = `{from.model} → {to.model} · {why}`, tandem = record, standing = standing },
					{ id = `{id}-go`, role = "user", from_chat = "s2", continued_on = id, text = "" },
				}
			end
			local rows: { any } = {
				{ id = "tu1", role = "user", text = "Keys with spaces break the config parser. Fix it, and add a test for keys with spaces." },
				{ id = "ta1", role = "assistant", text = "`parse_key` unquotes the key, and the tokenizer may already have. Here is a plan.", model = "Opus" },
			}
			local function add(list: { any })
				for _, r in list do
					table.insert(rows, r)
				end
			end
			add(hand("h1", "executor", sonnet, "plan ready", "1. Unquote keys in `parse_key`\n2. Add a test for keys with spaces\n3. Run `cargo test parser`", { replan_if = "a check fails twice · the tokenizer differs from this plan" }, { replaced = true }))
			table.insert(rows, { id = "ta2", role = "assistant", text = "Both edits are in. `cargo test parser` failed twice: `quoted::spaces` expects the key at column 1 and gets 3.", model = "Sonnet" })
			add(hand("h2", "planner", sonnet, "cargo test parser failed twice", "Did steps 1 and 2 (`parser.rs`, `tests/quoted.rs`). `cargo test parser` failed twice: `quoted::spaces` expects the key at column 1 and gets 3. The plan does not say what the tokenizer returns for a quoted key."))
			table.insert(rows, { id = "ta3", role = "assistant", text = "The tokenizer already strips the quotes, so the parser must not unquote again. The real bug is the span offset.", model = "Opus" })
			add(hand("h3", "executor", terra, "plan revised", "1. Keep the key as the tokenizer returns it\n2. Fix the span offset in `tokenizer.rs`\n3. Run `cargo test parser`", { replan_if = "a check fails twice", chat = "t1", device = "box" }, { revised = true, latest = true }))
			add(hand("h4", "planner", terra, "checks pass", "All plan steps done on Build box. `cargo test parser` passes, 38 tests. The work is on `zeron/build-box/fix-keys`.", { chat = "t1", device = "box", branch = "zeron/build-box/fix-keys" }, { unmerged = true }))
			table.insert(rows, 1, { id = "h0", role = "system", line = "tandem_start", text = "Tandem on", start = { planner = opus, executor = sonnet } })
			table.insert(rows, { id = "ta4", role = "assistant", text = "Keys with spaces parse now: the bug was the span offset in `tokenizer.rs`. The work is on branch `zeron/build-box/fix-keys`, not merged into this folder.", model = "Opus" })
			store.messages:set(rows)
		end,
	}
	local published = ui.shared("chat.subagents", {} :: { any })
	ui.command {
		id = "subagents_running",
		title = "Subagents run: two working, one done",
		run = function()
			published:set({
				{ ref = "d1", title = "scan the repo", status = "running" },
				{ ref = "d2", title = "read the docs", status = "running" },
				{ ref = "d3", title = "find the flaky test", status = "done" },
			})
		end,
	}
end
for _, d in { "box", "old" } do
	ui.command {
		id = `session_on_{d}`,
		title = `The open session runs on {d}`,
		run = function()
			local s = store.session:peek()
			if s and s.id then
				publish(s.id, { device = d })
			end
		end,
	}
end
ui.command {
	id = "session_on_cloud",
	title = "The open session runs on Cloud",
	run = function()
		local now = table.clone(sessions.now:peek() :: any)
		local devices = table.clone(now.devices)
		table.insert(devices, { id = "cloud-s2", name = "Cloud machine", platform = "cloud", here = false, online = false, cloud = true })
		now.devices = devices
		sessions.now:set(now)
		local s = store.session:peek()
		if s and s.id then
			publish(s.id, { device = "cloud-s2" })
		end
	end,
}
local kept_open = ui.state("fixture_opened", nil :: string?)
local opened: string? = kept_open:peek()
local TAIL_FIRST = ui.state("fixture_tail_first", 0)
ui.command {
	id = "tail_first",
	title = "Chats open with their newest rows first",
	run = function()
		TAIL_FIRST:set(16)
	end,
}
local SLOW_OPEN = ui.state("fixture_slow_open", false)
ui.command {
	id = "slow_open",
	title = "Chats open as the host opens one it no longer holds",
	run = function()
		SLOW_OPEN:set(true)
	end,
}
local NEVER_OPEN = ui.state("fixture_never_open", false)
ui.command {
	id = "never_open",
	title = "Chats open and never arrive",
	run = function()
		NEVER_OPEN:set(true)
	end,
}
local pending_history: { any }? = nil
ui.command {
	id = "history",
	title = "The open chat's whole history arrives",
	run = function()
		local whole = pending_history
		pending_history = nil
		if whole then
			store.messages:set(whole)
		end
	end,
}
stub.open = function(id: string?)
	if id == opened then
		return
	end
	opened = id
	kept_open:set(id)
	note(`open:{id or "none"}`)
	if not id then
		return
	end
	local function arrive()
		local whole = TRANSCRIPTS[id] or {}
		local tail = TAIL_FIRST:peek()
		if tail > 0 and #whole > tail then
			pending_history = whole
			store.messages:set(table.move(whole, #whole - tail + 1, #whole, 1, {}))
		else
			pending_history = nil
			store.messages:set(whole)
		end
		store.draft:set { id = "", text = "" }
		publish(id)
	end
	if NEVER_OPEN:peek() then
		ui.batch(function()
			store.messages:set({})
			store.draft:set { id = "", text = "" }
			publish(id, { state = "loading" })
		end)
		return
	end
	if SLOW_OPEN:peek() then
		ui.batch(function()
			store.messages:set({})
			store.draft:set { id = "", text = "" }
			publish(id, { state = "loading" })
		end)
		ui.after(300, function()
			if opened == id then
				arrive()
			end
		end)
		return
	end
	arrive()
end
ui.effect(function()
	if store.session:get() == nil and opened and META[opened] then
		local id = opened :: string
		ui.after(0, function()
			if opened == id and store.session:peek() == nil then
				store.session:set(META[id])
			end
		end)
	end
end)
local function settled(value: any): any
	return {
		after = function(self: any, ok: (any) -> (), _err: any)
			ok(value)
		end,
	}
end
local queue_answers_held = ui.state("fixture_queue_held", false)
local queue_held: { { act: () -> any, ok: (any) -> (), err: (any) -> () } } = {}
local function queue_answer(act: () -> any): any
	if not queue_answers_held:peek() then
		return settled(act())
	end
	local p: any = {}
	function p.after(_self: any, ok: (any) -> (), err: (any) -> ())
		table.insert(queue_held, { act = act, ok = ok, err = err })
	end
	return p
end
ui.command {
	id = "queue_held",
	title = "The engine answers the queue later",
	run = function()
		queue_answers_held:set(true)
	end,
}
ui.command {
	id = "engine_answers",
	title = "The engine answers what the queue asked",
	run = function()
		local all = queue_held
		queue_held = {}
		for _, h in all do
			h.ok(h.act())
		end
	end,
}
ui.command {
	id = "engine_refuses",
	title = "The engine refuses what the queue asked",
	run = function()
		local all = queue_held
		queue_held = {}
		for _, h in all do
			h.err({ message = "failed" })
		end
	end,
}
local queued_n = 0
-- `send_fails`: the next message doesn't go (an engine that refuses it).
local SEND_FAILS = ui.state("fixture_send_fails", false)
ui.command {
	id = "send_fails",
	title = "The next send doesn't go",
	run = function()
		SEND_FAILS:set(true)
	end,
}
stub.warm = function(id: string, req: any, typed: boolean): any
	local m = META[id]
	note(`warm:{if m then id else "new"}:{if typed then "typed" else "open"}`)
	note(`warm_ask:{id}|{req.model or "-"}|{req.cwd or "-"}|{req.device or "-"}`)
	return { after = function(_: any, done: (any) -> ()) done("started") end }
end
stub.unwarm = function(id: string)
	note(`unwarm:{if META[id] then id else "new"}`)
end
stub.warm_cleared = function(id: string)
	note(`warm_cleared:{if META[id] then id else "new"}`)
end
stub.warm_taken = function(id: string)
	note(`warm_taken:{id}`)
end
stub.send = function(req: any)
	if req.session and META[req.session] and META[req.session].running and not req.fresh then
		note(`send:{req.session}:{req.text}{if req.steer_now then "|steer_now" else ""}`)
		-- (Refused while a turn runs too: upstream's send_fails.)
		if SEND_FAILS:peek() then
			SEND_FAILS:set(false)
			return {
				after = function(_self: any, _ok: any, err: (any) -> ())
					err({ message = "failed" })
				end,
			}
		end
		-- (Steered into a turn that takes it: no queue row, as the host's.)
		if req.steer_now and META[req.session].steers == true then
			return settled(nil)
		end
		return queue_answer(function()
			queued_n += 1
			local id = `eq{queued_n}`
			local q = table.clone(META[req.session].queue or {})
			table.insert(q, { id = id, text = req.text })
			publish(req.session, { queue = q })
			return id
		end)
	end
	note(`send:{req.session or "new"}:{req.text}{if req.steer_now then "|steer_now" else ""}{if req.queued then "|queued" else ""}`)
	if req.mission ~= nil then
		note(`send_mission:{mission_word(req.mission)}`)
	end
	if req.tandem ~= nil then
		note(`send_tandem:{tandem_word(req.tandem)}`)
	end
	if req.profile then
		note(`send_profile:{req.profile}`)
	end
	-- A send carries no time of its own: the host starts its clock when it
	-- gets it (a message held back goes with its week starting then).
	if req.at or req.issued_at or req.sent_at or req.expires_at then
		note(`stamped:{req.text}`)
	end
	if SEND_FAILS:peek() then
		SEND_FAILS:set(false)
		return {
			after = function(_self: any, _ok: any, err: (any) -> ())
				err({ message = "failed" })
			end,
		}
	end
	for _, a in req.attachments or {} do
		note(`att:{a.path}|{if a.on_host then "host" else "upload"}`)
	end
	for _, a in req.attachments or {} do
		note(`attname:{a.name or "-"}`)
	end
	for _, a in req.appshots or {} do
		note(`appshot:{a.app}|{a.title or "-"}|{a.path}|{if a.text then "text" else "-"}`)
	end
	if req.session and not req.fresh and (req.model or req.effort or req.fast ~= nil) then
		note(`took:{req.session}:{req.harness or "-"}|{req.model or "-"}|{req.effort or "-"}`)
		if not (META[req.session] and META[req.session].running) then
			local patch: { [string]: any } = {}
			for _, k in { "harness", "model", "effort", "fast" } do
				if req[k] ~= nil then
					patch[k] = req[k]
				end
			end
			publish(req.session, patch)
		end
	end
	if req.fresh then
		note(`run:{req.cwd or "-"}|{if req.worktree then "worktree" else "local"}|{req.branch or "-"}`)
		note(`fresh:{req.model or "-"}|{req.effort or "-"}|{req.access or "-"}`)
	end
	if req.fresh then
		local m = META[req.session]
		local on_cloud = m ~= nil and type(m.device) == "string" and string.sub(m.device, 1, 6) == "cloud-"
		TRANSCRIPTS[req.session] = {
			{ id = req.message_id or `{req.session}u`, role = "user", text = req.text, waiting = if on_cloud then "sending" else nil },
		}
		if opened == req.session then
			store.messages:set(TRANSCRIPTS[req.session])
		end
	end
	return settled(nil)
end
stub.retry = function(id: string, message: string)
	note(`retry:{id}:{message}`)
end
local no_removal = false
ui.command {
	id = "engine_without_removal",
	title = "The engine can't take a send out of its outbox",
	run = function()
		no_removal = true
	end,
}
stub.remove_held = function(id: string, item: string, message: string?): any
	note(`remove_held:{id}:{item}:{message or "-"}`)
	if no_removal then
		return { after = function(_self: any, _ok: any, err: (any) -> ()) err({ message = "unsupported" }) end }
	end
	local s = META[id]
	local kept, found = {}, false
	for _, w in (s and s.waiting) or {} do
		if w.id == item then
			found = true
		else
			table.insert(kept, w)
		end
	end
	if found then
		publish(id, { waiting = kept })
	end
	return settled(found)
end
local REFS: { [string]: { any } } = {
	["/tmp/atlas"] = {
		{ name = "main", current = true },
		{ name = "fix/render-loop", current = false, worktree = "/tmp/atlas-wt/render-loop" },
		{ name = "release/2.4", current = false },
	},
	["/srv/borealis"] = {
		{ name = "trunk", current = true },
		{ name = "feature/sync", current = false },
	},
}
local CLIPBOARD_IMAGE = ui.state("fixture_clipboard_image", true)
stub.paste_image = function()
	note("paste_image")
	return settled(if CLIPBOARD_IMAGE:peek() then "assets/favicons/zgx.png" else nil)
end
ui.command {
	id = "clipboard_empty",
	title = "The clipboard holds no picture",
	run = function()
		CLIPBOARD_IMAGE:set(false)
	end,
}
REFS["/tmp/atlas-wt/pr"] = {
	{ name = "main", current = false },
	{ name = "zeron/readme-pr", current = true, worktree = "/tmp/atlas-wt/pr" },
}
ui.command {
	id = "session_in_worktree",
	title = "The open session works in a worktree, on its own branch",
	run = function()
		local s = store.session:peek()
		if s and s.id then
			publish(s.id, { cwd = "/tmp/atlas-wt/pr", branch = "main" })
		end
	end,
}
stub.set_work_tree = function(id: string, path: string?): any
	note(`move:{id}:{path or "main"}`)
	return settled(nil)
end
stub.refs = function(path: string, device: string?)
	note(`refs:{path}:{device or "here"}`)
	return settled(REFS[path] or {})
end
ui.command {
	id = "undelivered",
	title = "A send wasn't delivered",
	run = function()
		store.messages:push { id = "lost1", role = "user", text = "Lost on the way", waiting = "failed" }
	end,
}
stub.interrupt = function(id: string)
	note(`interrupt:{id}`)
end
stub.stop = function(id: string): any
	note(`interrupt:{id}`)
	return settled(nil)
end
-- A child's approval answered.
stub.respond_child = function(chat: string, request: string, decision: string, option: string?): any
	note(`respond_child:{chat}:{request}:{option or decision}`)
	return settled(nil)
end
-- A background process stopped (noted); `stop_fails` makes the next fail.
local STOP_FAILS = ui.state("fixture_stop_fails", false)
stub.stop_task = function(session: string, task: string): any
	note(`stop_task:{session}:{task}`)
	if STOP_FAILS:peek() then
		STOP_FAILS:set(false)
		return {
			after = function(_self: any, _ok: any, err: (any) -> ())
				err("failed")
			end,
		}
	end
	return settled(true)
end
ui.command {
	id = "stop_fails",
	title = "The next Stop fails",
	run = function()
		STOP_FAILS:set(true)
	end,
}
do
	local route_seen = ui.state("test_route_session", nil :: string?)
	ui.effect(function()
		local now = route.current:get()
		route_seen:set(if now.name == "session" then now.session else nil)
	end)
	local patch_given = ui.state("test_session_patch", nil :: any)
	ui.command {
		id = "patch_session",
		title = "The open session's fields change",
		run = function()
			local s = store.session:peek()
			if s and s.id then
				publish(s.id, patch_given:peek())
			end
		end,
	}
	local function mirror(state_name: string, shared_name: string, empty: any, as: ((any) -> any)?)
		local given = ui.state(state_name, nil :: any)
		local shared = ui.shared(shared_name, empty)
		ui.effect(function()
			local v = given:get()
			if v ~= nil then
				shared:set(if as then as(v) else v)
			end
		end)
	end
	mirror("test_subs", "chat.subagents", {})
	mirror("test_waiting", "chat.waiting", {})
	mirror("test_shell_output", "chat.shell_output", {})
	mirror("test_usage", "chat.roster_usage", {})
	mirror("test_threads", "chat.threads", {}, require("@app/threads_listed").leads)
	;(require("@app/screens/chat/lanes") :: any).watch = function(slot: string, id: string?)
		note(`lane_watch:{slot}:{id or ""}`)
	end
	local host_gone = ui.state("test_host_gone", false)
	local answer_fails = ui.state("test_answer_fails", false)
	local function refused(): any
		return {
			after = function(_self: any, _ok: any, err: (any) -> ())
				err({ message = "offline" })
			end,
		}
	end
	local kids = ui.state("test_children", {} :: { [string]: any })
	local real_children = sessions.children
	;(sessions :: any).children = function(id: string?): { any }
		return kids:get()[id or ""] or real_children(id)
	end
	stub.cancel_delegate = function(session: string, task: string): any
		note(`cancel_delegate:{session}:{task}`)
		if host_gone:peek() then
			return nil
		end
		return settled(true)
	end
	stub.waiting_answer = function(args: any): any
		note(`waiting_answer:{args.id}:{args.request}:{args.decision or ""}:{table.concat(args.values or {}, "+")}:{args.text or ""}`)
		if host_gone:peek() then
			return nil
		end
		return if answer_fails:peek() then refused() else settled(nil)
	end
	stub.waiting_back = function(id: string, request: string): any
		note(`waiting_back:{id}:{request}`)
		return settled({ chosen = {}, text = "" })
	end
	stub.roster_watch = function(docs: { string })
		note(`roster_watch:{#docs}`)
	end
	stub.shell_watch = function(shells: { any })
		note(`shell_watch:{#shells}`)
	end
end
ui.command {
	id = "offer_missions",
	title = "Missions offered: the agent and the open chat",
	run = function()
		local c = store.catalog:peek()
		local harnesses: { any } = {}
		for _, h in c.harnesses do
			local row = table.clone(h)
			row.offers_mission = true
			table.insert(harnesses, row)
		end
		store.catalog:set { state = "ready", harnesses = harnesses, models = c.models }
		for id in META do
			META[id].mission_offered = true
		end
		local s = store.session:peek()
		if s and s.id then
			publish(s.id, { mission_offered = true })
		end
	end,
}
ui.command {
	id = "offer_tandem",
	title = "Tandem offered: the open chat is a top-level one",
	run = function()
		for id in META do
			META[id].tandem_offered = true
		end
		local s = store.session:peek()
		if s and s.id then
			publish(s.id, { tandem_offered = true })
		end
	end,
}
stub.configure = function(id: string, patch: any)
	local keys = {}
	for k, v in patch do
		table.insert(keys, `{k}={if k == "mission" then mission_word(v) elseif k == "tandem" then tandem_word(v) else tostring(v)}`)
	end
	table.sort(keys)
	note(`configure:{id}:{table.concat(keys, ";")}`)
	publish(id, patch)
end
stub.approve = function(id: string, request: string, scope: string)
	note(`approve:{id}:{request}:{scope}`)
	publish(id, { ask = ui.null })
end
stub.deny = function(id: string, request: string)
	note(`deny:{id}:{request}`)
end
local INLINE: { [string]: any } = {
	q9 = {
		header = "Build",
		text = "How should the TTL change go in?",
		note = true,
		inline = true,
		options = {
			{ value = "Config only", label = "Config only", detail = "Change the TTL in config/cache.toml, nothing else." },
			{ value = "Config and an alert", label = "Config and an alert", detail = "Alert when the cache hit rate drops under 80%.", recommended = true },
			{ value = "Adaptive TTL", label = "Adaptive TTL", detail = "Most flexible, but adds a new dependency." },
		},
	},
	q10 = {
		header = "Next",
		text = "What next?",
		quick = true,
		inline = true,
		options = {
			{ value = "Open a PR", label = "Open a PR" },
			{ value = "Rerun the bench", label = "Rerun the bench" },
			{ value = "Stop here", label = "Stop here" },
		},
	},
}
local function inline_block(request: string, answered: { [string]: any }?): any
	local q = INLINE[request]
	if not answered then
		return { id = `in-{request}`, kind = "line", line = "input", outcome = "pending", title = q.header, request = request, question = q }
	end
	local block = { id = `in-{request}`, kind = "line", line = "input", outcome = "answered", text = `{q.header} → {answered.shown}`, answers = { { label = q.header, answer = answered.shown, skipped = false } } }
	if q.quick then
		block.quick = true
		block.reply = answered.reply
	end
	return block
end
local function land_inline(request: string, values: { string }, words: string?)
	local reply = if #values > 0 then table.concat(values, ", ") else (words or "")
	local shown = if #values == 0 then `“{reply}”` elseif words and words ~= "" then `{reply} “{words}”` else reply
	for i, m in store.messages:peek() do
		if m.id == `inline-{request}` then
			store.messages:set_key({ i, "blocks", 2 }, inline_block(request, { shown = shown, reply = reply }))
		end
	end
	if opened then
		publish(opened, { ask = ui.null })
	end
end
-- `test_answer_held`: an inline answer stays on its way until it's let go.
local answer_held = ui.state("test_answer_held", false)
local held_answers: { () -> () } = {}
ui.effect(function()
	if not answer_held:get() then
		local go = held_answers
		held_answers = {}
		for _, f in go do
			f()
		end
	end
end)
stub.answer = function(id: string, request: string, answer: any?): any
	note(`answer:{id}:{request}`)
	local a = answer or {}
	note(`answered:{id}:{request}:{table.concat(a.values or {}, "+")}:{a.note or ""}:{a.text or ""}`)
	for _, f in a.attachments or {} do
		note(`answer_file:{id}:{request}:{f.kind}:{f.path}`)
	end
	if not INLINE[request] then
		-- (A question answered is gone.)
		publish(id, { ask = ui.null })
		return settled(nil)
	end
	local function land()
		land_inline(request, a.values or {}, if a.note and a.note ~= "" then a.note else a.text)
	end
	if answer_held:peek() then
		table.insert(held_answers, land)
		return { after = function() end }
	end
	land()
	return settled(nil)
end
stub.request_changes = function(id: string, request: string, text: string): any
	note(`request_changes:{id}:{request}:{text}`)
	publish(id, { ask = ui.null })
	return settled(nil)
end
for request in INLINE do
	ui.command {
		id = `ask_inline_{request}`,
		title = `The agent asks {request} in its reply`,
		run = function()
			if not opened then
				return
			end
			publish(opened, { ask = { request = request, kind = "question", question = INLINE[request] } })
			store.messages:push {
				id = `inline-{request}`,
				role = "assistant",
				text = "Before I change it, one thing to settle.",
				model = "Opus",
				blocks = {
					{ id = "t1", kind = "text", text = "Before I change it, one thing to settle." },
					inline_block(request),
				},
			}
		end,
	}
end
-- A queued message sent on (steered in): noted; `steer_fails` makes the
-- next one not go.
local STEER_FAILS = ui.state("fixture_steer_fails", false)
stub.queue = function(id: string, op: any, failed: (() -> ())?): any
	note(`queue:{id}:{op.op}:{op.item}`)
	if op.op == "send" and STEER_FAILS:peek() then
		STEER_FAILS:set(false)
		if failed then
			failed()
		end
		return {
			after = function(_self: any, _ok: any, err: ((any) -> ())?)
				if err then
					err({ message = "failed" })
				end
			end,
		}
	end
	return queue_answer(function()
		local q = {}
		for _, r in (META[id] or {}).queue or {} do
			if r.id ~= op.item then
				table.insert(q, r)
			end
		end
		publish(id, { queue = q })
		return nil
	end)
end
ui.command {
	id = "steered_as_one",
	title = "Two rows steered as one join the transcript",
	run = function()
		local pick = { kind = "pick", name = "Top", card = "Frame", group = "A", code = "A2", label = "Top" }
		store.messages:push {
			id = "all1",
			role = "user",
			text = "1. First ask\n\n2. Second ask",
			attachments = { pick },
			steered = { { text = "First ask", attachments = {} }, { text = "Second ask", attachments = { pick } } },
		}
	end,
}
-- The engine's copy of a steered message landing (a moment after the
-- steer): the queued row's id is its prompt's in the transcript, and it
-- leaves the queue.
ui.command {
	id = "steer_lands",
	title = "The steered message joins the transcript",
	run = function()
		store.messages:push { id = "q1", role = "user", text = "Queued words", attachments = {} }
		if opened then
			publish(opened, { queue = {} })
		end
	end,
}
ui.command {
	id = "steer_fails",
	title = "The next steer doesn't go",
	run = function()
		STEER_FAILS:set(true)
	end,
}
stub.steer_all = function(id: string, items: { string }, _message_id: string): any
	note(`steer_all:{id}:{table.concat(items, ",")}`)
	return queue_answer(function()
		local q = {}
		for _, r in (META[id] or {}).queue or {} do
			if not table.find(items, r.id) then
				table.insert(q, r)
			end
		end
		publish(id, { queue = q })
		return nil
	end)
end
-- A queued message's files, as the host hands them to an edit (`q2`'s).
local QUEUED_FILES = {
	{ path = "/host/uploads/9e97a72f-shot.png", name = "shot.png", kind = "image", src = "/host/uploads/9e97a72f-shot.png", on_host = true },
	{ path = "/host/uploads/ea958e1e-note.txt", name = "note.txt", kind = "file", on_host = true },
}
-- (`q2`'s words as the host keeps them: a test may give it a mention.)
local queued_words = ui.state("test_queued_words", "Queued with files")
-- The edit each chat holds, as the host keeps its lease: finishing one it doesn't hold is refused.
local leases: { [string]: string } = {}
-- One queued message, editable here.
stub.queue_edit = function(id: string, item: string): any
	note(`queue_edit:{id}:{item}`)
	leases[id] = item
	local s = table.clone(META[id] or {})
	local q = table.clone(s.queue or {})
	local words = "Queued words"
	for i, row in q do
		if row.id == item then
			q[i] = { id = row.id, text = row.text, editing = true }
			words = row.text
		end
	end
	publish(id, { queue = q })
	if item == "q2" then
		return settled({ text = queued_words:peek(), attachments = QUEUED_FILES })
	end
	return settled({ text = words })
end
stub.queue_finish = function(id: string, item: string, action: string, text: string?, attachments: { any }?): any
	local files = ""
	if attachments then
		local names = {}
		for _, a in attachments do
			table.insert(names, `{a.path}{if a.on_host then "@host" else ""}`)
		end
		files = `:files={table.concat(names, ",")}`
	end
	note(`queue_finish:{id}:{item}:{action}:{text or ""}{files}`)
	if leases[id] ~= item then
		return { after = function(_self: any, _ok: any, err: (any) -> ()) err({ message = "missing" }) end }
	end
	leases[id] = nil
	local was = "Queued words"
	for _, row in (META[id] or {}).queue or {} do
		if row.id == item then
			was = row.text
		end
	end
	publish(id, { queue = { { id = item, text = if action == "commit" then text else was } } })
	return settled(nil)
end
ui.command {
	id = "queue_said",
	title = "A message of the test's words waits in the queue",
	run = function()
		if opened then
			publish(opened, { queue = { { id = "q3", text = queued_words:peek() } } })
		end
	end,
}
ui.command {
	id = "queue_none",
	title = "The queue empties",
	run = function()
		if opened then
			publish(opened, { queue = {} })
		end
	end,
}
ui.command {
	id = "queue_with_files",
	title = "A message with files waits in the queue",
	run = function()
		if opened then
			publish(opened, { queue = { { id = "q2", text = "Queued with files" } } })
		end
	end,
}
ui.command {
	id = "queue_one",
	title = "A message waits in the queue",
	run = function()
		if opened then
			publish(opened, { queue = { { id = "q1", text = "Queued words" } } })
		end
	end,
}
stub.load_catalog = function() end
stub.catalog_on = function(device: string?)
	note(`catalog_on:{device or "here"}`)
end

local FILES = { "src/chat.rs", "src/main.rs", "ui/screens/chat/composer.luau", "README.md" }
local files_stub = files :: any
files_stub.search = function(target: any, query: string): any
	note(`search:{target.chat or target.space or "?"}:{query}`)
	note(`search_on:{target.device or "here"}`)
	local found = {}
	for _, path in FILES do
		if query == "" or string.find(string.lower(path), string.lower(query), 1, true) then
			table.insert(found, { path = path, dir = false })
		end
	end
	return settled(found)
end

-- The /config panel's host (src/claude_panel.rs): a settings file read at once, each call noted.
local ConfigPanel = require("@app/screens/chat/config_panel")
local config_stub = ConfigPanel.host :: any
local SETTINGS_PATH = "~/.claude/settings.json"
local settings_disk = ui.state("test_settings_disk", {
	mac = "{\n  \"cleanupPeriodDays\": 30\n}\n",
	box = "{\n  \"model\": \"opus\"\n}\n",
} :: { [string]: string })
local settings_on = "mac"
local settings_held = ui.state("fixture_settings_held", false)
local settings_waiting: { () -> () } = {}
local function settings_hash(text: string?): string?
	return if text then `h{#text}:{text}` else nil
end
local settings_reads_fail = ui.state("fixture_settings_reads_fail", false)
local settings_stale: { text: string? }? = nil
local function settings_answer(value: any, failure: string?): any
	return {
		after = function(_self: any, ok: (any) -> (), err: (any) -> ())
			local function land()
				if failure then
					err(failure)
				else
					ok(value)
				end
			end
			if settings_held:peek() then
				table.insert(settings_waiting, land)
			else
				land()
			end
		end,
	}
end
config_stub.settings_read = function(): any
	note(`settings_read:{settings_on}`)
	if settings_reads_fail:peek() then
		return settings_answer(nil, "engine timed out")
	end
	local text = settings_disk:peek()[settings_on]
	if settings_stale then
		text, settings_stale = settings_stale.text, nil
	end
	if text and string.sub(text, 1, 3) == "\xEF\xBB\xBF" then
		return settings_answer({ status = "unreadable", path = SETTINGS_PATH, reason = "settings.json starts with a byte-order mark, which JSON doesn't allow; remove it in another editor to edit the file here." })
	end
	local shown = if text then string.gsub(text, "\r\n", "\n") else nil
	if shown and string.find(shown, "\r", 1, true) then
		return settings_answer({ status = "unreadable", path = SETTINGS_PATH, reason = "settings.json mixes line endings, so it can't be edited here." })
	end
	return settings_answer({ status = if text then "read" else "missing", path = SETTINGS_PATH, text = shown, hash = settings_hash(text) })
end
config_stub.settings_write = function(args: any): any
	note(`settings_write:{settings_on}`)
	local ok = pcall(ui.json.decode, args.text)
	if not ok or string.match(args.text, "^%s*(.)") ~= "{" then
		return settings_answer(nil, "Nothing was saved: settings.json must be a JSON object.")
	end
	local disk = table.clone(settings_disk:peek())
	local now = disk[settings_on]
	if settings_hash(now) ~= args.hash then
		local shown = if now then string.gsub(now, "\r\n", "\n") else nil
		return settings_answer({ status = "changed", path = SETTINGS_PATH, text = shown, hash = settings_hash(now) })
	end
	local bytes = if now and string.find(now, "\r\n", 1, true) and not string.find(args.text, "\r", 1, true) then string.gsub(args.text, "\n", "\r\n") else args.text
	disk[settings_on] = bytes
	settings_disk:set(disk)
	return settings_answer({ status = "written", path = SETTINGS_PATH, text = args.text, hash = settings_hash(bytes) })
end
ui.command {
	id = "settings_changed_on_disk",
	title = "The terminal changes this Mac's settings.json",
	run = function()
		local disk = table.clone(settings_disk:peek())
		disk.mac = "{\n  \"cleanupPeriodDays\": 60\n}\n"
		settings_disk:set(disk)
	end,
}
ui.command {
	id = "settings_changed_to_45",
	title = "The terminal sets this Mac's cleanupPeriodDays to 45",
	run = function()
		local disk = table.clone(settings_disk:peek())
		disk.mac = "{\n  \"cleanupPeriodDays\": 45\n}\n"
		settings_disk:set(disk)
	end,
}
ui.command {
	id = "settings_crlf_on_disk",
	title = "This Mac's settings.json has CRLF line ends and no final newline",
	run = function()
		local disk = table.clone(settings_disk:peek())
		disk.mac = "{\r\n  \"cleanupPeriodDays\": 30\r\n}"
		settings_disk:set(disk)
	end,
}
for _, fail in { true, false } do
	ui.command {
		id = if fail then "settings_reads_fail" else "settings_reads_work",
		title = if fail then "settings.json reads fail" else "settings.json reads work again",
		run = function()
			settings_reads_fail:set(fail)
		end,
	}
end
ui.command {
	id = "settings_stale_next_read",
	title = "The next settings.json read answers with the file as it is now",
	run = function()
		settings_stale = { text = settings_disk:peek()[settings_on] }
	end,
}
ui.command {
	id = "settings_release_reversed",
	title = "settings.json replies land, newest first",
	run = function()
		settings_held:set(false)
		local waiting = settings_waiting
		settings_waiting = {}
		for i = #waiting, 1, -1 do
			waiting[i]()
		end
	end,
}
ui.command {
	id = "settings_hold",
	title = "settings.json replies wait",
	run = function()
		settings_held:set(true)
	end,
}
ui.command {
	id = "settings_release",
	title = "settings.json replies land",
	run = function()
		settings_held:set(false)
		local waiting = settings_waiting
		settings_waiting = {}
		for _, land in waiting do
			land()
		end
	end,
}
for _, writing in { true, false } do
	ui.command {
		id = if writing then "config_write_starts" else "config_write_lands",
		title = if writing then "A Config tab write starts" else "A Config tab write lands",
		run = function()
			local v = table.clone(ConfigPanel.view:peek() or {})
			v.writing = writing
			v.footer = if writing then "Saving…" else "1 change, saved"
			ConfigPanel.view:set(v)
		end,
	}
end
config_stub.open = function(args: any)
	settings_on = args.device or "mac"
	note(`config_open:{args.chat or args.space or "?"}:{if args.claude then "claude" else "other"}`)
	ConfigPanel.view:set({ open = true, generation = 1, values = "ready", status = "ready", footer = "Read from .claude/settings.json", stats = { state = "idle" } })
end
config_stub.close = function()
	note("config_close")
end
config_stub.mission_size = function(size: string)
	note(`mission_size:{size}`)
end
config_stub.stats = function()
	note("config_stats")
end
config_stub.rows = function(_args: any): any
	return {
		rows = {
			{ id = "autoCompact", label = "Auto-compact", value = "true", options = { "true", "false" }, writable = true, kind = "bool" },
			{ id = "theme", label = "Theme", value = "dark", options = { "auto", "dark", "light" }, writable = true, kind = "enum", tag = "Terminal" },
		},
		counts = { all = 2, zeron = 1, terminal = 1 },
	}
end
config_stub.status = function(_args: any): any
	return {}
end
config_stub.set = function(args: any): any
	note(`config_set:{args.id}:{args.value}`)
	return { change = "queued" }
end

-- The agent's `/` commands and `$` skills, as the host lists them
-- (screens/chat/invocations), each read noted.
local Invocations = require("@app/screens/chat/invocations")
local invocations_stub = Invocations :: any
invocations_stub.read = function(harness: string, target: any): any
	note(`invocations:{harness}:{target.chat or target.space or "?"}`)
	return settled({
		rows = {
			{ kind = "command", name = "review", label = "/review", detail = "Review the diff · <branch>", link = "[/review](zeron-invoke:7b226b696e64223a22636f6d6d616e64222c226e616d65223a22726576696577227d)" },
			{ kind = "command", name = "compact", label = "/compact", detail = "Summarize the conversation", link = "[/compact](zeron-invoke:7b7d)" },
			{ kind = "command", name = "new", label = "/new", detail = "The agent's new", link = "[/new](zeron-invoke:7b7d)" },
			{ kind = "command", name = "config", label = "/config", detail = "Open config panel", link = "[/config](zeron-invoke:7b226b696e64223a22636f6d6d616e64222c226e616d65223a22636f6e666967227d)" },
			{ kind = "skill", name = "code-review", label = "Code Review", detail = "Careful review — /s/code-review/SKILL.md", link = "[$code-review](zeron-invoke:7b7d)", path = "/s/code-review/SKILL.md" },
		},
	})
end

ui.command {
	id = "engine_copy",
	title = "The engine's copy of the prompt lands",
	run = function()
		local all = store.messages:peek()
		local list = table.clone(all)
		local last = list[#list]
		if last and last.role == "user" then
			list[#list] = { id = last.id, role = "user", text = last.text, attachments = {}, waiting = "sending" }
			store.messages:set(list)
		end
	end,
}
ui.command {
	id = "cloud_setup_lands",
	title = "The Cloud machine's own setup steps land",
	run = function()
		local n = store.messages:len()
		local prompt = store.messages:peek()[n]
		if not prompt or prompt.role ~= "user" then
			return
		end
		local mid = prompt.id
		local machine = { id = `{mid}.cloud-machine`, kind = "cloud", verb = "Woke the machine", output = "ready after 12s" }
		local clone = { id = `{mid}.cloud-clone`, kind = "git", verb = "Cloning acme/atlas", call = "git clone acme/atlas" }
		ui.batch(function()
			store.messages:set_key({ n, "waiting" }, ui.null)
			store.messages:push {
				id = `{mid}.cloud-setup`,
				role = "assistant",
				text = "",
				streaming = true,
				started = ui.now() / 1000,
				tools = { machine, clone },
				blocks = {
					{ id = `g:{mid}.cloud-machine`, kind = "tools", summary = "Woke the Cloud machine", live = true, tools = { machine, clone } },
				},
			}
		end)
	end,
}
ui.command {
	id = "turn_starts",
	title = "The turn begins",
	run = function()
		local n = store.messages:len()
		local last = store.messages:peek()[n]
		if last and last.role == "user" then
			ui.batch(function()
				store.messages:set_key({ n, "waiting" }, "working")
				store.messages:set_key({ n, "since" }, ui.now() / 1000)
			end)
		end
	end,
}

local REPLY = "Here is a longer answer, written a few words at a time so the transcript grows in place while you read it. It keeps going for a while."
local shown = 0
ui.command {
	id = "escape_from_composer",
	title = "Escape reaches the store",
	run = function()
		store.escape()
	end,
}
ui.command {
	id = "start_reply",
	title = "A reply starts",
	run = function()
		if not opened then
			return
		end
		shown = 0
		local n = store.messages:len()
		local prompt = store.messages:peek()[n]
		if prompt and prompt.role == "user" and prompt.waiting then
			store.messages:set_key({ n, "waiting" }, ui.null)
		end
		store.messages:push {
			id = "live",
			role = "assistant",
			text = "",
			model = "Opus",
			streaming = true,
			started = ui.now() / 1000,
			tools = {},
			at = "Sep 8, 5:00 PM",
			copy = "early",
		}
		store.draft:set { id = "live", text = "" }
		publish(opened, { running = true })
	end,
}
ui.command {
	id = "start_block_reply",
	title = "A reply in blocks starts",
	run = function()
		if not opened then
			return
		end
		store.messages:push {
			id = "live",
			role = "assistant",
			text = "",
			model = "Opus",
			streaming = true,
			started = ui.now() / 1000,
			tools = {},
			blocks = { { id = "t", kind = "text", text = "" } },
		}
		store.draft:set { id = "live", text = "", part = "t", part_text = "" }
		publish(opened, { running = true })
	end,
}
ui.command {
	id = "stream_words",
	title = "The reply writes a few words",
	run = function()
		local stop = string.find(REPLY, " ", shown + 12) or #REPLY
		shown = stop
		store.draft:set { id = "live", text = string.sub(REPLY, 1, shown) }
	end,
}
ui.command {
	id = "add_tool",
	title = "The reply runs a tool",
	run = function()
		local n = store.messages:len()
		local m = store.messages:peek()[n]
		if not m or m.role ~= "assistant" then
			return
		end
		local tools = table.clone(m.tools or {})
		table.insert(tools, { id = `lt{#tools + 1}`, kind = "exec" :: any, verb = "Ran", target = "cargo test" })
		store.messages:set_key({ n, "tools" }, tools)
	end,
}
ui.command {
	id = "reply_stalls",
	title = "The reply's host stops reporting",
	run = function()
		local n = store.messages:len()
		if n > 0 then
			store.messages:set_key({ n, "started" }, ui.now() / 1000 - 120)
		end
		if opened then
			publish(opened, { running = false })
		end
	end,
}
ui.command {
	id = "waiting_old",
	title = "A message sent three days ago, not yet taken",
	run = function()
		if opened then
			publish(opened, { waiting = { { id = "w1", message = "m-w1", text = "Sent long ago", sent = os.time() - 3 * 86400, expires = os.time() + 4 * 86400 } } })
		end
	end,
}
ui.command {
	id = "waiting_expired",
	title = "A message that waited past its week",
	run = function()
		if opened then
			publish(opened, { waiting = { { id = "w2", message = "m-w2", text = "Too late", sent = os.time() - 8 * 86400, expires = os.time() - 86400 } } })
		end
	end,
}
ui.command {
	id = "waiting_store_full",
	title = "A message whose files the store refused",
	run = function()
		if opened then
			publish(opened, { waiting = { { id = "o1", message = "m-o1", text = "With files", sent = os.time(), held = true, failure = "too many files are waiting for Cloud machines to collect them; retry once one has" } } })
		end
	end,
}
ui.command {
	id = "waiting_outbox",
	title = "Two sends in this device's outbox",
	run = function()
		if opened then
			publish(opened, { waiting = {
				{ id = "o-up", message = "m-up", text = "Still uploading", sent = os.time(), held = true },
				{ id = "o-stop", message = "m-stop", text = "Gave up", sent = os.time(), held = true, failure = "upload failed" },
			} })
		end
	end,
}
ui.command {
	id = "queue_old",
	title = "A message queued three days ago",
	run = function()
		if opened then
			publish(opened, { queue = { { id = "q-old", text = "Old words", at = os.time() - 3 * 86400 } } })
		end
	end,
}
ui.command {
	id = "end_reply",
	title = "The turn ends",
	run = function()
		local n = store.messages:len()
		if n == 0 then
			return
		end
		ui.batch(function()
			store.messages:set_key({ n, "text" }, store.draft:peek().text)
			store.messages:set_key({ n, "streaming" }, false)
			store.draft:set { id = "", text = "" }
		end)
		if opened then
			publish(opened, { running = false })
		end
	end,
}
ui.command {
	id = "ask_approval",
	title = "The agent asks to run a command",
	run = function()
		if opened then
			publish(opened, {
				ask = {
					request = "r1",
					kind = "approval",
					approval = { title = "Run this command?", command = "rm -rf build", cwd = "~/atlas" },
				},
			})
		end
	end,
}

ui.command {
	id = "reply_without_time",
	title = "A reply with no time",
	run = function()
		store.messages:push { id = "notime1", role = "assistant", text = "Answered with no clock.", copy = "Answered with no clock." }
	end,
}

ui.command {
	id = "messages_from_chats",
	title = "Other chats send messages",
	run = function()
		store.messages:push { id = "from1", role = "user", text = "The layout pass is done.", at = "Sep 8, 5:00 PM", copy = "The layout pass is done.", sender = { chat = "s2", title = "Old title" } }
		store.messages:push { id = "from2", role = "user", text = "Waiting on you.", at = "Sep 8, 5:01 PM", copy = "Waiting on you.", sender = { chat = "gone", title = "Gone chat" } }
		store.messages:push { id = "from3", role = "user", text = "And a word from far away.", at = "Sep 8, 5:02 PM", copy = "And a word from far away.", sender = { chat = "gone2", title = string.rep("A very long chat title ", 12) } }
		store.messages:push { id = "from4", role = "user", text = "Audit the release.", at = "Sep 8, 5:03 PM", copy = "Audit the release.", sender = { chat = "s2", title = "Old title" }, forwarded = true, note = "Use the audit checklist." }
	end,
}

-- (The engine's mock can't make most of these rows.)
local THREAD_NOW = os.time()
local function thread_children(): { any }
	return {
		{ id = "th-1", parent = "s1", title = "Write the release notes", kind = "agent", created_by = "s1", device = "mac", mark = "claude", agent = "claude", harness = "claude-code", created = THREAD_NOW - 30, updated = THREAD_NOW - 30 },
		{ id = "dg-run", parent = "s1", title = "Port the parser", kind = "agent", delegation = "running", delegated_by = "s1", harness = "codex", model = "gpt-6.1", mark = "openai", agent = "openai", device = "mac", delegated_at = THREAD_NOW - 90, created = THREAD_NOW - 90, updated = THREAD_NOW - 10, route = { source = "fell_back", short = "Claude quota", resets_at = (THREAD_NOW + 3600) * 1000, role = "builder" } },
		{ id = "dg-done", parent = "s1", title = "Review the diff", kind = "agent", delegation = "completed", delegated_by = "s1", harness = "claude-code", model = "opus", mark = "claude", agent = "claude", device = "mac", delegated_at = THREAD_NOW - 400, delegated_end = THREAD_NOW - 277, created = THREAD_NOW - 400, updated = THREAD_NOW - 277, route = { source = "routed", short = "", role = "reviewer" } },
		{ id = "dg-lim", parent = "s1", title = "Run the benchmarks", kind = "agent", delegation = "running", delegated_by = "s1", harness = "claude-code", model = "sonnet", mark = "claude", agent = "claude", device = "mac", delegated_at = THREAD_NOW - 50, created = THREAD_NOW - 50, updated = THREAD_NOW - 20 },
		{ id = "side-1", parent = "s1", title = "Side question", kind = "side_chat", device = "mac", created = THREAD_NOW - 600, updated = THREAD_NOW - 600 },
		{ id = "fork-1", parent = "s1", title = "Try the other way", kind = "fork", device = "mac", created = THREAD_NOW - 700, updated = THREAD_NOW - 700 },
	}
end
local function thread_transcript(): { any }
	return {
		{ id = "tu1", role = "user", text = "Split the work", at = "Sep 8, 4:00 PM", copy = "Split the work" },
		{
			id = "ta1",
			role = "assistant",
			text = "Done.",
			at = "Sep 8, 4:05 PM",
			copy = "Done.",
			blocks = {
				{ id = "g:t1", kind = "tools", summary = "Called 1 tool", tools = { { id = "t1", kind = "thread", verb = "Started thread", target = "Write the release notes", thread = { ref = "th-1", title = "Write the release notes" } } } },
				{
					id = "g:t2",
					kind = "tools",
					summary = "Called 3 tools",
					tools = {
						{ id = "t2", kind = "delegate", verb = "Delegated", target = "Port the parser", delegate = { ref = "dg-run", title = "Port the parser" } },
						{ id = "t3", kind = "delegate", verb = "Delegated", target = "Review the diff", delegate = { ref = "dg-done", title = "Review the diff" } },
						{ id = "t4", kind = "delegate", verb = "Delegated", target = "Run the benchmarks", delegate = { ref = "dg-lim", title = "Run the benchmarks" } },
					},
				},
				{
					id = "g:t5",
					kind = "tools",
					summary = "Ran 2 subagents",
					tools = {
						{ id = "t5", kind = "agent", verb = "Ran a subagent", target = "scan the repo", tag = "Opus 5.5", subagent = { ref = "s1--sub--1", title = "scan the repo", status = "running", agent = "claude" } },
						{ id = "t6", kind = "agent", verb = "Ran a subagent", target = "read the docs", tag = "Explore", failed = true, subagent = { ref = "s1--sub--2", title = "read the docs", status = "failed" } },
					},
				},
				{ id = "t7.m0", kind = "sent", to = "Short chat", pending = true, failed = false },
				{ id = "t8.m0", kind = "sent", to = "s2", pending = false, failed = false },
				{ id = "t9.m0", kind = "sent", to = "nobody", pending = false, failed = true },
				{ id = "t10-native", kind = "native_route", title = "Summarize the logs", route = { source = "chosen_by_agent", short = "", role = "scout" } },
				{ id = "x1", kind = "text", text = "Done." },
			},
		},
		{ id = "tu2", role = "user", text = "The parser tests pass on my side.", from_chat = "s2", clock = "4:12 PM", at = "Sep 8, 4:12 PM", copy = "The parser tests pass on my side." },
		{ id = "tu3", role = "user", text = "Delegated task dg-done (\"Review the diff\") completed.", from_chat = "dg-done", wake = { "dg-done" }, at = "Sep 8, 4:13 PM" },
		{ id = "tu4", role = "user", text = "Continue with the next step.", from_chat = "s1", at = "Sep 8, 4:14 PM", copy = "Continue with the next step." },
	}
end
-- The limit's offer: switch to Codex, acting on its own in 20 s.
local thread_limits = ui.state("test_thread_limits", nil :: any)
local function seed_threads()
	local now = table.clone(sessions.now:peek() :: any)
	now.children = table.clone(now.children or {})
	now.children.s1 = thread_children()
	sessions.now:set(now)
	-- (A thread s1 opened is a whole chat: it opens on the chat page.)
	META["th-1"] = { title = "Write the release notes", project = "atlas", model = "opus", effort = "high", access = "full", plan = false }
	TRANSCRIPTS["th-1"] = { { id = "th-1-m", role = "assistant", text = "Drafting the release notes from the merged commits." } }
	TRANSCRIPTS.s1 = thread_transcript()
	store.messages:set(thread_transcript())
	local cat = table.clone(store.catalog:peek())
	cat.models = table.clone(cat.models)
	table.insert(cat.models, { value = "codex/gpt-6.1", label = "GPT-6.1", harness = "codex" })
	store.catalog:set(cat)
	local limits = thread_limits:peek() or { { chat = "dg-lim", resets_at = (THREAD_NOW + 7200) * 1000, auto = true, to = true, to_label = "GPT-6.1", target = "Codex · GPT-6.1 · High", to_mark = "openai", preselect = "switch", act_at = ui.now() + 20000, harness = "Claude Code" } }
	publish("s1", { limits = limits })
	local lanes = require("@app/screens/chat/lanes") :: any
	lanes.opener = function(session: string, lane: any)
		note(`lane:{session}:{lane.kind}:{lane.id}`)
	end
	lanes.open_ids = function(session: string): { [string]: boolean }
		return if session == "s1" then { ["dg-done"] = true, ["s1--sub--1"] = true } else {}
	end
end
ui.command { id = "threads_seed", title = "Threads across chats", run = seed_threads }
ui.command {
	id = "peer_run",
	title = "Delegates send runs of messages",
	run = function()
		local function peer(id: string, from: string, text: string, clock: string): any
			return { id = id, role = "user", text = text, from_chat = from, clock = clock, at = `Sep 8, {clock}`, copy = text }
		end
		store.messages:push(peer("p1", "dg-done", "First note from the review.", "4:20 PM"))
		store.messages:push(peer("p2", "dg-done", "Second note, the newest.", "4:21 PM"))
		store.messages:push { id = "p3", role = "user", text = "Delegated task dg-done (\"Review the diff\") completed.", from_chat = "dg-done", wake = { "dg-done" }, at = "Sep 8, 4:22 PM" }
		store.messages:push(peer("p4", "dg-run", "Parser half done.", "4:23 PM"))
		store.messages:push { id = "p5", role = "user", text = "Keep going.", at = "Sep 8, 4:24 PM", copy = "Keep going." }
		store.messages:push(peer("p6", "dg-run", "Parser done.", "4:25 PM"))
	end,
}
ui.command {
	id = "step_handback",
	title = "A plan step's thread hands back its turn",
	run = function()
		store.messages:push { id = "hb1", role = "user", from_chat = "dg-run", steps = { "dg-run" }, clock = "4:27 PM", at = "Sep 8, 4:27 PM", text = 'Step "Write the parser" (stepId s1) finished a turn on its thread dg-run.\nTurn: 2m 5s, 3 tool calls, 1 failed.\n\n> The parser reads every fixture.\n\nRead it with read_thread, then mark the step done or skipped with the plan tool, action "step", or tell the thread what is still missing with send_message_to_thread.' }
	end,
}
ui.command {
	id = "peer_more",
	title = "The parser delegate sends one more",
	run = function()
		store.messages:push { id = "p7", role = "user", text = "Benchmarks attached.", from_chat = "dg-run", clock = "4:26 PM", at = "Sep 8, 4:26 PM", copy = "Benchmarks attached." }
	end,
}
local TANDEM_OFF = ui.state("test_tandem_tool_off", false)
stub.tandem_tool = function(_chat: string?, on: boolean?): any
	if on then
		TANDEM_OFF:set(false)
	end
	return settled(not TANDEM_OFF:peek())
end
-- What the threads' rows sent the host (a limit's choice).
stub.limit = function(id: string, op: string): any
	note(`limit:{id}:{op}`)
	return settled(nil)
end
-- s1 working, and a chat on another device (not mentionable from here).
ui.command {
	id = "threads_listed",
	title = "s1 works; a chat on the build box",
	run = function()
		local now = table.clone(sessions.now:peek() :: any)
		local chats = {}
		for _, c in now.chats do
			local x = table.clone(c)
			if x.id == "s1" then
				x.status = "working"
				x.mark = "claude"
			end
			table.insert(chats, x)
		end
		table.insert(chats, { id = "far1", title = "Far away chat", project = "borealis", device = "box", updated = 0, created = 0 })
		now.chats = chats
		sessions.now:set(now)
	end,
}
ui.command { id = "thread_started_limited", title = "The started thread hits its limit", run = function()
	publish("s1", { limits = { { chat = "th-1", resets_at = (THREAD_NOW + 7200) * 1000, auto = true, to = false, harness = "Claude Code" } } })
end }
ui.command {
	id = "thread_limit_gone",
	title = "The delegate's limit is resolved",
	run = function()
		publish("s1", { limits = {} })
	end,
}
-- Every run over: the delegates finished, the running spawn done.
ui.command {
	id = "threads_settle",
	title = "The threads' runs end",
	run = function()
		local now = table.clone(sessions.now:peek() :: any)
		now.children = table.clone(now.children or {})
		local kids = {}
		for _, c in now.children.s1 or {} do
			local x = table.clone(c)
			if x.delegation == "running" then
				x.delegation = "completed"
				x.delegated_end = THREAD_NOW
			end
			table.insert(kids, x)
		end
		now.children.s1 = kids
		sessions.now:set(now)
		publish("s1", { limits = {} })
		local list = table.clone(store.messages:peek()) :: any
		for i, m in list do
			if m.id == "ta1" then
				local r = table.clone(m)
				r.blocks = table.clone(r.blocks)
				for j, b in r.blocks do
					if b.id == "g:t5" then
						local nb = table.clone(b)
						nb.tools = table.clone(nb.tools)
						local t = table.clone(nb.tools[1])
						t.subagent = { ref = "s1--sub--1", title = "scan the repo", status = "done", agent = "claude" }
						nb.tools[1] = t
						r.blocks[j] = nb
					end
				end
				list[i] = r
			end
		end
		store.messages:set(list)
	end,
}
ui.command {
	id = "thread_sent_lands",
	title = "The message on its way lands",
	run = function()
		local list = table.clone(store.messages:peek()) :: any
		for i, m in list do
			if m.id == "ta1" then
				local r = table.clone(m)
				r.blocks = table.clone(r.blocks)
				for j, b in r.blocks do
					if b.id == "t7.m0" then
						local nb = table.clone(b)
						nb.pending = false
						r.blocks[j] = nb
					end
				end
				list[i] = r
			end
		end
		store.messages:set(list)
	end,
}
-- The engine stamps a spawn's and a delegate's chat after their call starts.
local function thread_tools_bound(bound: boolean)
	local list = table.clone(store.messages:peek()) :: any
	for i, m in list do
		if m.id == "ta1" then
			local r = table.clone(m)
			r.blocks = table.clone(r.blocks)
			for j, b in r.blocks do
				if b.id == "g:t2" or b.id == "g:t5" then
					local nb = table.clone(b)
					nb.tools = table.clone(nb.tools)
					for k, t in nb.tools do
						local x = table.clone(t)
						if x.id == "t2" then
							x.delegate = if bound then { ref = "dg-run", title = "Port the parser" } else nil
						elseif x.id == "t4" then
							x.delegate = if bound then { ref = "dg-lim", title = "Run the benchmarks" } else nil
						elseif x.id == "t5" then
							x.subagent = if bound then { ref = "s1--sub--1", title = "scan the repo", status = "running", agent = "claude" } else nil
						end
						nb.tools[k] = x
					end
					r.blocks[j] = nb
				end
			end
			list[i] = r
		end
	end
	store.messages:set(list)
end
ui.command { id = "threads_seed_unbound", title = "Threads, the spawn and delegates not yet bound", run = function()
	seed_threads()
	thread_tools_bound(false)
end }
ui.command { id = "threads_bind", title = "Spawn and delegates bound", run = function()
	thread_tools_bound(true)
end }

local WORDS = "Video two moved to a thread of its own named **\"Audit video 2: /goal card, steer subagent, Cmd+Shift+J\"**, running now. You steer the design there:\n\nAudit the goal card video.\n\nIn this chat **Find every goal card renderer** looks for where the card draws, and [Review the config fix](zeron-chat:md-1) reviews the config change.\n\nWhen both finish I'll merge their results here and note them in [Audit the goal card video](zeron-chat:mt-1)."
local function mentions_reply(streaming: boolean): any
	return {
		id = "ma1",
		role = "assistant",
		text = WORDS,
		at = "Sep 8, 4:30 PM",
		copy = WORDS,
		streaming = streaming,
		blocks = {
			{ id = "g:m1", kind = "tools", summary = "Called 1 tool", tools = { { id = "m1", kind = "thread", verb = "Started thread", target = "Audit the goal card video", thread = { ref = "mt-1", title = "Audit the goal card video" } } } },
			{ id = "g:m4", kind = "tools", summary = "Called 1 tool", tools = { { id = "m4", kind = "thread", verb = "Started thread", target = "Audit video 2: /goal card, steer subagent, Cmd+Shift+J", thread = { ref = "mt-2", title = "Audit video 2: /goal card, steer subagent, Cmd+Shift+J" } } } },
			{ id = "g:m2", kind = "tools", summary = "Called 1 tool", tools = { { id = "m2", kind = "delegate", verb = "Delegated", target = "Review the config fix", delegate = { ref = "md-1", title = "Review the config fix" } } } },
			{
				id = "g:m3",
				kind = "tools",
				summary = "Ran 1 subagent",
				tools = {
					{ id = "m3", kind = "agent", verb = "Ran a subagent", target = "Find every goal card renderer", tag = "Explore", subagent = { ref = "s1--sub--9", title = "Find every goal card renderer", status = "running", agent = "claude", kind = "Explore", model = "claude-haiku-5-5" } },
				},
			},
			{
				id = "mx1",
				kind = "text",
				text = WORDS,
			},
		},
	}
end
local function mentions_seed(streaming: boolean)
	seed_threads()
	local now = table.clone(sessions.now:peek() :: any)
	now.children = table.clone(now.children or {})
	local kids = table.clone(now.children.s1 or {})
	table.insert(kids, { id = "mt-1", parent = "s1", title = "Audit the goal card video", preview = "**Downloading the video** and cutting frames for [Review the config fix](zeron-chat:md-1)…\nThen the audit.", reply = "**Downloading the video** and cutting frames for [Review the config fix](zeron-chat:md-1)…\nThen the audit.", kind = "agent", created_by = "s1", device = "mac", mark = "claude", agent = "claude", harness = "claude-code", model = "opus", status = "working", created = THREAD_NOW - 20, updated = THREAD_NOW - 5 })
	table.insert(kids, { id = "md-1", parent = "s1", title = "Review the config fix", preview = "The config fix holds; `retries` now reads from [Audit the goal card video](zeron-chat:mt", reply = "The config fix holds; `retries` now reads from [Audit the goal card video](zeron-chat:mt", kind = "agent", delegation = "completed", delegated_by = "s1", harness = "codex", model = "gpt-6.1", mark = "openai", agent = "openai", device = "mac", delegated_at = THREAD_NOW - 300, delegated_end = THREAD_NOW - 100, created = THREAD_NOW - 300, updated = THREAD_NOW - 100 })
	ui.shared("chat.subagents", {} :: { any }):set({ { ref = "s1--sub--9", title = "Find every goal card renderer", status = "running", agent = "claude", kind = "Explore", model = "claude-haiku-5-5" } })
	table.insert(kids, { id = "mt-2", parent = "s1", title = "Audit video 2: /goal card, steer subagent, Cmd+Shift+J", kind = "agent", created_by = "s1", device = "mac", mark = "claude", agent = "claude", harness = "claude-code", model = "opus", status = "waiting", created = THREAD_NOW - 20, updated = THREAD_NOW - 5 })
	now.children.s1 = kids
	sessions.now:set(now)
	local list = table.clone(store.messages:peek()) :: any
	table.insert(list, { id = "mu1", role = "user", text = "Audit the second video", at = "Sep 8, 4:29 PM", copy = "Audit the second video" })
	table.insert(list, mentions_reply(streaming))
	store.messages:set(list)
end
ui.command { id = "thread_mentions", title = "A reply names its thread, delegate and subagent", run = function()
	mentions_seed(false)
end }
ui.command { id = "thread_mentions_streaming", title = "The reply naming them still being written", run = function()
	mentions_seed(true)
end }
ui.command { id = "thread_mentions_settle", title = "The reply naming them ends", run = function()
	local list = table.clone(store.messages:peek()) :: any
	for i, m in list do
		if m.id == "ma1" then
			list[i] = mentions_reply(false)
		end
	end
	store.messages:set(list)
end }

-- The theme, for captures in both.
ui.command { id = "theme_light", title = "Light theme", run = function() ui.theme.follow_system(false); ui.theme.current:set("zeron-light") end }
ui.command { id = "theme_dark", title = "Dark theme", run = function() ui.theme.follow_system(false); ui.theme.current:set("zeron-dark") end }
ui.command { id = "opaque", title = "Opaque surfaces", run = function() require("@ds/material").frosted:set(false) end }
ui.command { id = "frosted", title = "Frosted surfaces", run = function() require("@ds/material").frosted:set(true) end }

-- A passage of a reply attached, as the transcript's selection Attach does.
-- Text selected in the transcript, as the host reads it (`read_selection`,
-- which a fixture has none of): a test sets `fake_selection` to `{ text, top,
-- bottom }`, each line `{ x, y, w, h }` in the window.
local SelectionMenu = require("@ds/selection_menu")
local fake_selection = ui.state("fake_selection", nil :: any)
SelectionMenu.read = function(): any
	local s = fake_selection:peek()
	return if type(s) == "table" and type(s.text) == "string" and string.find(s.text, "%S") then s else nil
end
SelectionMenu.clear = function()
	fake_selection:set(nil)
end
-- Two annotations staged on s2's rows, with their badges' anchors: one
-- with a comment of two lines, one with none.
ui.command {
	id = "annotations_seed",
	title = "Two annotations staged on s2",
	run = function()
		local a = chat.shared.add_annotation("s2", { text = "What shall we work on?", anchor = { key = "x2", dy = 0, x = 10, w = 150, lh = 20 } })
		chat.shared.set_comment_of("s2", a, "why this?\nand how")
		chat.shared.add_annotation("s2", { text = "Hello there", source = "docs/plan.md", anchor = { key = "x1", dy = 0, x = 10, w = 80, lh = 20 } })
	end,
}
-- A plain selection staged with no anchor, as an older draft holds one.
ui.command {
	id = "stage_selection",
	title = "A plain selection staged",
	run = function()
		chat.shared.cargo:push { id = "plain1", kind = "quote", name = "Layout", text = "Layout dominates on both machines." }
	end,
}
ui.command {
	id = "stage_two_files_and_quote",
	title = "A picture, a file and a quote staged",
	run = function()
		chat.shared.cargo:push { id = "pic1", kind = "image", name = "shot.png", src = "assets/pictures/wide.png", path = "/work/atlas/shot.png", number = 1 }
		chat.shared.cargo:push { id = "doc1", kind = "file", name = "notes.md", path = "/work/atlas/notes.md", number = 2 }
		chat.shared.attach_quote { text = "Layout dominates on both machines.", who = "Claude" }
	end,
}
-- What's selected in the panel's terminal, staged as the terminal tab stages it.
ui.command {
	id = "stage_terminal",
	title = "A terminal selection staged",
	run = function()
		chat.shared.set_terminal_quote("cargo build\nerror[E0425]: cannot find value")
	end,
}
-- A passage of a reply attached as a chip (upstream's mention tests).
ui.command {
	id = "attach_passage",
	title = "A reply's passage attached",
	run = function()
		chat.shared.attach_quote {
			text = "Layout dominates on both machines, so that is where the work should go first.",
			who = "GPT-5.5",
			from = "Sep 8, 1:43 PM",
		}
	end,
}
ui.command {
	id = "ask_question",
	title = "The agent asks a question",
	run = function()
		if opened then
			publish(opened, {
				ask = {
					request = "q1",
					kind = "question",
					question = {
						header = "Question",
						text = "Which branch should the fix go on?",
						options = {
							{ value = "main", label = "main", detail = "Straight onto the default branch." },
							{ value = "fix", label = "A new branch", detail = "fix/render-loop, opened as a PR." },
						},
					},
				},
			})
		end
	end,
}

ui.command {
	id = "visual_sends",
	title = "A visual sends the person's message",
	run = function()
		local RowProps = require("@app/screens/chat/row_props")
		local went = RowProps.visual_send(opened, store.session:peek(), "Explain the quiz questions I got wrong: 1, 3.", "Quick check")
		note(`visual_send:{went}`)
	end,
}
ui.command {
	id = "visual_sent_lands",
	title = "A message a visual sent, in the transcript",
	run = function()
		store.messages:push { id = "vsent", role = "user", text = "Explain the quiz questions I got wrong: 1, 3.", from_visual = "Quick check" }
	end,
}

-- The same question as the second of two pages (the first answered).
ui.command {
	id = "ask_question_page2",
	title = "The agent's question, on its second page",
	run = function()
		if opened then
			publish(opened, {
				ask = {
					request = "q2",
					kind = "question",
					question = {
						header = "Question",
						text = "And which reviewer?",
						page = 2,
						pages = 2,
						options = {
							{ value = "ada", label = "Ada", detail = "Knows the render loop." },
							{ value = "alan", label = "Alan", detail = "Knows the host." },
						},
					},
				},
			})
		end
	end,
}
stub.question_back = function(id: string, request: string): any
	note(`question_back:{id}:{request}`)
	if opened then
		publish(opened, {
			ask = {
				request = request,
				kind = "question",
				question = {
					header = "Question",
					text = "Which branch should the fix go on?",
					page = 1,
					pages = 2,
					options = {
						{ value = "main", label = "main", detail = "Straight onto the default branch." },
						{ value = "fix", label = "A new branch", detail = "fix/render-loop, opened as a PR." },
					},
				},
			},
		})
	end
	return settled({ "fix" })
end

local ICONS = {
	["acp.factory-droid"] = [==[<svg xmlns="http://www.w3.org/2000/svg" width="16" height="16" viewBox="0 0 900 900" fill="none"><path fill="currentColor" d="M622.037 192.524a10.58 10.58 0 0 1-4.056-2.001 10.573 10.573 0 0 1-3.98-7.89 10.595 10.595 0 0 1 .804-4.452c20.214-49.194 29.134-88.555 14.74-105.033-38.123-43.716-191.004 43.219-239.75 72.663a10.596 10.596 0 0 1-10.841.041 10.576 10.576 0 0 1-4.396-5.07c-20.491-49.089-42.031-83.233-63.865-84.714-57.871-3.96-104.516 165.624-118.17 220.895a10.574 10.574 0 0 1-1.993 4.057 10.572 10.572 0 0 1-7.884 3.977 10.586 10.586 0 0 1-4.447-.802c-49.194-20.215-88.572-29.134-105.033-14.74-43.717 38.123 43.202 191.005 72.644 239.75a10.553 10.553 0 0 1 1.454 4.279 10.573 10.573 0 0 1-6.481 10.958c-49.072 20.491-83.216 42.031-84.715 63.864-3.944 57.871 165.624 104.516 220.913 118.171a10.566 10.566 0 0 1 5.658 3.601 10.57 10.57 0 0 1 2.355 6.281 10.58 10.58 0 0 1-.799 4.442c-20.214 49.194-29.134 88.572-14.739 105.033 38.121 43.717 191.021-43.202 239.767-72.644a10.566 10.566 0 0 1 15.238 5.027c20.489 49.072 42.013 83.216 63.862 84.715 57.871 3.944 104.516-165.624 118.153-220.913a10.603 10.603 0 0 1 9.895-8.021 10.566 10.566 0 0 1 4.449.808c49.193 20.214 88.553 29.116 105.032 14.738 43.718-38.121-43.219-191.022-72.663-239.767a10.602 10.602 0 0 1 1.326-12.655 10.604 10.604 0 0 1 3.703-2.582c49.089-20.49 83.233-42.031 84.714-63.863 3.96-57.871-165.624-104.516-220.895-118.153Zm-66.394-55.478c11.123 19.938-46.196 152.797-88.83 245.724a8.36 8.36 0 0 1-8.239 4.855 8.374 8.374 0 0 1-7.412-6.043c-17.219-60.42-36.899-131.411-57.957-191.675a10.557 10.557 0 0 1 4.924-12.759c52.586-28.721 142.568-66.86 157.514-40.102ZM303.635 153.49c21.953 6.233 75.365 140.709 110.92 236.564a8.364 8.364 0 0 1-2.394 9.249 8.364 8.364 0 0 1-9.504.978c-54.943-30.493-119.013-66.824-176.522-94.546a10.565 10.565 0 0 1-5.528-12.501c16.926-57.44 53.532-148.095 83.028-139.744ZM137.064 343.322c19.921-11.123 152.795 46.197 245.707 88.83a8.369 8.369 0 0 1-1.189 15.652c-60.401 17.219-131.411 36.899-191.675 57.957a10.552 10.552 0 0 1-12.742-4.925c-28.668-52.584-66.876-142.568-40.101-157.514Zm16.443 252.009c6.217-21.953 140.709-75.365 236.564-110.921a8.368 8.368 0 0 1 10.227 11.898c-30.511 54.945-66.842 119.014-94.563 176.507a10.548 10.548 0 0 1-5.229 5.075 10.544 10.544 0 0 1-7.271.468c-57.441-16.822-148.095-53.531-139.728-83.027ZM343.34 761.902c-11.14-19.922 46.197-152.796 88.829-245.707a8.383 8.383 0 0 1 5.713-4.66 8.38 8.38 0 0 1 7.182 1.664 8.371 8.371 0 0 1 2.758 4.184c17.217 60.403 36.898 131.412 57.957 191.675a10.558 10.558 0 0 1-4.942 12.743c-52.568 28.668-142.568 66.875-157.445 40.101h-.052Zm252.009-16.443c-21.971-6.216-75.383-140.709-110.939-236.564a8.37 8.37 0 0 1 11.916-10.228c54.926 30.494 119.014 66.842 176.506 94.563a10.538 10.538 0 0 1 5.527 12.502c-16.909 57.526-53.515 148.094-83.01 139.727Zm166.57-189.834c-19.938 11.141-152.796-46.197-245.724-88.83a8.367 8.367 0 0 1-2.993-12.892 8.378 8.378 0 0 1 4.182-2.759c60.419-17.218 131.41-36.899 191.675-57.958a10.577 10.577 0 0 1 12.758 4.943c28.652 52.568 66.86 142.569 40.102 157.496Zm-16.444-252.009c-6.232 21.971-140.709 75.383-236.562 110.94a8.371 8.371 0 0 1-10.229-11.917c30.495-54.926 66.825-119.012 94.547-176.505a10.555 10.555 0 0 1 12.5-5.528c57.441 16.909 148.096 53.516 139.744 83.01Z"/></svg>]==],
}
local agent_icons = ui.shared("agent_icons", {} :: { [string]: string })
agent_icons:set(ICONS)
ui.command { id = "forget_icons", title = "Forget the registry icons", run = function()
	agent_icons:set({})
end }
ui.command { id = "learn_icons", title = "Hear of the registry icons", run = function()
	agent_icons:set(ICONS)
end }

local work_devices = false
local function add_work_devices(now: any)
	for i, p in now.projects do
		if p.id == "atlas" then
			local kept = table.clone(p)
			kept.repository = "commit:atlas"
			now.projects[i] = kept
		end
	end
	table.insert(now.devices, { id = "pc", name = "Gaming PC", platform = "windows", here = false, online = true, work = true })
	table.insert(now.devices, { id = "lab", name = "Lab box", platform = "linux", here = false, online = true, work = true })
	table.insert(now.devices, { id = "shelf", name = "Shelf mini", platform = "macos", here = false, online = true, work = true, work_off = true })
	table.insert(now.projects, { id = "atlas-pc", name = "atlas", device = "pc", path = "C:/src/atlas", git = true, repository = "commit:atlas" })
end
local function seed()
	local chats: { any } = {}
	for id, m in META do
		table.insert(chats, { id = id, title = m.title or id, project = m.project, device = "mac", updated = 0, created = 0, agent = m.agent })
	end
	table.sort(chats, function(a, b)
		return (a.id :: string) < (b.id :: string)
	end)
	local now: any = {
		state = "ready",
		here = "mac",
		devices = {
			{ id = "mac", name = "MacBook Pro", platform = "macos", here = true, online = true },
			{ id = "box", name = "Build box", platform = "linux", here = false, online = true, seen = ui.now() / 1000 + 86400 },
			{ id = "old", name = "Old laptop", platform = "macos", here = false, online = false, seen = ui.now() / 1000 - 3 * 3600 },
		},
		projects = {
			{ id = "atlas", name = "Atlas", device = "mac", path = "/tmp/atlas", git = true, github = "acme/atlas" },
			{ id = "notes", name = "Notes", device = "mac", path = "/tmp/notes", git = false },
			{ id = "kit", name = "Kit", device = "mac", path = "assets", git = false },
			{ id = "borealis", name = "Borealis", device = "box", path = "/srv/borealis", git = true },
			{ id = "attic", name = "Attic", device = "old", path = "/Users/me/attic", git = true },
		},
		chats = chats,
		places = { pinned = {}, sections = {} },
		places_ready = true,
		archived = {},
	}
	if work_devices then
		add_work_devices(now)
	end
	sessions.now:set(now)
end
seed()
ui.command {
	id = "fixture.cloud_copies",
	title = "Fixture: Cloud machines, each with a copy of Atlas's repository",
	run = function()
		local now = table.clone(sessions.now:peek() :: any)
		now.devices = table.clone(now.devices)
		now.projects = table.clone(now.projects)
		for i, created in { 100, 300, 200 } do
			table.insert(now.devices, { id = `cloud-m{i}`, name = "Cloud session", platform = "cloud", here = false, online = false, cloud = true })
			table.insert(now.projects, { id = `atlas-c{i}`, name = "atlas", device = `cloud-m{i}`, path = "/home/user/atlas", git = true, github = "acme/atlas", created = created })
		end
		sessions.now:set(now)
	end,
}
ui.command {
	id = "fixture.site_project",
	title = "Fixture: Site, a second repository Cloud can open",
	run = function()
		local now = table.clone(sessions.now:peek() :: any)
		now.projects = table.clone(now.projects)
		table.insert(now.projects, { id = "site", name = "Site", device = "box", path = "/srv/site", git = true, github = "acme/site" })
		sessions.now:set(now)
	end,
}
for _, c in { { "connection_reconnecting", "reconnecting" }, { "connection_offline", "offline" }, { "connection_back", nil } } do
	ui.command {
		id = c[1],
		title = `The connection: {c[2] or "back"}`,
		run = function()
			local now = table.clone(sessions.now:peek() :: any)
			now.connection = c[2]
			sessions.now:set(now)
		end,
	}
end
ui.command {
	id = "project_no_git",
	title = "The open chat's project has no git",
	run = function()
		local now = table.clone(sessions.now:peek() :: any)
		now.projects = table.clone(now.projects)
		for i, p in now.projects do
			if p.id == "atlas" then
				local without = table.clone(p)
				without.git = false
				now.projects[i] = without
			end
		end
		sessions.now:set(now)
	end,
}
ui.command {
	id = "stalled_words",
	title = "What a stalled chat's send says",
	run = function()
		local LinkNotice = require("@app/screens/chat/link_notice")
		local base = { here = "mac", devices = {}, stalled = { "far", "near" } }
		ui.state("test_stalled", ""):set(table.concat({
			tostring(LinkNotice.working_says(true, base, { id = "far", device = "box" })),
			tostring(LinkNotice.working_says(true, base, { id = "near", device = "mac" })),
			tostring(LinkNotice.working_says(true, base, { id = "other", device = "box" })),
		}, "|"))
	end,
}
for _, r in { { "rate_41", 41 }, { "rate_gone", nil } } do
	ui.command {
		id = r[1],
		title = `The live rate: {r[2] or "gone"}`,
		run = function()
			store.token_rate:set(r[2])
		end,
	}
end
for _, t in { { "tokens_1_1k", "1.1K" }, { "tokens_gone", nil } } do
	ui.command {
		id = t[1],
		title = `The turn's output so far: {t[2] or "gone"}`,
		run = function()
			store.turn_tokens:set(t[2])
		end,
	}
end
-- The live turn settles, as the host republishes its row.
ui.command {
	id = "turn_settles",
	title = "The live turn settles",
	run = function()
		local n = store.messages:len()
		store.messages:set_key({ n, "streaming" }, false)
	end,
}
-- The ring's numbers: 84k of a 200k window.
ui.command {
	id = "context_84k",
	title = "The context holds 84k of 200k",
	run = function()
		local s = store.session:peek()
		if s and s.id then
			local next_s = table.clone(s) :: any
			next_s.context_tokens, next_s.context_window = 84000, 200000
			store.session:set(next_s)
		end
	end,
}
-- The host's stats: before any turn ended, then after one (its rate and output, a 1h cache with this long left).
local cache_left_ms = ui.state("test_cache_left_ms", 192500)
ui.command {
	id = "stats_none_ended",
	title = "Stats with no turn ended",
	run = function()
		store.stats:set { turns = 0 }
	end,
}
ui.command {
	id = "stats_turn_ended",
	title = "Stats after a turn ended",
	run = function()
		store.stats:set {
			turns = 1,
			cache_ttl = 3600,
			cache_touched = ui.now() - 3600000 + cache_left_ms:peek(),
			last = { tps = "52", output = "1.2K" },
		}
	end,
}
ui.command {
	id = "stats_say",
	title = "The session's numbers",
	run = function()
		store.stats:set {
			turns = 3,
			steps = 7,
			llm = "13.4s",
			tool = "2.0s",
			tps = "137",
			priced = false,
			unpriced = 0,
			estimated = false,
			total = "0",
			total_n = 0,
			split = {},
		}
	end,
}
for _, w in { { "says_consulting", { consulting = true } }, { "says_starting", { machine = "starting" } }, { "says_waking", { machine = "waking" } }, { "says_nothing", { consulting = false, machine = nil } } } do
	ui.command {
		id = w[1],
		title = `The working row: {w[1]}`,
		run = function()
			local s = store.session:peek()
			if s and s.id then
				local next_s = table.clone(s) :: any
				next_s.consulting, next_s.machine = (w[2] :: any).consulting, (w[2] :: any).machine
				store.session:set(next_s)
			end
		end,
	}
end
local made_chats = 0
local sessions_stub = sessions :: any
sessions_stub.cancel_move = function(chat: string): any
	note(`cancel_move:{chat}`)
	return { after = function(_: any, done: (any) -> ()) done(nil) end }
end
-- A new chat on Cloud being made: `slow_cloud_create` holds Cloud's answer
-- until `cloud_create_lands` (or `cloud_create_refused`); `cloud_creates_fail`
-- refuses the next at once.
local SLOW_CLOUD_CREATE = ui.state("fixture_slow_cloud_create", false)
local CLOUD_CREATE_FAILS = ui.state("fixture_cloud_create_fails", false)
local held_create: { ok: (any) -> (), bad: (any) -> (), value: any }? = nil
ui.command { id = "slow_cloud_create", title = "Cloud takes a while to make a new chat", run = function()
	SLOW_CLOUD_CREATE:set(true)
end }
ui.command { id = "cloud_creates_fail", title = "Cloud refuses the next new chat", run = function()
	CLOUD_CREATE_FAILS:set(true)
end }
ui.command { id = "cloud_create_lands", title = "Cloud has made the new chat", run = function()
	local h = held_create
	held_create = nil
	if h then
		h.ok(h.value)
	end
end }
ui.command { id = "cloud_create_refused", title = "Cloud refuses the new chat being made", run = function()
	local h = held_create
	held_create = nil
	if h then
		h.bad({ message = "Cloud is out of credits for new machines." })
	end
end }
stub.creating = function(req: any)
	note(`creating:{req.session}`)
	META[req.session] = { title = "New chat", project = req.project, cloud = true }
	TRANSCRIPTS[req.session] = { { id = req.message_id, role = "user", text = req.text, attachments = {}, waiting = "sending" } }
	seed()
end
stub.created = function(id: string)
	note(`created:{id}`)
	if opened == id then
		publish(id)
	end
end
stub.create_failed = function(id: string)
	note(`create_failed:{id}`)
	META[id] = nil
	TRANSCRIPTS[id] = nil
	seed()
end
local CREATE_FAILS = ui.state("fixture_create_fails", false)
ui.command { id = "create_fails", title = "The next new chat isn't made", run = function()
	CREATE_FAILS:set(true)
end }
sessions_stub.create = function(req: any)
	if CREATE_FAILS:peek() and not req.cloud then
		CREATE_FAILS:set(false)
		note(`create_failed_for:{req.id or "-"}`)
		return { after = function(_self: any, _ok: any, bad: (any) -> ())
			bad("offline")
		end }
	end
	made_chats += 1
	local id = req.id or `new{made_chats}`
	note(`create:{req.project or "none"}:{req.config and req.config.model or ""}`)
	note(`made:{req.project or "-"}|{req.device or "-"}|{req.branch or "-"}|{req.cwd or "-"}{if req.cloud then "|cloud" else ""}`)
	note(`made_id:{id}`)
	META[id] = { title = "New chat", project = req.project, model = req.config and req.config.model }
	if req.cloud then
		META[id].device = `cloud-{id}`
	end
	TRANSCRIPTS[id] = TRANSCRIPTS[id] or {}
	seed()
	if req.cloud then
		if CLOUD_CREATE_FAILS:peek() then
			CLOUD_CREATE_FAILS:set(false)
			META[id] = nil
			return { after = function(_self: any, _ok: any, bad: (any) -> ())
				bad({ message = "Cloud is out of credits for new machines." })
			end }
		end
		if SLOW_CLOUD_CREATE:peek() then
			return { after = function(_self: any, ok: (any) -> (), bad: (any) -> ())
				held_create = { ok = ok, bad = bad, value = { id = id, cwd = "/home/user/atlas" } }
			end }
		end
		return settled({ id = id, cwd = "/home/user/atlas" })
	end
	return settled(id)
end
sessions_stub.archive = function(id: string)
	note(`archive:{id}`)
end
REFS["C:/src/atlas"] = { { name = "main", current = true }, { name = "pc/experiment", current = false } }
ui.command {
	id = "fixture.work_devices",
	title = "Fixture: devices that take work from this one",
	run = function()
		work_devices = true
		seed()
	end,
}
local WORK = ui.state("fixture_work", "")
local held_work: { ok: (any) -> (), value: any }? = nil
ui.command { id = "work_slow", title = "The next send of work takes a while", run = function()
	WORK:set("slow")
end }
ui.command { id = "work_refused", title = "The next send of work is refused", run = function()
	WORK:set("refused")
end }
ui.command { id = "work_lands", title = "The work held has landed", run = function()
	local h = held_work
	held_work = nil
	if h then
		h.ok(h.value)
	end
end }
sessions_stub.send_work = function(req: any): any
	note(`send_work:{req.device}|{req.cwd}|{req.chat}|{req.harness or "-"}`)
	local mode = WORK:peek()
	WORK:set("")
	local landed = { path = `/home/{req.device}/atlas`, project = `atlas-{req.device}`, branch = "main", device = req.device }
	if mode == "refused" then
		return { after = function(_self: any, _ok: any, bad: (any) -> ())
			-- The host rejects with a userdata error, not a table.
			local refusal = newproxy(true)
			getmetatable(refusal).__index = { message = "Lab box has no Claude Code signed in." }
			getmetatable(refusal).__tostring = function()
				return "Lab box has no Claude Code signed in."
			end
			bad(refusal)
		end }
	elseif mode == "slow" then
		return { after = function(_self: any, ok: (any) -> (), _bad: any)
			held_work = { ok = ok, value = landed }
		end }
	end
	return settled(landed)
end
sessions_stub.work_progress = function(_chat: string): any
	return settled(if held_work then { sent = 1572864, total = 4194304 } else nil)
end
sessions_stub.rename = function(id: string, title: string)
	note(`rename:{id}:{title}`)
end
local compare_refused = ui.state("test_compare_refused", false)
sessions_stub.start_compare = function(req: any): any
	local names: { string } = {}
	for _, a in req.agents do
		table.insert(names, `{a.harness}/{a.model}`)
	end
	note(`start_compare:{req.owner}:{req.text}:{table.concat(names, ",")}`)
	if compare_refused:peek() then
		return {
			after = function(_self: any, _ok: any, err: (any) -> ())
				err({ message = "offline" })
			end,
		}
	end
	return settled({ compare = "c9", errors = {} })
end
sessions_stub.keep_compare = function(chat: string, without_merge: boolean?): any
	note(`keep_compare:{chat}{if without_merge then "|without_merge" else ""}`)
	return settled({ status = "kept", merged = false, files = {} })
end
sessions_stub.undo_keep = function(chat: string): any
	note(`undo_keep:{chat}`)
	return settled({ reset = false, merge_stays = false })
end
sessions_stub.retry_compare = function(chat: string): any
	note(`retry_compare:{chat}`)
	return settled(nil)
end
sessions_stub.compare_answer = function(_owner: string, chat: string): any
	return settled(`The whole answer of {chat}.`)
end
sessions_stub.fetch_work = function(key: string, release: boolean?): any
	note(`fetch_work:{key}{if release then "|release" else ""}`)
	return settled({ branch = "zeron/lab-box/main" })
end
sessions_stub.device_profile = function(id: string): any
	note(`profile:{id}`)
	if id == "pc" then
		return settled({ os = "windows", toolchains = { "rustc 1.91.0", "node 22.1.0" }, agents = { "Claude Code" }, signed_out = { "Codex" } })
	end
	return { after = function(_self: any, _ok: any, bad: (any) -> ())
		bad("offline")
	end }
end
sessions_stub.load_sent = function() end
local work_answers: { any } = {}
sessions_stub.ask_work = function(parent: string): any
	note(`ask_work:{parent}`)
	return settled(table.remove(work_answers, 1) or {})
end
for _, look in { "working", "settled", "lost", "failed", "offline" } do
	ui.command {
		id = `delegated_away_{look}`,
		title = `s2's child on Build box: {look}`,
		run = function()
			local now = table.clone(sessions.now:peek() :: any)
			local children = table.clone(now.children or {})
			local kids = {}
			for _, c in children.s2 or {} do
				local kid = table.clone(c)
				if kid.id == "k1" then
					local runs = look == "working" or look == "offline"
					kid.status = if runs then "working" elseif look == "failed" then "failed" else nil
					kid.delegation = if runs then "running" elseif look == "failed" then "failed" else "completed"
				end
				table.insert(kids, kid)
			end
			if look == "settled" then
				work_answers = {
					{ { chat = "k1", settled = false } },
					{ { chat = "k1", settled = true, branch = "zeron/build-box/audit-parser", commit = "c0ffee12", base = "ba5e0001" } },
				}
			elseif look == "lost" then
				sessions.work:set({ k1 = { chat = "k1", settled = true, error = "That device did not answer in time." } })
			elseif look == "failed" then
				sessions.work:set({})
			end
			children.s2 = kids
			now.children = children
			if look == "offline" then
				now.devices = table.clone(now.devices)
				for i, d in now.devices do
					if d.id == "box" then
						now.devices[i] = table.clone(d)
						now.devices[i].online = false
					end
				end
			end
			sessions.now:set(now)
			ui.shared("chat.asks", {} :: { [string]: string }):set({})
		end,
	}
end

ui.command {
	id = "model_less",
	title = "A session with no model",
	run = function()
		META.s3 = { title = "No model", project = "atlas", access = "full", plan = false }
		TRANSCRIPTS.s3 = { { id = "z1", role = "user", text = "Hi" } }
		seed()
	end,
}
-- The agent's catalog row naming the access modes it takes: Auto among them, or not.
local test_access_modes = ui.state("test_access_modes", {} :: { string })
ui.command {
	id = "agent_access_modes",
	title = "The agent's access modes",
	run = function()
		local cat = table.clone(store.catalog:peek())
		cat.harnesses = { { id = "claude-code", label = "Claude", mark = "claude", access_modes = test_access_modes:peek() } }
		store.catalog:set(cat)
	end,
}
-- Sessions holding only a handoff: from another chat (s5), and from another
-- agent, its seam (s6); and the open session's transcript not come yet.
ui.command {
	id = "handed_over",
	title = "A session holding only a handoff",
	run = function()
		META.s5 = { title = "Handed over", project = "atlas", model = "opus", effort = "high", access = "full", plan = false }
		TRANSCRIPTS.s5 = { { id = "h1", role = "system", line = "handoff", text = "", title = "Long chat" } }
		META.s6 = { title = "Moved over", project = "atlas", model = "opus", effort = "high", access = "full", plan = false }
		TRANSCRIPTS.s6 = { { id = "h2", role = "switch", text = "", from = "GPT-5.5", to = "Opus", handoff = true } }
		seed()
	end,
}
ui.command {
	id = "go_empty",
	title = "A chat with nothing said yet",
	run = function()
		META.e1 = { title = "New chat", project = "atlas", model = "opus", effort = "high", access = "full", plan = false, mission_offered = true }
		TRANSCRIPTS.e1 = {}
		seed()
		route.open_session("e1")
	end,
}
ui.command {
	id = "transcript_coming",
	title = "The open session's transcript not come yet",
	run = function()
		local s = store.session:peek()
		if s and s.id then
			store.messages:set({})
			publish(s.id, { state = "loading" })
		end
	end,
}
-- A Codex session on its agent's default model (none set, so none the
-- catalog names): its agent only the one its config records.
ui.command {
	id = "codex_model_less",
	title = "A Codex session with no model",
	run = function()
		META.s3 = { title = "Codex chat", project = "atlas", agent = "codex", harness = "codex", access = "full", plan = false }
		TRANSCRIPTS.s3 = { { id = "z1", role = "user", text = "Hi" } }
		seed()
	end,
}
do
	local long_chat = {}
	for n = 1, 4 do
		local lines = {}
		for l = 1, 14 do
			table.insert(lines, `Message {n}, line {l}: a sentence long enough to fill the bubble's width.`)
		end
		table.insert(long_chat, { id = `l{n}`, role = "user", text = table.concat(lines, "\n") })
		table.insert(long_chat, { id = `r{n}`, role = "assistant", text = `Reply {n}.`, model = "Opus" })
	end
	META.s4 = { title = "Long messages", project = "atlas", model = "opus", effort = "high", access = "full", plan = false }
	TRANSCRIPTS.s4 = long_chat
	seed()
end
local function tool_of(id: string, kind: string, verb: string, target: string): any
	return { id = id, kind = kind, verb = verb, target = target }
end
local GROUPED = {
	{ id = "q1", role = "user", text = "Look into the failing test" },
	{
		id = "w1",
		role = "assistant",
		model = "Opus",
		streaming = true,
		text = "",
		blocks = {
			{ id = "p1", kind = "text", text = "First I'll look around the tests." },
			{ id = "g:x1", kind = "tools", summary = "Ran 2 commands · read 1 file", tools = {
				tool_of("x1", "exec", "Ran", "cargo test"),
				tool_of("x2", "exec", "Ran", "git status"),
				tool_of("x3", "read", "Read", "chat.rs"),
			} },
			{ id = "p2", kind = "text", text = "The second check fails. Reading the code next." },
			{ id = "g:x4", kind = "tools", summary = "Read 2 files", live = true, tools = {
				tool_of("x4", "read", "Read", "lib.rs"),
				tool_of("x5", "read", "Read", "main.rs"),
			} },
		},
	},
}
META.s5 = { title = "Grouped tools", project = "atlas", model = "opus", effort = "high", access = "full", plan = false }
TRANSCRIPTS.s5 = GROUPED
local function line(id: string, role: string, minute: number, text: string, extra: any?): any
	local m: any = { id = id, role = role, text = text, at = `Sep 8, 1:{minute + 40} PM`, copy = text, model = "GPT-5.5" }
	if extra then
		for k, v in extra do
			m[k] = v
		end
	end
	return m
end
TRANSCRIPTS.s6 = {
	line("f0", "user", 0, "Profile the render loop and tell me where the frame time goes."),
	line("f1", "assistant", 1, "Layout is 61% of the frame and paint 22%. The rest is present and input.", {
		blocks = {
			{ id = "g:fr", kind = "tools", summary = "Thought process", tools = {
				{
					id = "fr",
					kind = "thought",
					verb = "Thought process",
					call = "**Reading the frame**\n\nLayout runs twice a frame. Paint is cheap by comparison, and present is a fixed cost whatever the scene holds, so the frame's shape is set by layout alone.\n\n**Where the time goes**\n\nThe second layout pass comes from the sidebar measuring itself after the transcript has settled, so every frame pays for two trees. Moving the sidebar's measure ahead of the transcript's would take one pass out, and the paint cost follows the layout's size, so it would fall too.\n\nI'll profile the present step next, in case the swap chain is waiting on the compositor.",
					prose = true,
				},
			} },
			{ id = "ft", kind = "text", text = "Layout is 61% of the frame and paint 22%. The rest is present and input." },
		},
	}),
	{ id = "switch:1", role = "switch", text = "", from = "Claude Code", to = "Codex", from_mark = "claude", to_mark = "openai" },
	line("f2", "user", 2, "Carry on from here and draft the summary table."),
	line("f3", "assistant", 3, "Here is the summary. Layout dominates on both machines, so that is where the work should go first.\n\nPaint is second, and present is small everywhere."),
	line("f4", "user", 4, "Thanks, ship it."),
	line("f5", "assistant", 5, "Done. The table is in the release notes."),
}
META.s6 = { title = "Switched agents", project = "atlas", model = "sonnet", effort = "medium", access = "full", plan = false }
seed()
ui.command {
	id = "group_grows",
	title = "A third tool joins the open group",
	run = function()
		local n = store.messages:len()
		store.messages:set_key({ n, "blocks", 4, "tools", 3 }, tool_of("x6", "search", "Searched", "fold"))
		store.messages:set_key({ n, "blocks", 4, "summary" }, "Read 2 files · searched 1 time")
	end,
}
do
	local tall = {}
	for i = 1, 20 do
		local paragraphs = {}
		for k = 1, 10 do
			table.insert(paragraphs, `Reply {i}, paragraph {k}: the layout pass runs first, then paint, then present.`)
		end
		local text = table.concat(paragraphs, "\n\n")
		table.insert(tall, { id = `tu{i}`, role = "user", text = `Turn {i}: tell me more.`, at = `Sep 9, 3:{10 + i} PM`, copy = `Turn {i}: tell me more.` })
		table.insert(tall, {
			id = `ta{i}`,
			role = "assistant",
			text = text,
			model = "Opus",
			at = `Sep 9, 4:{10 + i} PM`,
			copy = text,
			blocks = { { id = "t", kind = "text", text = text } },
		})
	end
	META.s7 = { title = "Tall replies", project = "atlas", model = "opus", effort = "high", access = "full", plan = false }
	TRANSCRIPTS.s7 = tall
	seed()
	local added = 0
	ui.command {
		id = "reply_away",
		title = "A reply lands in Tall replies",
		run = function()
			added += 1
			local n = 20 + added
			local paragraphs = {}
			for k = 1, 12 do
				table.insert(paragraphs, `Late reply {n}, paragraph {k}: it came while the chat was away.`)
			end
			local text = table.concat(paragraphs, "\n\n")
			local now = table.clone(TRANSCRIPTS.s7)
			table.insert(now, { id = `tu{n}`, role = "user", text = `Turn {n}: and then?`, at = "Sep 9, 5:00 PM", copy = `Turn {n}: and then?` })
			table.insert(now, { id = `ta{n}`, role = "assistant", text = text, model = "Opus", at = "Sep 9, 5:01 PM", copy = text, blocks = { { id = "t", kind = "text", text = text } } })
			TRANSCRIPTS.s7 = now
			if store.session:peek() and (store.session:peek() :: any).id == "s7" then
				store.messages:set(now)
			end
		end,
	}
	ui.command {
		id = "long_chat",
		title = "Tall replies becomes a long working chat",
		run = function()
			TRANSCRIPTS.s7 = (require("./long_chat_fixture") :: any).chat(150)
			if store.session:peek() and (store.session:peek() :: any).id == "s7" then
				store.messages:set(TRANSCRIPTS.s7)
			end
		end,
	}
	-- `rail_chat`: twelve prompts, their replies' Markdown of every kind, for the prompt rail's captures.
	ui.command {
		id = "rail_chat",
		title = "A chat of twelve prompts",
		run = function()
			local asks = {
				{ "Why does the **sidebar** jump when a chat opens?", "The sidebar measures its rows **before** the chat's title lands, so the first frame uses the old width.\n\n- Hold the width until `on_resize` fires\n- Then ease to the new one" },
				{ "Can you check `cargo test -p zeron-ui` still passes?", "```sh\ncargo test -p zeron-ui --lib\n```\n\nAll 1,204 tests pass." },
				{ "What does the rail's preview card show?", "The prompt, clamped to **three lines**, and the opening of its reply, clamped to *four*. Code like `preview_runs` keeps its wash." },
				{ "Make the ticks a little brighter on hover", "Done: the hovered tick takes the text's ink at 80% and grows to 24 points, its neighbours to 16 and 10." },
				{ "How long does the glide take?", "## Timing\n\nFive hundred milliseconds on CSS `ease-in-out`, over the **whole** distance, never a share of what remains." },
				{ "Is there a test for the width gate?", "Yes. `rail_width_gate` pins it: 768 shows, 767.9 hides." },
				{ "Summarize what changed today", "1. The rail moved into its own module\n2. Hover grows the tick under the pointer\n3. Clicking glides the transcript to that prompt" },
				{ "Does a long conversation still fit?", "Past about sixty prompts the rail **scrolls its ticks** inside a window of 70% of the band, at most 640 points, and follows the lit ones." },
				{ "What about prompts sent by another chat?", "Their card says *Message from* and the chat's name over the prompt, as the bubble does." },
				{ "Can the rail hide on narrow windows?", "It hides below a 768-point conversation column, so the prose never runs under it." },
				{ "Any remaining work?", "> Only the captures.\n\nThe rest is merged and its tests pass." },
				{ "Thanks, ship it", "Shipped. The rail is on the main chat, side chats and each split pane wide enough for it." },
			}
			local list = {}
			for i, pair in asks do
				local prompt: any = { id = `rp{i}`, role = "user", text = pair[1] }
				if i == 9 then
					prompt.sender = { chat = "s2", title = "Short chat" }
				end
				table.insert(list, prompt)
				table.insert(list, { id = `rr{i}`, role = "assistant", text = pair[2], model = "Opus", at = `Nov 13, 2:{10 + i} PM`, copy = pair[2] })
			end
			TRANSCRIPTS.s7 = list
			if store.session:peek() and (store.session:peek() :: any).id == "s7" then
				store.messages:set(TRANSCRIPTS.s7)
			end
		end,
	}
	-- `tall_reply`: a short chat whose one reply is very tall (ui/tall_reply_fixture).
	ui.command {
		id = "tall_reply",
		title = "A short chat with one very tall reply",
		run = function()
			TRANSCRIPTS.s7 = (require("./tall_reply_fixture") :: any).chat()
			if store.session:peek() and (store.session:peek() :: any).id == "s7" then
				store.messages:set(TRANSCRIPTS.s7)
			end
		end,
	}
	local STATUS_TABLE = [[
Beta.5 is almost out. Here's where everything stands:

| Area | Status |
|---|---|
| **Beta.5** | Windows and both Linux builds passed. macOS has been building, signing and notarizing for about 40 minutes; notarization usually takes the longest. It publishes right after. |
| **Memory** | Two of the three fixes are merged in zgx (#1960, #1981); #1945 merges after its checks. Together they bring memory after heavy use to about **264 MB** (was 315, and beta.1 was 271). The memory chat is now chasing the remaining ~50 MB stuck in partly used memory pages. |
| **Streaming** | ff4bff4f's three zgx PRs are open and in CI: append-only text, styled text that follows state, and the fade-in drawn as one piece. Next is the GPU-run fade-in under the glass, worked out with the render chat. Your staging app's build is at 5.9% (from 7.1%), with about 4–4.5% as the next target. |
| **Scrolling** | Waiting on zgx CI: accessibility updates (#1931), zgx's built-in scroll bar (#1961), and the "scrolling stopped" timer (#1975). The Zeron side of each is ready on branches. The working-rings fix is merged. |
| **The scroll-skip / overlapping-rows bug** | Not reproduced, and no cause yet. Tests are in place. If it happens again, send a screenshot and the chat name before navigating away. |
]]
	ui.command {
		id = "status_table",
		title = "A reply with a wide status table",
		run = function()
			TRANSCRIPTS.s7 = {
				{ id = "st1", role = "user", text = "Where does everything stand?" },
				{ id = "st2", role = "assistant", text = STATUS_TABLE, model = "Opus" },
			}
			if store.session:peek() and (store.session:peek() :: any).id == "s7" then
				store.messages:set(TRANSCRIPTS.s7)
			end
		end,
	}
	ui.command {
		id = "long_chat_cross",
		title = "Tall replies becomes a long working chat with other chats' messages",
		run = function()
			TRANSCRIPTS.s7 = (require("./long_chat_fixture") :: any).chat(150, false, true)
			if store.session:peek() and (store.session:peek() :: any).id == "s7" then
				store.messages:set(TRANSCRIPTS.s7)
			end
		end,
	}
	ui.command {
		id = "long_chat_cross_late",
		title = "A long working chat whose last rows aren't whole yet",
		run = function()
			local whole = (require("./long_chat_fixture") :: any).chat(150, false, true)
			local now = {}
			for i, m in whole do
				local early = table.clone(m)
				if i > #whole - 40 and (m.sender or string.sub(m.id, 1, 2) == "ly") then
					early.text = string.sub(m.text, 1, 40)
					early.copy = early.text
					if early.blocks then
						early.blocks = { early.blocks[1] }
					end
				end
				table.insert(now, early)
			end
			TRANSCRIPTS.s7 = now
			if store.session:peek() and (store.session:peek() :: any).id == "s7" then
				store.messages:set(now)
			end
		end,
	}
	ui.command {
		id = "long_chat_cross_fill",
		title = "The long working chat's last rows come whole",
		run = function()
			TRANSCRIPTS.s7 = (require("./long_chat_fixture") :: any).chat(150, false, true)
			if store.session:peek() and (store.session:peek() :: any).id == "s7" then
				store.messages:set(TRANSCRIPTS.s7)
			end
		end,
	}
	ui.command {
		id = "long_chat_sent",
		title = "Tall replies becomes a long working chat, its last turn to come",
		run = function()
			TRANSCRIPTS.s7 = (require("./long_chat_fixture") :: any).chat(150, true)
			if store.session:peek() and (store.session:peek() :: any).id == "s7" then
				store.messages:set(TRANSCRIPTS.s7)
			end
		end,
	}
	local stage = 0
	ui.command {
		id = "long_chat_streams",
		title = "The long working chat's last reply streams a step",
		run = function()
			local fixture = require("./long_chat_fixture") :: any
			local stages = fixture.stages()
			local n = store.messages:len()
			if stage < 0 then
				return
			end
			stage += 1
			if stage == 1 then
				local prompt = store.messages:peek()[n]
				if prompt and prompt.role == "user" and prompt.waiting then
					store.messages:set_key({ n, "waiting" }, ui.null)
				end
				store.messages:push { id = "orbit-trigger", role = "assistant", text = "", model = "Opus", streaming = true, started = ui.now() / 1000, tools = {}, blocks = {} }
				publish(opened :: any, { running = true })
				n += 1
			end
			local s = stages[stage]
			if s then
				ui.batch(function()
					store.messages:set_key({ n, "blocks" }, s.blocks)
					store.draft:set { id = "orbit-trigger", text = s.part_text or "", part = s.part, part_text = s.part_text }
				end)
				return
			end
			local done = fixture.trigger()
			local text = {}
			for _, b in done do
				if b.kind == "text" then
					table.insert(text, b.text)
				end
			end
			ui.batch(function()
				store.messages:set_key({ n, "blocks" }, done)
				store.messages:set_key({ n, "text" }, table.concat(text, "\n\n"))
				store.messages:set_key({ n, "streaming" }, false)
				store.messages:set_key({ n, "at" }, "Nov 10, 1:13 PM")
				store.draft:set { id = "", text = "" }
			end)
			publish(opened :: any, { running = false })
			stage = -1
		end,
	}
end
do
	local fix = "The second check fails: the engine drops before the write lands. The fix:\n\n```rust\nlet ack = engine.write(doc, change).await?;\nack.persisted().await?;\n```\n\nIt passes now, **200 runs** in a row."
	TRANSCRIPTS.s8 = {
		{ id = "cu0", role = "user", text = "Look into the failing test", at = "Sep 8, 1:40 PM", copy = "Look into the failing test" },
		{
			id = "ca0",
			role = "assistant",
			text = "First I'll look around the tests.\n\n" .. fix,
			model = "Opus",
			at = "Sep 8, 1:41 PM",
			copy = "First I'll look around the tests.\n\n" .. fix,
			blocks = {
				{ id = "p1", kind = "text", text = "First I'll look around the tests." },
				{ id = "g:k1", kind = "tools", summary = "Ran 1 command · read 1 file", tools = {
					{ id = "k1", kind = "exec", verb = "Ran", target = "cargo test" },
					{ id = "k2", kind = "read", verb = "Read", target = "chat.rs" },
				} },
				{ id = "p2", kind = "text", text = fix },
			},
			compact = {
				{ id = "work", kind = "work", summary = "Worked for 12s", tools = {
					{ id = "k1", kind = "exec", verb = "Ran", target = "cargo test" },
					{ id = "k2", kind = "read", verb = "Read", target = "chat.rs" },
				}, blocks = {
					{ id = "p1", kind = "text", text = "First I'll look around the tests." },
					{ id = "g:k1", kind = "tools", summary = "Ran 1 command · read 1 file", tools = {
						{ id = "k1", kind = "exec", verb = "Ran", target = "cargo test" },
						{ id = "k2", kind = "read", verb = "Read", target = "chat.rs" },
					} },
				} },
				{ id = "p2", kind = "text", text = fix },
			},
		},
		{ id = "cu1", role = "user", text = "Thanks, ship it.", at = "Sep 8, 1:42 PM", copy = "Thanks, ship it." },
		{ id = "ca1", role = "assistant", text = "Done. The release workflow is running.", model = "Opus", at = "Sep 8, 1:43 PM", copy = "Done. The release workflow is running.", blocks = { { id = "t", kind = "text", text = "Done. The release workflow is running." } } },
	}
	META.s8 = { title = "Fix the failing test", project = "atlas", model = "opus", effort = "high", access = "full", plan = false }
	TRANSCRIPTS.s9 = {
		line("g0", "user", 0, "Look at the flaky upload test."),
		line("g1", "assistant", 1, "It races the progress callback; I'll pin the order."),
		{ id = "switch:9", role = "switch", text = "", from = "Devin", to = "Factory Droid", from_mark = "devin", to_mark = "acp.factory-droid" },
		line("g2", "user", 2, "hello"),
	}
	META.s9 = { title = "Moved to Factory Droid", project = "atlas", model = "droid", effort = "high", access = "full", plan = false, agent = "acp.factory-droid" }
	seed()
end
ui.command {
	id = "bare_reply",
	title = "A reply starts with nothing to show",
	run = function()
		store.messages:push {
			id = "e1",
			role = "assistant",
			text = "",
			model = "Opus",
			streaming = true,
			started = ui.now() / 1000,
			blocks = {},
		}
	end,
}
ui.command {
	id = "add_to_chat",
	title = "Add two project files to the chat",
	run = function()
		require("@app/screens/chat/shared").add_to_chat({ "src/lib.rs", "docs/notes.md" }, "/tmp/atlas")
	end,
}
ui.command {
	id = "drop_pictures",
	title = "Drop a GIF, a HEIC and a PNG",
	run = function()
		require("@app/screens/chat/shared").attach_files({
			{ name = "spin.gif", path = "assets/spin.gif" },
			{ name = "photo.heic", path = "assets/photo.heic" },
			{ name = "zgx.png", path = "assets/favicons/zgx.png" },
		})
	end,
}
ui.command {
	id = "leave_comments",
	title = "Leave two review comments",
	run = function()
		local shared = require("@app/screens/chat/shared")
		local id = shared.attach_comment({ file = "src/app.rs", line = 12, body = "Rename this." })
		shared.attach_comment({ file = "docs/guide.md", line = 3, body = "Typo here.\nAnd here." })
		shared.update_comment(id, "Rename this.\nIt reads badly.")
	end,
}
ui.command {
	id = "comment_from_files",
	title = "Leave a comment from the files pane",
	run = function()
		local shared = require("@app/screens/chat/shared")
		local id = shared.attach_comment({ path = "/proj/src/app.rs", line = 12, body = "Rename this.", root = "/proj" })
		ui.state("test_comment_id", ""):set(id)
	end,
}
ui.command {
	id = "plugin_diff_comments",
	title = "A plugin leaves two comments on a diff",
	run = function()
		local shared = require("@app/screens/chat/shared")
		shared.attach_comment({ file = "src/graph.rs", line = 10, to = 12, side = "R", snippet = " fn lanes() {}\n-fn rows() {}\n+fn rows(n: usize) {}", body = "Keep the old name.", plugin = "git", key = "k1", session = "s2" })
		shared.attach_comment({ file = "src/old.rs", line = 4, side = "L", body = "Why did this go?", plugin = "git", key = "k2", session = "s2" })
	end,
}
-- Asked again under k1 (its card's Edit), then k2 taken off by the plugin.
ui.command {
	id = "plugin_comment_edited",
	title = "The plugin asks k1 again with new words",
	run = function()
		local shared = require("@app/screens/chat/shared")
		shared.attach_comment({ file = "src/graph.rs", line = 10, to = 12, side = "R", body = "Keep the old name, it's public.", plugin = "git", key = "k1", session = "s2" })
	end,
}
ui.command {
	id = "plugin_comment_withdrawn",
	title = "The plugin takes k2 off",
	run = function()
		require("@app/screens/chat/shared").remove_plugin_comment("git", "k2")
	end,
}
local plugin_comments = ui.state("test_plugin_comments", "")
local plugin_notes = ui.state("test_plugin_notes", "")
ui.effect(function()
	local shared = require("@app/screens/chat/shared")
	local keys: { string } = {}
	local notes: { string } = {}
	for key, c in shared.plugin_comments().git or {} do
		table.insert(keys, `{key}@{c.session}`)
		table.insert(notes, `{key}={c.body}`)
	end
	table.sort(keys)
	table.sort(notes)
	plugin_comments:set(table.concat(keys, ","))
	plugin_notes:set(table.concat(notes, ","))
end)
local lifted: any = nil
local lifted_said = ui.state("test_lifted", "")
ui.command {
	id = "draft_lift",
	title = "A plugin takes the draft",
	run = function()
		lifted = require("@app/screens/chat/shared").lift()
		lifted_said:set(if lifted then `{lifted.text}|{#lifted.cargo}` else "nothing")
	end,
}
ui.command {
	id = "draft_lay",
	title = "A plugin puts the draft back",
	run = function()
		if lifted then
			require("@app/screens/chat/shared").lay(lifted)
			lifted = nil
		end
	end,
}
ui.command {
	id = "comment_moves",
	title = "The comment is carried two lines down",
	run = function()
		local shared = require("@app/screens/chat/shared")
		shared.move_comment(ui.state("test_comment_id", ""):peek(), 14)
	end,
}
local function long_reply_text(): string
	local parts: { string } = {}
	for i = 1, 100 do
		table.insert(parts, `## Part {i}`)
		table.insert(parts, `Part {i} explains how the render loop spends its frame: layout first, then paint, then present. The numbers below come from a trace of section {i}, read over several runs so one slow frame doesn't skew them.`)
		table.insert(parts, `- layout takes **{40 + i % 20}%**\n- paint takes {20 + i % 10}%\n- present takes the rest`)
		table.insert(parts, "```rust\nfn part_" .. i .. "(frame: &Frame) -> Duration {\n    frame.layout + frame.paint\n}\n```")
	end
	return table.concat(parts, "\n\n")
end
ui.command {
	id = "long_reply",
	title = "A long reply arrives",
	run = function()
		local text = long_reply_text()
		store.messages:push {
			id = "long1",
			role = "assistant",
			text = text,
			model = "Opus",
			at = "Sep 8, 2:00 PM",
			copy = text,
			blocks = { { id = "t", kind = "text", text = text } },
		}
	end,
}
local function long_thread(steps: number): { any }
	local blocks: { any } = {}
	for n = 1, steps do
		local text = `Step {n} of {steps}. I read src/invoices.ts and noted what step {n} needs from it.`
		if n % 5 == 0 then
			text ..= "\n\n```ts\nfunction summarize(invoice: Invoice): InvoiceSummary {\n  const total = invoiceTotal(invoice);\n  return { id: invoice.id, totalCents: total };\n}\n```"
		end
		table.insert(blocks, { id = `t{n}`, kind = "text", text = text })
		table.insert(blocks, {
			id = `g:toolu_{n}`,
			kind = "tools",
			summary = "Read 1 file",
			live = false,
			tools = { { id = `toolu_{n}`, kind = "read", verb = "Read", target = "invoices.ts", call = "src/invoices.ts" } },
		})
	end
	table.insert(blocks, { id = "tend", kind = "text", text = "All steps done. LONGTHREAD-END" })
	local texts = {}
	for _, b in blocks do
		if b.kind == "text" then
			table.insert(texts, b.text)
		end
	end
	local whole = table.concat(texts, "\n\n")
	return {
		{ id = "lt1", role = "user", text = `/longthread {steps}` },
		{ id = "lt2", role = "assistant", text = whole, model = "Opus", at = "Nov 13, 9:00 PM", copy = whole, blocks = blocks },
	}
end
ui.command {
	id = "long_thread",
	title = "A thread of a thousand steps",
	run = function()
		TRANSCRIPTS.s7 = long_thread(1000)
		if store.session:peek() and (store.session:peek() :: any).id == "s7" then
			store.messages:set(TRANSCRIPTS.s7)
		end
	end,
}
ui.command {
	id = "many_long_messages",
	title = "Many long messages",
	run = function()
		local words = string.rep("A line of a long message, about what was done and why. ", 120)
		for i = 1, 400 do
			local mine = i % 2 == 1
			store.messages:push {
				id = `many{i}`,
				role = if mine then "user" else "assistant",
				text = `Message {i}: {words}`,
				model = if mine then nil else "Opus",
				blocks = if mine then nil else { { id = "t", kind = "text", text = `Message {i}: {words}` } },
			}
		end
	end,
}
ui.command {
	id = "long_reply_grows",
	title = "The long reply grows",
	run = function()
		local n = store.messages:len()
		local m = store.messages:peek()[n]
		if not m or m.id ~= "long1" then
			return
		end
		local text = m.text .. "\n\nAnd one part more, at its end."
		store.messages:set_key({ n, "text" }, text)
		store.messages:set_key({ n, "blocks" }, { { id = "t", kind = "text", text = text } })
	end,
}
ui.command {
	id = "open_model_picker",
	title = "Open the model picker",
	run = function()
		note(`model_picker:{tostring(require("@app/screens/chat").open_model_picker())}`)
	end,
}
ui.command {
	id = "add_picture_to_chat",
	title = "Add a picture of a project here to the chat",
	run = function()
		require("@app/screens/chat/shared").add_to_chat({ "favicons/zgx.png" }, "assets")
	end,
}
ui.command {
	id = "add_far_picture_to_chat",
	title = "Add a picture of a project elsewhere to the chat",
	run = function()
		require("@app/screens/chat/shared").add_to_chat({ "ui/logo.png" }, "/srv/borealis")
	end,
}
ui.command {
	id = "emoji_turn",
	title = "A turn with emoji and wrapped code",
	run = function()
		local reply = "Shipped 🚀 and the tests are green ✅. Dark text keeps its colours: 👍🏽 ❤️ 🇯🇵 👩‍💻 🌚.\n\n"
			.. "The fix lives in `crates/zgx-script/src/reactive/ownership_of_effect_runs_and_their_timers.rs`, which a narrow column wraps mid-span, and `short` stays one piece."
		store.messages:push { id = "eu1", role = "user", text = "Did it ship? 🤞 Tell me 😅", at = "Sep 8, 1:50 PM", copy = "Did it ship?" }
		store.messages:push {
			id = "ea1",
			role = "assistant",
			text = reply,
			model = "Opus",
			at = "Sep 8, 1:50 PM",
			copy = reply,
			blocks = { { id = "t", kind = "text", text = reply } },
		}
	end,
}
local panel_stub: any = (require :: any)("@app/screens/panel")
;(require("@app/screens/chat/threads") :: any).opener = function(session: string, thread: string?)
	note(`threads_open:{session}:{thread or ""}`)
end
panel_stub.open_plugin_tab = function(session: any, tab: any)
	local c = if type(tab.data) == "table" then tab.data.commit else nil
	note(`plugin_tab:{if type(session) == "table" then session.id else session}:{tab.plugin}:{tab.kind}:{if c then `{c.base}..{c.sha}` else ""}`)
end
panel_stub.open_file = function(session: any, path: string, _project: any?, at: any?)
	local line = if type(at) == "table" then at.line elseif type(at) == "number" then at else nil
	note(`open_file:{if type(session) == "table" then session.id else session}:{path}{if line then `@{line}` else ""}`)
end
-- The review host (src/chat/review.rs), stood in for: each call noted, s2's
-- review published as the host does. Start runs it (Reviewing); `review_lands`
-- brings its findings, as the reviewer's read does, and its row into s2's
-- transcript where it was asked; Fix hands back the fixable findings asked
-- for (one, or every one) as their comments, and they're fixable no more.
local Review = require("@app/screens/chat/review")
local REVIEW_SCOPES = {
	{ key = "uncommitted", label = "Uncommitted", add = 12, del = 3, empty = false, picked = true },
	{ key = "latest_turn", label = "Latest turn", add = 4, del = 1, empty = false, picked = false },
}
local function review_state(look: string): any
	local base = { scope = "uncommitted", scopes = REVIEW_SCOPES, start_label = "Review uncommitted", tip = "Review uncommitted with a fresh agent", reviewable = true, busy = false, add = 12, del = 3, findings = {}, fix_open = 0 }
	if look == "idle" then
		base.label, base.action = "Review", "start"
	elseif look == "busy" then
		base.label, base.action, base.busy, base.reviewer = "Reviewing", "inert", true, "Claude Code · haiku"
	elseif look == "done" then
		base.label, base.action, base.reviewer = "1 finding", "open", "Claude Code · haiku"
		base.block = { status = "done" }
		base.fix_open = 1
		base.findings = {
			{ id = "F1", severity = "Bug", title = "A token can reach the log when a request fails", body = "", location = "crates/engine/src/rpc.rs:212", path = "crates/engine/src/rpc.rs", line = 212, outcome = "fixed", commit = "abcdef1", fixable = false },
			{ id = "F2", severity = "Risk", title = "The retry has no limit", body = "It loops forever offline.", location = "crates/client/src/conn.rs:88", path = "crates/client/src/conn.rs", line = 88, outcome = "open", fixable = true },
			{ id = "F3", severity = "Nit", title = "The new test doesn't run on Linux", body = "", location = "apps/zgx/src/chat.rs:40", path = "apps/zgx/src/chat.rs", line = 40, outcome = "skipped", reason = "Linux runs it in CI.", fixable = false },
		}
	elseif look == "none" then
		base.reviewable = false
	end
	return base
end
local function set_review(state: any)
	local all = ui.shared("review.chats", {} :: any)
	local now = table.clone(all:peek())
	now.s2 = state
	all:set(now)
end
Review.host = function(name: string, args: { [string]: any }): any
	note(`{name}:{args.chat or ""}{if args.scope then ":" .. args.scope elseif args.id then ":" .. args.id else ""}`)
	local now = (ui.shared("review.chats", {} :: any):peek() :: any)[args.chat or ""]
	if name == "review.start" and now then
		set_review(review_state("busy"))
	elseif name == "review.fix" and now then
		local next = table.clone(now)
		next.findings = {}
		local out = {}
		for _, f in now.findings or {} do
			local one = table.clone(f)
			if f.fixable and (args.id == nil or args.id == f.id) then
				one.fixable = false
				table.insert(out, { path = f.path, line = f.line, body = `{f.severity}: {f.title}` })
			end
			table.insert(next.findings, one)
		end
		next.fix_open = 0
		for _, f in next.findings do
			next.fix_open += if f.fixable then 1 else 0
		end
		set_review(next)
		return settled(out)
	end
	return settled(nil)
end
for _, look in { "idle", "busy", "done", "none" } do
	ui.command {
		id = `review_{look}`,
		title = `Review: {look}`,
		run = function()
			set_review(review_state(look))
		end,
	}
end
-- Pressed again over a landed block: the host keeps that block, its outcomes and Fix while the new run works.
ui.command {
	id = "review_again",
	title = "Review: a new run over the landed block",
	run = function()
		local now = review_state("done")
		now.label, now.action, now.busy, now.tip = "Reviewing", "inert", true, "The reviewer is working."
		set_review(now)
	end,
}
-- The agent committed F2's lines away: open, no Fix, outdated (proto `refresh`).
ui.command {
	id = "review_outdated",
	title = "Review: a finding gone outdated",
	run = function()
		local now = review_state("done")
		now.findings[2].fixable, now.findings[2].outdated = false, true
		now.fix_open, now.outdated = 0, 1
		set_review(now)
	end,
}
ui.command {
	id = "review_lands",
	title = "Review: its findings land where it was asked",
	run = function()
		set_review(review_state("done"))
		local list = table.clone(TRANSCRIPTS.s2 or {})
		table.insert(list, { id = "review:t1", role = "system", line = "review", chat = "s2" })
		TRANSCRIPTS.s2 = list
		if store.session:peek() and store.session:peek().id == "s2" then
			store.messages:set(list)
		end
	end,
}
-- After `secrets_fail` a page refuses a sign-in and the engine a secret, a moment later, and a key no field holds goes on to `typing.key`, as from the shell's root.
local secrets_fail = false
local function refused_soon(ok: boolean, value: any): any
	return { after = function(_self: any, good: (any) -> (), bad: (any) -> ())
		ui.after(100, function()
			(if ok then good else bad)(value)
		end)
	end }
end
store.answer_secret = function(id: string, request: string, secret: string?): any
	note(`secret:{id}:{request}:{secret or "declined"}`)
	return if secrets_fail then refused_soon(false, { message = "failed" }) else settled(nil)
end
-- A sign-in card's (src/chat.rs `chat.answer_sign_in`): the page took it.
store.answer_sign_in = function(id: string, request: string, values: any?): any
	note(`sign_in:{id}:{request}:{if values then `{values.account or "-"}|{values.password or "-"}|{values.code or "-"}` else "on the page"}`)
	return if secrets_fail then refused_soon(true, "rejected") else settled("filled")
end
ui.command {
	id = "secrets_fail",
	title = "What the person types on a card is refused",
	run = function()
		secrets_fail = true
	end,
}
-- A computer card's answer (src/chat.rs `chat.answer_computer`); `computer_fail_next` makes the next one fail offline.
local computer_fails = false
store.answer_computer = function(id: string, request: string, question: string, answer: string): any
	note(`computer:{id}:{request}:{question}:{answer}`)
	if computer_fails then
		computer_fails = false
		return { after = function(_self: any, _ok: any, bad: (any) -> ())
			bad({ message = "offline" })
		end }
	end
	return settled(nil)
end
ui.command {
	id = "computer_fail_next",
	title = "The next computer answer fails",
	run = function()
		computer_fails = true
	end,
}
-- Computer use's rows, as src/chat.rs writes each (zeron_proto's words): an answered call, the denied notice; the engine's notes. What it asks is the composer's (`computer_asks`, `computer_asks_front`).
local function consent_choice(key: string, label: string, answer: string, primary: boolean?): any
	return { key = key, label = label, answer = answer, primary = primary == true }
end
local CONSENTS = {
	computer_asks = {
		request = "req-c1",
		question = "q1",
		place = "app",
		title = "Let the agent use Ghostty?",
		detail = "It sees and controls Ghostty windows in the background. Your mouse and keyboard stay yours.",
		risk = "Zeron could run commands that change files and settings on this Mac.",
		disclosure = "Computer use lets Zeron use apps on your computer. It may take screenshots and act in the background. You can stop it at any time from the chat.",
		choices = {
			consent_choice("deny", "Deny", "Deny"),
			consent_choice("always", "Always", "Always allow Ghostty"),
			consent_choice("allow", "Allow in this chat", "Allow", true),
		},
	},
	computer_asks_permission = {
		request = "req-p1",
		question = "qp",
		place = "permission",
		title = "Turn on Input Monitoring first",
		detail = "Without it Zeron can't notice when you take over, so nothing has started. The agent goes on by itself once it is on. If macOS asks to quit and reopen Zeron, say yes: the agent waits.",
		choices = {
			consent_choice("deny", "Not now", "Deny"),
			consent_choice("allow", "Open System Settings", "Allow", true),
		},
	},
	computer_asks_front = {
		request = "req-f1",
		question = "qf",
		place = "app",
		title = "Bring Safari to the front?",
		detail = "Zeron needs it in front to type. It will cover your screen until the turn ends.",
		choices = {
			consent_choice("no", "No", "No"),
			consent_choice("allow", "Allow for this turn", "Allow for this turn", true),
		},
	},
}
local function consent_ask(which: string): any
	local consent = (CONSENTS :: any)[which]
	return { request = consent.request, kind = "consent", consent = consent, question = { text = consent.title, options = {}, multi = false, page = 1, pages = 1 } }
end
for which in CONSENTS do
	ui.command {
		id = which,
		title = `The agent asks: {which}`,
		run = function()
			publish("s2", { ask = consent_ask(which) })
		end,
	}
end
ui.command {
	id = "sign_in_asks",
	title = "The agent asks to sign in",
	run = function()
		publish("s2", { ask = {
			request = "req-s1",
			kind = "sign_in",
			sign_in = { origin = "https://shop.example", fields = { "account", "password" } },
			question = { text = "Sign in to shop.example", secret = true, options = {}, multi = false, page = 1, pages = 1 },
		} })
	end,
}
ui.command {
	id = "sign_in_settles",
	title = "That sign-in is filled in",
	run = function()
		publish("s2", { ask = ui.null })
		store.messages:push({ id = "ca3", role = "assistant", text = "", copy = "", blocks = { { id = "g1", kind = "line", line = "sign_in", status = "saved", site = "https://shop.example", text = "Sign in to shop.example" } } })
	end,
}
ui.command {
	id = "computer_turn",
	title = "Computer use's rows and notes",
	run = function()
		store.messages:push({ id = "cu1", role = "user", text = "/computer-use open Ghostty", at = "Sep 8, 2:00 PM", copy = "/computer-use open Ghostty" })
		store.messages:push({
			id = "ca1",
			role = "assistant",
			text = "",
			model = "Opus",
			at = "Sep 8, 2:01 PM",
			copy = "",
			blocks = {
				{ id = "c0", kind = "line", line = "computer_consent", outcome = "allowed", text = "Allowed once" },
				{ id = "d1", kind = "line", line = "computer_notice", notice = "control_denied", text = "Computer is off for ordinary turns", lines = { "Send this request with /computer-use to let the agent use the desktop once." }, action = "Use for this request" },
			},
		})
		store.messages:push({ id = "cs1", role = "system", line = "computer_notice", notice = "revoked", text = "Desktop access revoked by you (Esc)" })
		store.messages:push({ id = "cs2", role = "system", line = "computer_notice", notice = "paused", text = "Paused while you used Safari" })
		store.messages:push({ id = "cs3", role = "system", line = "computer_notice", notice = "left_open", text = "Left 2 Ghostty windows open", app = "Ghostty" })
		store.messages:push({ id = "cs4", role = "system", line = "computer_notice", notice = "unavailable", text = "Computer is unavailable for this turn", lines = { "The desktop host is offline." } })
		store.messages:push({ id = "cs5", role = "system", line = "computer_notice", notice = "setup", text = "Computer control needs setup", lines = {} })
	end,
}
-- The engine's answer lands: the question goes, and what it came to is a row.
ui.command {
	id = "computer_settle",
	title = "The engine settles the foreground question",
	run = function()
		publish("s2", { ask = ui.null })
		store.messages:push({ id = "ca2", role = "assistant", text = "", copy = "", blocks = { { id = "f1", kind = "line", line = "computer_notice", notice = "foreground", text = "You allowed Safari to come to the front" } } })
	end,
}
-- A turn in the browser (ds/control_card): its block, and the engine's record in the shared `control_sessions`, which a test sets.
local function control_tool(id: string, verb: string): any
	return { id = id, kind = "exec", verb = verb }
end
ui.command {
	id = "control_turn",
	title = "A turn in the browser",
	run = function()
		local ControlCard = (require :: any)("@ds/control_card")
		ControlCard.host = {
			turns = function(message: string): any
				return { chat = "s2", turns = { "ctl-u" }, first = message == "ctl-a" }
			end,
			follow = function(chat: string, turns: { string }, place: string)
				note(`control_follow:{chat}:{table.concat(turns, "+")}:{place}`)
			end,
			unfollow = function(chat: string)
				note(`control_unfollow:{chat}`)
			end,
			picture = function(chat: string, turn: string, seq: number, ended: number)
				note(`control_picture:{chat}:{turn}:{seq}:{ended}`)
			end,
			stop = function(chat: string)
				note(`control_stop:{chat}`)
			end,
			hold = function(chat: string, held: boolean)
				note(`control_hold:{chat}:{held}`)
			end,
		}
		local calls = { control_tool("b1", "Opened shop.example"), control_tool("b2", "Clicked “Add to cart”") }
		local block = { id = "c:b1", kind = "control", place = "browser", summary = "Browser · 2 steps", live = true, tools = calls }
		store.messages:push({ id = "ctl-u", role = "user", text = "Order 3 mugs", at = "Sep 8, 2:10 PM", copy = "Order 3 mugs" })
		store.messages:push({ id = "ctl-a", role = "assistant", text = "", copy = "", streaming = true, started = os.time(), blocks = { block } })
	end,
}
ui.command {
	id = "control_turn_ends",
	title = "That turn's reply ends",
	run = function()
		for i, m in store.messages:peek() do
			if m.id == "ctl-a" then
				local done = table.clone(m)
				done.streaming, done.at = false, "Sep 8, 2:11 PM"
				store.messages:set_key({ i }, done)
			end
		end
	end,
}
-- The app taking web links (ds/links, as the shell sets it for "Open links
-- in Zeron"): each link opened is noted, nothing else happens.
ui.command {
	id = "set_opener",
	title = "Take web links",
	run = function()
		local Links = require("@ds/links")
		Links.opener = function(url: string): boolean
			note(`opener:{url}`)
			return true
		end
	end,
}
local open_links = ui.state("test_open_links", "zeron")
ui.command {
	id = "set_links",
	title = "Links as the shell sets them",
	run = function()
		local Links = require("@ds/links")
		Links.panel = function(url: string): boolean
			note(`panel:{url}`)
			return true
		end
		Links.in_app = function(): boolean
			return open_links:peek() == "zeron"
		end
		Links.opener = function(url: string): boolean
			return open_links:peek() == "zeron" and (Links.panel :: any)(url)
		end
	end,
}
sessions_stub.link = function(id: string): any
	return settled(`zeron://open/chat/{id}?workspace=w1`)
end
local files_stub = (require :: any)("@app/screens/files/api")
files_stub.reveal = function(target: any, path: string): any
	note(`reveal:{target.chat}:{target.root}:{path}`)
	return settled(nil)
end
files_stub.open_external = function(target: any, path: string): any
	note(`browse:{target.chat}:{target.root}:{path}`)
	return settled(nil)
end
files_stub.read = function(_target: any, path: string): any
	return settled({ path = path, text = '[package]\nname = "atlas"\n', size = 26, encoding = "utf8", truncated = false })
end
files_stub.list = function(_target: any, dir: string): any
	local entries = if dir == "" then { { name = "Cargo.toml", path = "Cargo.toml", dir = false, kind = "file", size = 26, ignored = false, readonly = false } } else {}
	return settled({ can_move = false, can_delete = false, truncated = false, entries = entries })
end
ui.command {
	id = "link_turn",
	title = "A turn with file links",
	run = function()
		local s = table.clone(store.session:peek() or {})
		s.cwd = "/work/atlas"
		store.session:set(s)
		store.messages:push {
			id = "lu1",
			role = "user",
			text = "Look at [chat.rs](zeron-file:src/chat.rs) please, as in [Long chat](zeron-chat:s1), and [the site](https://example.com/)",
			at = "Sep 8, 1:50 PM",
			copy = "Look at chat.rs please",
		}
		local reply = "The fix is in [the parser](src/parse.rs#L12) and [the host](/work/atlas/src/main.rs:40). "
			.. "Not [this one](/etc/hosts.conf), nor [the docs](https://example.com/a.rs). "
			.. "PR: **https://github.com/zeronsh/example/pull/1**. The [demo page](out/demo.html) and [the old one](/tmp/site/index.html), [the notes](~/notes.md).\n\nSee Cargo.toml\n\nversion 1.2"
		store.messages:push {
			id = "la1",
			role = "assistant",
			text = reply,
			model = "Opus",
			at = "Sep 8, 1:50 PM",
			copy = reply,
			blocks = { { id = "t", kind = "text", text = reply } },
		}
	end,
}
-- One of every transcript row kind, as src/chat.rs writes each, in a chat whose folder is /work/atlas.
local function kinds_messages(): { any }
	local reply = "The parser is [parse.rs](src/parse.rs:12) and the host [main.rs](/work/atlas/src/main.rs#L40), not [this one](/etc/hosts.conf) nor [the docs](https://example.com/a.rs).\n\n"
		.. "[chat.rs](src/chat.rs:7)\n\nCargo.toml\n\nversion 1.2"
	local function tool(id: string, kind: string, verb: string, target: string?, extra: { [string]: any }?): any
		local t: { [string]: any } = { id = id, kind = kind, verb = verb, target = target }
		for k, v in extra or {} do
			t[k] = v
		end
		return t
	end
	return {
		{ id = "ku1", role = "user", text = "Ask [Long chat](zeron-chat:s1) about [chat.rs](zeron-file:src/chat.rs)", at = "Sep 8, 1:50 PM", copy = "Ask Long chat", attachments = { { kind = "file", name = "Pasted text 2.txt", path = "/tmp/pasted/x.txt" } } },
		{
			id = "ka1",
			role = "assistant",
			text = reply,
			model = "Opus",
			at = "Sep 8, 1:51 PM",
			copy = reply,
			blocks = {
				{
					id = "g:k1",
					kind = "tools",
					summary = "Read 1 file · called 4 tools",
					tools = {
						tool("k1", "read", "Read", "parse.rs", { path = "src/parse.rs", output = "fn parse_all() {}" }),
						tool("k2", "mcp", "Used", "zeron.device_screenshot", { pictures = { { path = "assets/composer/shell.png", name = "shell.png" }, { path = "assets/composer/transcript.png", name = "transcript.png" } } }),
						tool("k3", "wait", "Waited for agents"),
						tool("k4", "skill", "Used", "zgx-port", { path = "/work/atlas/skills/zgx-port/SKILL.md" }),
						tool("k5", "todo", "Updated the plan", "1/3 done", { call = "[x] a\n[ ] b\n[ ] c" }),
						tool("k6", "edit", "Patched", "workspace"),
					},
				},
				{ id = "t1", kind = "text", text = reply },
				{ id = "q1", kind = "line", line = "input", outcome = "answered", text = "Scope → Branch · Reviewer → Codex", answers = { { label = "Scope", answer = "Branch", skipped = false }, { label = "Reviewer", answer = "Codex", skipped = false } } },
				{ id = "q2", kind = "line", line = "input", outcome = "answered", text = "Plan → Skipped", answers = { { label = "Plan", answer = "Skipped", skipped = true } } },
				{ id = "q3", kind = "line", line = "input", outcome = "pending", title = "Deploy" },
				{ id = "x1", kind = "line", line = "secret", request = "req-1", title = "Tailscale auth key", reason = "Create one at https://login.tailscale.com/admin/settings/keys.", status = "pending" },
				{ id = "x2", kind = "line", line = "secret", request = "req-0", title = "Old key", reason = "", status = "saved" },
				{ id = "e1", kind = "line", line = "error", text = "Codex exited with status 101: thread 'main' panicked at src/lib.rs:4" },
				{ id = "e2", kind = "line", line = "error", text = "Claude Code is not logged in. Please run /login.", problem = "signed_out" },
			},
		},
		{ id = "ks1", role = "system", line = "claude_command", text = "Claude Code ran /cost", card = { command = "/cost", text = "Total cost: 1.2M tokens\nTotal duration: 4m", pending = false } },
		{ id = "ks2", role = "system", line = "claude_command", text = "Claude Code ran /doctor", card = { command = "/doctor", text = "", pending = true, started = os.time() * 1000, stale_ms = 120000 } },
		{ id = "ks3", role = "system", line = "claude_command", text = "Claude Code ran /status", card = { command = "/status", text = "", pending = false, terminal = "status", action = "Open Status" } },
		{ id = "ks6", role = "system", line = "claude_command", text = "Claude Code /model", card = { command = "/model", text = "", pending = false, model = "opus", models = { { id = "sonnet", label = "Sonnet" }, { id = "opus", label = "Opus" }, { id = "haiku", label = "Haiku" } } } },
		{ id = "ks4", role = "system", line = "claude_config", text = "Claude Code settings · Theme → dark, Verbose → on" },
		{ id = "ks5", role = "system", line = "divider", text = "Branch switched to feat/kinds" },
	}
end
ui.command {
	id = "kinds_turn",
	title = "One of every row kind",
	run = function()
		local s = table.clone(store.session:peek() or {})
		s.cwd = "/work/atlas"
		store.session:set(s)
		for _, m in kinds_messages() do
			store.messages:push(m)
		end
	end,
}
-- Forty turns for the reading place, each changed above the view by the commands after it.
ui.command {
	id = "kinds_long",
	title = "Forty turns, a question waiting early on",
	run = function()
		local list = {}
		for i = 1, 40 do
			table.insert(list, { id = `lu{i}`, role = "user", text = `Prompt {i} asks a thing.`, at = "Sep 8, 1:50 PM", copy = `Prompt {i}` })
			local blocks: { any } = { { id = "t", kind = "text", text = `Reply {i} says a line of words.` } }
			if i == 5 then
				table.insert(blocks, { id = "q", kind = "line", line = "input", outcome = "pending", title = "Pick" })
			end
			table.insert(list, { id = `la{i}`, role = "assistant", text = `Reply {i} says a line of words.`, model = "Opus", at = "Sep 8, 1:51 PM", copy = "x", blocks = blocks })
		end
		store.messages:set(list)
	end,
}
-- A steer as the engine writes it: the reply so far settles, its prompt lands, the reply goes on in a new entry.
ui.command {
	id = "kinds_steer",
	title = "A steer lands mid-turn",
	run = function()
		local n = store.messages:len()
		store.messages:set_key({ n, "streaming" }, false)
		store.messages:set_key({ n, "text" }, "First half of the answer, before the steer.")
		store.messages:push { id = "steer", role = "user", text = "Also check the tests while you're at it.", at = "Sep 8, 5:01 PM", copy = "Also check" }
		store.messages:push { id = "live2", role = "assistant", text = "", model = "Opus", streaming = true, started = ui.now() / 1000, tools = {} }
		store.draft:set { id = "live2", text = "Going on with the tests" }
	end,
}
-- (Which reply: `kinds_at`, the nth.)
local kinds_at = ui.state("kinds_at", 3)
ui.command {
	id = "kinds_grow_above",
	title = "A reply grows",
	run = function()
		local long = string.rep("A paragraph that grew in while the reader was further down.\n\n", 12)
		store.messages:set_key({ kinds_at:peek() * 2, "blocks" }, { { id = "t", kind = "text", text = long } })
	end,
}
ui.command {
	id = "kinds_image_above",
	title = "A reply above shows a picture still coming",
	run = function()
		local s = table.clone(store.session:peek() or {})
		s.cwd = "/work/atlas"
		store.session:set(s)
		local n = kinds_at:peek()
		store.messages:set_key({ n * 2, "blocks" }, { { id = "t", kind = "text", text = `Reply {n} says a line of words.\n\n![late](/work/atlas/late.png)` } })
	end,
}
ui.command {
	id = "kinds_image_lands",
	title = "The picture above is read",
	run = function()
		local all = image_waits
		image_waits = {}
		for _, ok in all do
			ok({ src = "assets/pictures/wide.png" })
		end
	end,
}
-- A tool group in the reply above the view, folded; `kinds_fold_above` opens and closes it.
ui.command {
	id = "kinds_tools_above",
	title = "A reply above has its tools",
	run = function()
		local n = kinds_at:peek()
		local tools = {}
		for i = 1, 6 do
			table.insert(tools, { id = `kt{i}`, kind = "read", verb = "Read", target = `file{i}.rs`, output = "fn x() {}" })
		end
		store.messages:set_key({ n * 2, "blocks" }, {
			{ id = "t", kind = "text", text = `Reply {n} says a line of words.` },
			{ id = "g", kind = "tools", summary = "Read 6 files", tools = tools },
		})
	end,
}
-- A read of a file outside the chat's folder, and links to names with no `.`, in and out of it.
ui.command {
	id = "kinds_outside",
	title = "Files the panel can't open",
	run = function()
		local text = "Edit [Makefile](file:///work/atlas/Makefile:3) and not [LICENSE](file:///etc/LICENSE)."
		store.messages:push {
			id = "ko1",
			role = "assistant",
			text = text,
			model = "Opus",
			at = "Sep 8, 1:52 PM",
			copy = text,
			blocks = {
				{ id = "g", kind = "tools", summary = "Read 2 files · outside", tools = {
					{ id = "ko-r", kind = "read", verb = "Read", target = "hosts.conf", path = "/etc/hosts.conf", output = "127.0.0.1 localhost" },
					{ id = "ko-s", kind = "skill", verb = "Used", target = "review", path = "/home/me/.claude/skills/review/SKILL.md" },
				} },
				{ id = "t", kind = "text", text = text },
			},
		}
	end,
}
-- A chat on a Windows device: its tools name files by drive paths, in its folder and out of it.
ui.command {
	id = "kinds_windows",
	title = "A chat on a Windows device",
	run = function()
		local s = table.clone(store.session:peek() or {})
		s.cwd = "C:\\Users\\reina\\atlas"
		store.session:set(s)
		store.messages:push {
			id = "kw1",
			role = "assistant",
			text = "Done.",
			model = "Opus",
			at = "Sep 8, 1:52 PM",
			copy = "Done.",
			blocks = {
				{ id = "g", kind = "tools", summary = "Edited a file · Windows", tools = {
					{ id = "kw-e", kind = "edit", verb = "Edited", target = "lib.rs", path = "C:\\Users\\reina\\atlas\\src\\lib.rs" },
					{ id = "kw-r", kind = "read", verb = "Read", target = "notes.md", path = "C:\\Users\\reina\\Desktop\\notes.md", output = "a note" },
					{ id = "kw-m", kind = "read", verb = "Read", target = "main.py", path = "tools\\main.py", output = "print()" },
				} },
				{ id = "t", kind = "text", text = "Done." },
			},
		}
	end,
}
-- The secret card on a host without `chat.answer_secret`, or one whose chat is gone (no answer comes back).
ui.command {
	id = "kinds_old_host",
	title = "A host without the secret action",
	run = function()
		store.answer_secret = function(id: string, request: string, secret: string?): any
			return ui.call("chat.answer_secret", { id = id, request = request, secret = secret })
		end
	end,
}
ui.command {
	id = "kinds_no_answer",
	title = "The secret's answer goes nowhere",
	run = function()
		store.answer_secret = function(): any
			return nil
		end
	end,
}
-- The pending secret settled elsewhere (timed out), or asking again; and the chat's rows made again as they're scrolled back.
ui.command {
	id = "kinds_secret_timed_out",
	title = "The secret request times out, or asks again",
	run = function()
		for i, m in store.messages:peek() do
			for j, b in m.blocks or {} do
				if b.request == "req-1" then
					store.messages:set_key({ i, "blocks", j, "status" }, if b.status == "pending" then "timedout" else "pending")
				end
			end
		end
	end,
}
local kinds_kept: { any }? = nil
ui.command {
	id = "kinds_rows_away",
	title = "The rows leave",
	run = function()
		kinds_kept = store.messages:peek()
		store.messages:set({})
	end,
}
ui.command {
	id = "kinds_rows_back",
	title = "The rows come back",
	run = function()
		if kinds_kept then
			store.messages:set(kinds_kept)
		end
	end,
}
ui.command {
	id = "kinds_q3_secret",
	title = "A pending question turns out a secret",
	run = function()
		for n, m in store.messages:peek() do
			for i, b in m.blocks or {} do
				if b.id == "q3" then
					store.messages:set_key({ n, "blocks", i }, { id = "q3", kind = "line", line = "secret", request = "req-2", title = "Deploy key", reason = "", status = "pending" })
					return
				end
			end
		end
	end,
}
ui.command {
	id = "kinds_answer_above",
	title = "A reply's question is answered",
	run = function()
		local n = kinds_at:peek()
		store.messages:set_key({ n * 2, "blocks" }, {
			{ id = "t", kind = "text", text = `Reply {n} says a line of words.` },
			{ id = "q", kind = "line", line = "input", outcome = "answered", text = "", answers = { { label = "A", answer = "1" }, { label = "B", answer = "2" }, { label = "C", answer = "3" } } },
		})
	end,
}
-- A turn whose prompt and reply each start a paragraph with a file, a
-- chat, a skill and a command (chips), then a web link (a link), in a chat
-- whose folder is /work/atlas.
local function invoke(kind: string, name: string): string
	local json = `\{"kind":"{kind}","name":"{name}"\}`
	return "zeron-invoke:" .. (string.gsub(json, ".", function(c: string): string
		return string.format("%02x", string.byte(c))
	end))
end
ui.command {
	id = "chip_turn",
	title = "A turn with chips",
	run = function()
		local s = table.clone(store.session:peek() or {})
		s.cwd = "/work/atlas"
		s.harness = "claude-code"
		store.session:set(s)
		local skill, command = invoke("skill", "frontend-design"), invoke("command", "review")
		store.messages:push {
			id = "cu1",
			role = "user",
			text = `[AGENTS.md](zeron-file:AGENTS.md) first\n\n[Long chat](zeron-chat:s1) then\n\n[$frontend-design]({skill}) and\n\n[/review]({command}) last`,
			at = "Sep 8, 1:52 PM",
		}
		local reply = `[AGENTS.md](AGENTS.md) came through\n\n[Long chat](zeron-chat:s1) too\n\n[$frontend-design]({skill}) as well\n\n[the docs](https://example.com/) stay a link\n\n[the review skill](/Users/me/.agents/skills/code-review/SKILL.md) is one\n\n[that skill](/Users/me/.agents/skills/not-listed/SKILL.md) is not\n\n[hosts](/etc/hosts.conf) is outside`
		store.messages:push {
			id = "ca1",
			role = "assistant",
			text = reply,
			model = "Opus",
			at = "Sep 8, 1:52 PM",
			copy = reply,
			blocks = { { id = "t", kind = "text", text = reply } },
		}
	end,
}
ui.command {
	id = "attachment_turn",
	title = "A prompt naming what it carries",
	run = function()
		store.messages:push {
			id = "au1",
			role = "user",
			text = "Look at (attachment: zgx.png) not (attachment: gone.png)",
			attachments = { { kind = "image", name = "zgx.png", src = "assets/favicons/zgx.png" } },
			at = "Sep 8, 1:54 PM",
		}
		store.messages:push {
			id = "au2",
			role = "user",
			text = "Also Look at (attachment: zgx.png) here",
			at = "Sep 8, 1:55 PM",
		}
	end,
}
ui.command {
	id = "attach_odd",
	title = "Attach pictures and files with odd names",
	run = function()
		require("@app/screens/chat/shared").attach_files({
			{ name = "Screenshot 2026-11-07 at 1.10.14\u{202F}PM.png", path = "assets/favicons/zgx.png" },
			{ name = "notes (draft) [v2] \u{1F4DD}.md", path = "README.md" },
			{ name = "see (attachment: other).txt", path = "README.md" },
			{ name = string.rep("a-very-long-name-", 8) .. "end.txt", path = "README.md" },
			{ name = "same.txt", path = "README.md" },
			{ name = "same.txt", path = "README.md" },
		})
	end,
}
ui.command {
	id = "mention_turn",
	title = "A prompt mentioning what it carries, read back",
	run = function()
		store.messages:push {
			id = "mu1",
			role = "user",
			text = "Look at [Image 1](zeron-image:1) and [notes \\[v2\\].md](zeron-attachment:2)",
			attachments = {
				{ kind = "image", name = "92a7aa9f-Image_1.png", src = "assets/favicons/zgx.png" },
				{ kind = "file", name = "1b2c3d4e-notes__v2_.md" },
			},
			at = "Sep 8, 1:56 PM",
		}
	end,
}
local SCRIPT = table.concat({
	"echo '--- extension-ish in main'; git grep -n 'extension' -- '*.rs' | head -20",
	"echo '--- plugin dirs'; ls -d crates/*plugin* apps/*/plugins 2>/dev/null",
	"echo '--- branches'; git branch -a | grep -i plugin",
	"echo '--- PRs'; gh pr list --search plugin --state all --limit 10",
	"echo '--- issues'; gh issue list --search plugin --state all --limit 10",
}, "\n")
ui.command {
	id = "script_turn",
	title = "A live turn that ran a five-line command",
	run = function()
		local one = string.gsub(SCRIPT, "%s+", " ")
		store.messages:push {
			id = "st1",
			role = "assistant",
			text = "",
			model = "Opus",
			streaming = true,
			started = ui.now() / 1000,
			blocks = {
				{ id = "g:st", kind = "tools", summary = "Thought process · ran 1 command · called 1 tool", live = true, tools = {
					{ id = "st-x", kind = "exec", verb = "Ran", target = one, call = SCRIPT },
					{ id = "st-t", kind = "mcp", verb = "Used", target = "github.search_issues" },
					{ id = "st-r", kind = "thought", verb = "Thought" },
				} },
			},
		}
	end,
}
ui.command {
	id = "script_turn_raw",
	title = "A live turn whose command's line has its newlines",
	run = function()
		store.messages:push {
			id = "st2",
			role = "assistant",
			text = "",
			model = "Opus",
			streaming = true,
			started = ui.now() / 1000,
			blocks = {
				{ id = "g:st2", kind = "tools", summary = "Thought process · ran 1 command · called 1 tool", live = true, tools = {
					{ id = "st2-x", kind = "exec", verb = "Ran", target = SCRIPT },
					{ id = "st2-t", kind = "mcp", verb = "Used", target = "github.search_issues" },
					{ id = "st2-r", kind = "thought", verb = "Thought" },
				} },
			},
		}
	end,
}
ui.command {
	id = "find_open",
	title = "Find in the chat",
	run = function()
		require("@app/screens/chat/find").open()
	end,
}
ui.command {
	id = "thinking_turn",
	title = "A live turn, thinking",
	run = function()
		store.messages:push {
			id = "th1",
			role = "assistant",
			text = "",
			model = "Opus",
			streaming = true,
			started = ui.now() / 1000,
			blocks = {
				{ id = "g:th", kind = "tools", summary = "Thought process", live = true, tools = {
					{ id = "th-r", kind = "thought", verb = "Thought process", call = "Weighing the parser first.", prose = true, live = true },
				} },
			},
		}
	end,
}
ui.command {
	id = "thought_grows",
	title = "The thought grows past the fold",
	run = function()
		local n = store.messages:len()
		store.messages:set_key(
			{ n, "blocks", 1, "tools", 1, "call" },
			"Weighing the parser first.\n\n**The parser**\n\nIt reads the whole file on every keystroke, and the file is the transcript, so the cost grows with the chat. A cursor into the last block would read only what changed, which is what the host already keeps.\n\n**The host**\n\nIt sends each block whole as it grows, so the parser's input is the bottleneck twice over. The last line is the freshest thought."
		)
	end,
}
ui.command {
	id = "turn_searches",
	title = "The turn goes on to a search",
	run = function()
		store.messages:set_key({ store.messages:len(), "blocks", 1, "tools", 1 }, { id = "th-s", kind = "search", verb = "Searched", pending = true })
	end,
}
ui.command {
	id = "turn_writes",
	title = "The turn goes on to its reply",
	run = function()
		store.messages:set_key({ store.messages:len(), "blocks", 2 }, { id = "th-t", kind = "text", text = "Done." })
	end,
}
ui.command {
	id = "thought_streams",
	title = "More of the thought arrives",
	run = function()
		store.draft:set { id = "th1", text = "", thought = "th-r", thought_text = "Weighing the parser first. Then the host." }
	end,
}
ui.command {
	id = "thought_written",
	title = "The thought is written",
	run = function()
		local n = store.messages:len()
		store.messages:set_key({ n, "blocks", 1, "tools", 1, "call" }, "Weighing the parser first. Then the host.")
		store.messages:set_key({ n, "blocks", 1, "tools", 1, "live" }, false)
		store.messages:set_key({ n, "blocks", 1, "live" }, false)
		store.draft:set { id = "", text = "" }
	end,
}
ui.command {
	id = "thought_settles",
	title = "The thought settles",
	run = function()
		local n = store.messages:len()
		store.messages:set_key({ n, "blocks", 1, "tools", 1, "live" }, false)
		store.messages:set_key({ n, "blocks", 1, "live" }, false)
	end,
}
ui.command {
	id = "bare_reply_text",
	title = "Its text arrives",
	run = function()
		local n = store.messages:len()
		store.messages:set_key({ n, "blocks" }, { { id = "t", kind = "text", text = "The moon knocked. I opened the window. It came home." } })
		store.messages:set_key({ n, "text" }, "The moon knocked. I opened the window. It came home.")
	end,
}
ui.command {
	id = "bare_reply_done",
	title = "It is done",
	run = function()
		local n = store.messages:len()
		store.messages:set_key({ n, "streaming" }, false)
		store.messages:set_key({ n, "at" }, "Sep 8, 2:00 PM")
		store.messages:set_key({ n, "copy" }, "The moon knocked. I opened the window. It came home.")
	end,
}
ui.command {
	id = "mention_s9",
	title = "Mention s9",
	run = function()
		require("@app/screens/chat/shared").mention_chat("s9")
	end,
}
ui.command {
	id = "mention_s2",
	title = "Mention s2",
	run = function()
		require("@app/screens/chat/shared").mention_chat("s2")
	end,
}
ui.command {
	id = "mention_s1",
	title = "Mention s1",
	run = function()
		require("@app/screens/chat/shared").mention_chat("s1")
	end,
}
for _, id in { "s1", "s2", "s3", "s4", "s5", "s6", "s7", "s8", "s9" } do
	ui.command {
		id = `go_{id}`,
		title = `Open {id}`,
		run = function()
			route.open_session(id)
		end,
	}
end
do
	local function turn(n: number, prompt: string, reply: string): { any }
		local at = `Nov 14, 10:0{2 * n} AM`
		return {
			{ id = `bu{n}`, role = "user", text = prompt, at = at, copy = prompt },
			{ id = `ba{n}`, role = "assistant", text = reply, model = "Opus", at = at, copy = reply, worked = 1 + 3 * n, blocks = { { id = `bt{n}`, kind = "text", text = reply } } },
		}
	end
	local three = {}
	for _, t in {
		turn(1, "Write the checkout page copy. Keep it short.", "Here is a short version:\n\n**Review your order**, then pay. Free returns for 30 days."),
		turn(2, "Make it friendlier and mention free shipping.", "Friendlier, with shipping:\n\n**Almost there!** Free shipping on every order, and 30 days to change your mind."),
		turn(3, "Now a version for the mobile banner.", "Banner, under 40 characters:\n\n**Free shipping. Easy returns.**"),
	} do
		table.move(t, 1, #t, #three + 1, three)
	end
	META.b1 = { title = "Checkout page copy", project = "atlas", model = "opus", effort = "high", access = "full", plan = false, harness = "claude-code" }
	TRANSCRIPTS.b1 = table.clone(three)
	seed()
	ui.command { id = "go_b1", title = "Open b1", run = function()
		route.open_session("b1")
	end }
	ui.command { id = "reset_b1", title = "b1 as it began", run = function()
		TRANSCRIPTS.b1 = table.clone(three)
		if opened == "b1" then
			store.messages:set(TRANSCRIPTS.b1)
		end
	end }
	local NO_BRANCHING = ui.state("fixture_no_branching", false)
	local BRANCH_FAILS = ui.state("fixture_branch_fails", nil :: string?)
	ui.command { id = "no_branching", title = "The agent can't fork or rewind", run = function()
		NO_BRANCHING:set(true)
	end }
	ui.command { id = "branch_fails", title = "The engine refuses the next fork, rewind or edit", run = function()
		BRANCH_FAILS:set("No checkpoint for this reply: it was recorded before Claude Code checkpoints were tracked.")
	end }
	local function refused(): any?
		local why = BRANCH_FAILS:peek()
		if not why then
			return nil
		end
		BRANCH_FAILS:set(nil)
		return { after = function(_self: any, _ok: any, bad: (any) -> ())
			bad({ message = why })
		end }
	end
	local function upto(list: { any }, id: string, through: boolean): { any }
		local out = {}
		for _, m in list do
			if m.id == id and not through then
				break
			end
			table.insert(out, m)
			if m.id == id then
				break
			end
		end
		return out
	end
	sessions_stub.branching = function(harness: string, _device: string?): any
		note(`branching:{harness}`)
		return settled(not NO_BRANCHING:peek())
	end
	sessions_stub.fork_from = function(source: string, entry: string, id: string?): any
		note(`fork_from:{source}:{entry}`)
		local no = refused()
		if no then
			return no
		end
		local new = id or "fork1"
		local copy = upto(TRANSCRIPTS[source] or {}, entry, true)
		table.insert(copy, { id = "fork-seam", role = "system", line = "fork", text = "", title = META[source].title })
		META[new] = table.clone(META[source])
		META[new].title = `Fork: {META[source].title}`
		TRANSCRIPTS[new] = copy
		seed()
		return settled(new)
	end
	sessions_stub.rewind = function(chat_id: string, entry: string): any
		note(`rewind:{chat_id}:{entry}`)
		local no = refused()
		if no then
			return no
		end
		local prompt = ""
		for _, m in TRANSCRIPTS[chat_id] or {} do
			if m.id == entry then
				prompt = m.text
			end
		end
		TRANSCRIPTS[chat_id] = upto(TRANSCRIPTS[chat_id] or {}, entry, false)
		if opened == chat_id then
			store.messages:set(TRANSCRIPTS[chat_id])
		end
		return settled({ prompt = prompt, removed = 1 })
	end
	stub.rewind_send = function(req: any): any
		note(`rewind_send:{req.session}:{req.entry}:{req.text}:{req.message_id ~= nil}`)
		if req.model or req.effort then
			note(`rewind_pick:{req.model}:{req.effort}:{req.note ~= nil}`)
		end
		local was = TRANSCRIPTS[req.session] or {}
		local kept = upto(was, req.entry, false)
		table.insert(kept, { id = req.entry, role = "user", text = req.text, attachments = {}, waiting = "sending" })
		if opened == req.session then
			store.messages:set(kept)
		end
		local why = BRANCH_FAILS:peek()
		if why then
			BRANCH_FAILS:set(nil)
			return { after = function(_self: any, _ok: any, bad: (any) -> ())
				ui.after(50, function()
					if opened == req.session then
						store.messages:set(was)
					end
					bad({ message = why })
				end)
			end }
		end
		TRANSCRIPTS[req.session] = kept
		return settled(req.message_id)
	end
end
-- A new chat with no project asked of it (⌘N, the sidebar's New chat).
ui.command {
	id = "go_new",
	title = "New chat",
	run = function()
		route.new_chat()
	end,
}
ui.command {
	id = "go_new_by_hand",
	title = "New chat, by hand",
	run = function()
		route.new_chat("atlas")
	end,
}
ui.command {
	id = "go_home",
	title = "A new chat",
	run = function()
		route.new_chat("atlas")
	end,
}
ui.command {
	id = "open_first_draft",
	title = "The first new chat's draft",
	run = function()
		route.open_draft("")
	end,
}

ui.command {
	id = "catalog_grows",
	title = "Another agent arrives",
	run = function()
		local c = store.catalog:peek()
		local harnesses: { any } = table.clone(c.harnesses)
		local models: { any } = table.clone(c.models)
		table.insert(harnesses, { id = "codex", label = "Codex", mark = "openai" })
		table.insert(models, { value = "gpt", label = "GPT-5.5", harness = "codex", efforts = EFFORT, effort = "medium" })
		store.catalog:set { state = "ready", harnesses = harnesses, models = models }
	end,
}
ui.command {
	id = "catalog_registry",
	title = "Factory Droid arrives",
	run = function()
		local c = store.catalog:peek()
		local harnesses: { any } = table.clone(c.harnesses)
		local models: { any } = table.clone(c.models)
		table.insert(harnesses, { id = "acp.factory-droid", label = "Factory Droid", mark = "acp.factory-droid" })
		table.insert(models, { value = "droid", label = "Droid Auto", harness = "acp.factory-droid", efforts = EFFORT, effort = "medium" })
		store.catalog:set { state = "ready", harnesses = harnesses, models = models }
	end,
}
-- The engine naming models new for the first time (src/chat.rs `announce`):
-- one, then two.
ui.command {
	id = "catalog_announces",
	title = "New models arrive",
	run = function()
		local c: any = table.clone(store.catalog:peek())
		local announced: { any } = table.clone(c.announced or {})
		local seq = #announced + 1
		table.insert(announced, { seq = seq, agent = "Codex", models = if seq == 1 then { "GPT-6 Sol" } else { "GPT-6 Sol mini", "GPT-6 Luna" } })
		c.announced = announced
		store.catalog:set(c)
	end,
}
ui.command {
	id = "catalog_empty",
	title = "No agents",
	run = function()
		store.catalog:set { state = "ready", harnesses = {}, models = {} }
	end,
}
ui.command {
	id = "catalog_of_box",
	title = "The box's catalog comes",
	run = function()
		local c = table.clone(store.catalog:peek()) :: any
		c.device = "box"
		store.catalog:set(c)
	end,
}
ui.command {
	id = "catalog_box_looking",
	title = "The box doesn't answer",
	run = function()
		store.catalog:set { state = "looking", complete = false, device = "box", harnesses = {}, models = {} }
	end,
}
ui.command {
	id = "catalog_box_settled",
	title = "The box's look settles unanswered",
	run = function()
		store.catalog:set { state = "ready", complete = true, device = "box", harnesses = {}, models = {} }
	end,
}
ui.command {
	id = "session_names_no_model",
	title = "The open session names no model",
	run = function()
		local s = store.session:peek()
		if s and s.id then
			local next = table.clone(META[s.id] or {}) :: any
			next.id = s.id
			next.state = "ready"
			next.harness = "claude-code"
			next.model = nil
			next.effort = nil
			next.model_label = "Its own model"
			META[s.id] = next
			store.session:set(next)
		end
	end,
}
ui.command {
	id = "catalog_complete_without_opus",
	title = "The catalog is complete, without Opus",
	run = function()
		local c = store.catalog:peek()
		local models: { any } = {}
		for _, m in c.models do
			if m.value ~= "opus" then
				table.insert(models, m)
			end
		end
		store.catalog:set({ state = "ready", complete = true, harnesses = c.harnesses, models = models } :: any)
	end,
}
ui.command {
	id = "catalog_marks_fusion_default",
	title = "The catalog marks Fusion its agent's default",
	run = function()
		local c = store.catalog:peek()
		local models: { any } = {}
		for _, m in c.models do
			local row = table.clone(m) :: any
			row.default = if m.value == "fusion" then true else nil
			table.insert(models, row)
		end
		store.catalog:set({ state = "ready", complete = (c :: any).complete, harnesses = c.harnesses, models = models } :: any)
	end,
}
ui.command {
	id = "catalog_complete_without_opus_marks_fusion",
	title = "The catalog is complete, without Opus, Fusion its default",
	run = function()
		local c = store.catalog:peek()
		local models: { any } = {}
		for _, m in c.models do
			if m.value ~= "opus" then
				local row = table.clone(m) :: any
				row.default = if m.value == "fusion" then true else nil
				table.insert(models, row)
			end
		end
		store.catalog:set({ state = "ready", complete = true, harnesses = c.harnesses, models = models } :: any)
	end,
}
ui.command {
	id = "session_model_elsewhere",
	title = "The open session runs a model the catalog doesn't list",
	run = function()
		local s = store.session:peek()
		if s and s.id then
			publish(s.id, { model = "pi/kimi-k3", model_label = "Kimi K3" })
		end
	end,
}

ui.command {
	id = "insert_words",
	title = "Insert words into the composer",
	run = function()
		store.insert("src/chat.rs")
	end,
}

local remade = ui.state("remade", 0)
ui.command {
	id = "remake_session",
	title = "Make the session page again",
	run = function()
		remade:add(1)
	end,
}

-- Agent profiles (src/agent_profiles.rs), as the host answers
-- (profiles_stub.luau): s2 on Planner after `s2_on_planner`.
require("./profiles_stub").install {
	note = note,
	meta = META,
	publish = publish,
	store = stub,
	settled = settled,
}

-- Compaction (tests/chat_compaction): the rows a test sets pushed as the
-- host publishes them, and how many of the dividers' clocks tick.
local test_rows = ui.state("test_rows", {} :: { any })
local test_row_drop = ui.state("test_row_drop", "")
local test_clocks = ui.state("test_clocks", -1)
ui.command {
	id = "push_rows",
	title = "Push the test's rows",
	run = function()
		for _, m in test_rows:peek() do
			store.messages:push(m)
		end
	end,
}
ui.command {
	id = "push_rows_above",
	title = "Push the test's rows above the last one",
	run = function()
		local all = {}
		for i = 1, store.messages:len() do
			table.insert(all, store.messages:at(i))
		end
		for _, m in test_rows:peek() do
			table.insert(all, #all, m)
		end
		store.messages:set(all)
	end,
}
ui.command {
	id = "put_rows",
	title = "Publish the test's rows over those with their ids",
	run = function()
		local all = {}
		for i = 1, store.messages:len() do
			table.insert(all, store.messages:at(i))
		end
		for _, m in test_rows:peek() do
			local at = #all + 1
			for i, x in all do
				if x.id == m.id then
					at = i
				end
			end
			all[at] = m
		end
		store.messages:set(all)
	end,
}
ui.command {
	id = "drop_row",
	title = "Drop a row of the transcript",
	run = function()
		local id = test_row_drop:peek()
		local kept = {}
		for i = 1, store.messages:len() do
			local m = store.messages:at(i)
			if m and m.id ~= id then
				table.insert(kept, m)
			end
		end
		store.messages:set(kept)
	end,
}
ui.command {
	id = "compaction_clocks",
	title = "How many compaction clocks tick",
	run = function()
		local c = require("@ds/compaction")
		test_clocks:set(c.clocks)
	end,
}

-- The shell, as small as can hold the page: the route's page, and the
-- composer over it.
local test_fan = ui.state("test_fan", false)
local test_thread_row = ui.state("test_thread_row", false)
local thread_row_tasks = ui.state("test_thread_row_tasks", {} :: { any })
-- Agent pages (ds/html_card) without a host: a view is a box that hears what a test posts (`page_post`).
do
	local html_api = require("@ds/html_api") :: any
	local heard: { [string]: (any, string, boolean) -> () } = {}
	local navigators: { [string]: (any) -> () } = {}
	local runs = ui.state("page_runs", {} :: { string })
	local loaded = ui.state("page_loaded", {} :: { string })
	local early = ui.state("page_early_script", false)
	-- (Each page's `decide_navigation`, as zgx's web view asks it before a navigation starts.)
	local deciders: { [string]: (any) -> boolean } = {}
	local boots = ui.state("page_boots", {} :: { string })
	local chains = ui.state("page_chains", {} :: { string })
	html_api.web = function(id: string, boot: string?): any
		local list = table.clone(boots:peek())
		table.insert(list, `{id}|{boot or ""}`)
		boots:set(list)
		return {
			id = id,
			decide_navigation = function(_self: any, decide: (any) -> boolean)
				deciders[id] = decide
			end,
			scroll_chain = function(_self: any, c: any)
				local ways = {}
				for _, way in { "up", "down", "left", "right" } do
					if c and c[way] then
						table.insert(ways, way)
					end
				end
				local list = table.clone(chains:peek())
				table.insert(list, `{id}|{table.concat(ways, ",")}`)
				chains:set(list)
			end,
		}
	end
	local real_load = html_api.load
	html_api.load = function(web: any, html: string, ...)
		real_load({
			html = function(_self: any, h: string, base: string?)
				local list = table.clone(loaded:peek())
				table.insert(list, `{web.id}|{base or "about:blank"}|{h}`)
				loaded:set(list)
			end,
		}, html, ...)
	end
	html_api.run = function(web: any, js: string)
		local list = table.clone(runs:peek())
		table.insert(list, `{web.id}|{js}`)
		runs:set(list)
	end
	html_api.close = function(_web: any) end
	html_api.forget = function(_args: any) end
	html_api.page = function(args: any, done: (any, string?) -> ())
		if string.find(args.path or "", "gone", 1, true) then
			done(nil, "not found")
			return
		end
		done({ html = `<p>{args.path}</p>`, nonce = `n:{args.path}`, picks = if early:peek() then nil else `p:{args.path}`, boot = `boot:{args.path}`, base = "https://page.zeron.invalid/" }, nil)
	end
	html_api.view = function(props: any): Node
		if props.id then
			heard[props.id] = props.on_message
			navigators[props.id] = props.on_navigate
		end
		return ui.column { id = props.id, label = props.label, w_full = true, h = props.h, min_h = props.min_h, grow = props.grow }
	end
	html_api.retheme = function(_args: any): string
		return "retheme()"
	end
	-- (zeron_proto html_render `frame_height`, `overflows`.)
	html_api.frame = function(agent: number, content: number?): any
		local a = math.clamp(math.floor(agent + 0.5), 80, 2000)
		local over = content ~= nil and content > a + 64
		local h = if content ~= nil and not over then content else a
		h = math.clamp(math.floor(h + 0.5), 80, 2000)
		return { height = h, agent = a, overflows = over, scrolls = content ~= nil and content > h + 1 }
	end
	html_api.live = function(url: string): any
		local server = string.match(url, "^https?://([^/?#]+)")
		if not server or not (string.find(server, "^localhost") or string.find(server, "^127%.0%.0%.1")) then
			return nil
		end
		local rest = string.match(url, "^https?://([^?#]*)") or server
		return { label = (string.gsub(rest, "/+$", "")), server = server, url = url }
	end
	local reach_up = ui.state("page_reach_up", true)
	html_api.reach = function(_url: string, done: (boolean) -> ())
		note("reach")
		done(reach_up:peek())
	end
	html_api.source = function(args: any): string
		return `<p>{args.path}</p>`
	end
	html_api.save = function(args: any, done: (boolean) -> ())
		note(`save:{args.path}:{args.to}`)
		done(true)
	end
	html_api.file_name = function(title: string): string
		return `{title}.html`
	end
	html_api.picks = function(state: any): string
		return ui.json.encode(state)
	end
	html_api.open_url = function(url: string)
		note(`open_url:{url}`)
	end
	local page_nav = ui.state("page_nav", nil :: any)
	ui.command {
		id = "page_navigate",
		title = "A page navigates",
		run = function()
			local n = page_nav:peek()
			local f = n and navigators[n.id]
			if f then
				f({ kind = n.kind, url = n.url })
			end
		end,
	}
	-- `{ web = <web id>, url, kind, main_frame? }`: asked of the page's decider; its answer in `page_decided`.
	local page_ask = ui.state("page_ask", nil :: any)
	local page_decided = ui.state("page_decided", nil :: any)
	ui.command {
		id = "page_decide",
		title = "A page is about to navigate",
		run = function()
			local a = page_ask:peek()
			local f = if a then deciders[a.web] else nil
			page_decided:set(if f then f({ url = a.url, kind = a.kind, main_frame = a.main_frame ~= false, source_url = "about:blank" }) else "none")
		end,
	}
	-- `{ id = <view id>, value, main? }`.
	local page_message = ui.state("page_message", nil :: any)
	ui.command {
		id = "page_post",
		title = "A page posts a message",
		run = function()
			local m = page_message:peek()
			local f = m and heard[m.id]
			if f then
				f(m.value, "https://zeron.page", m.main ~= false)
			end
		end,
	}
	local function page_reply(id: string, blocks: { any }): any
		return { id = id, role = "assistant", text = "", model = "Opus", at = "Sep 8, 1:43 PM", copy = "", blocks = blocks }
	end
	local function seed(list: { any })
		TRANSCRIPTS.s2 = list
		store.messages:set(list)
		publish("s2", { cwd = "/tmp/atlas" })
	end
	ui.command {
		id = "pages_seed",
		title = "s2 shows agent pages",
		run = function()
			seed {
				{ id = "x2", role = "user", text = "And pictures?" },
				page_reply("p2", {
					{ id = "tc2-html", kind = "html", path = "/u/html/s2/pictures.html", title = "Ảnh", height = 120 },
					{ id = "tc3-html", kind = "html", path = "/u/html/s2/gone.html", title = "Gone", height = 100 },
				}),
				{ id = "x1", role = "user", text = "Design the frame" },
				page_reply("p1", {
					{ id = "tc1-html", kind = "html", path = "/u/html/s2/frame.html", title = "Khung app", height = 600 },
					{ id = "t", kind = "text", text = "Ba chỗ cần chọn." },
				}),
			}
		end,
	}
	ui.command {
		id = "pages_seed_rounds",
		title = "s2 shows a page of options, then a newer one",
		run = function()
			seed {
				{ id = "x5", role = "user", text = "Gom trang" },
				page_reply("r1", {
					{ id = "tc5-html", kind = "html", path = "/u/html/s2/round1.html", title = "Gom trang vòng 1", height = 300 },
				}),
				{ id = "x6", role = "user", text = "discuss it again" },
				page_reply("r2", {
					{ id = "tc6-html", kind = "html", path = "/u/html/s2/round2.html", title = "Vòng 2", height = 300 },
				}),
			}
		end,
	}
	-- (As the engine writes it: a system entry, the page's thread on its block.)
	ui.command {
		id = "pages_seed_shared",
		title = "s2 shows a page of thread s1 beside its own",
		run = function()
			seed {
				{ id = "x7", role = "user", text = "Hand the quota part to a thread" },
				page_reply("p1", {
					{ id = "tc1-html", kind = "html", path = "/u/html/s2/frame.html", title = "Khung app", height = 200 },
				}),
				{
					id = "page-s1-t9",
					role = "system",
					line = "page",
					text = "Quota showed a page: Round 1",
					blocks = {
						{ id = "t9-html", kind = "html", path = "/u/html/s2/round1.html", title = "Round 1 (Quota)", height = 200, from = { chat = "s1", message = "m9", part = "t9", title = "Round 1", name = "Quota", sent = {} } },
					},
				},
			}
		end,
	}
	ui.command {
		id = "pages_fork",
		title = "s1 becomes a copy of s2, its pages with it",
		run = function()
			TRANSCRIPTS.s1 = TRANSCRIPTS.s2
		end,
	}
	-- That thread's word on what its page was sent (`from.sent`): option `page_sent` of group A, or nothing.
	local page_sent = ui.state("page_sent", "")
	ui.command {
		id = "page_sent",
		title = "s1 says what its page in s2 was sent",
		run = function()
			local list = {}
			for _, m in TRANSCRIPTS.s2 or {} do
				local copy = table.clone(m)
				local first = if m.blocks then m.blocks[1] else nil
				if first and first.from then
					local block, from = table.clone(first), table.clone(first.from)
					from.sent = if page_sent:peek() ~= "" then { { group = "A", code = page_sent:peek(), label = `Option {page_sent:peek()}` } } else {}
					block.from = from
					copy.blocks = { block }
				end
				table.insert(list, copy)
			end
			TRANSCRIPTS.s2 = list
			store.messages:set(list)
		end,
	}
	-- The engine's stamp (`close_html_pages`): every page of `page_close_title` in s2 closed.
	local page_close_title = ui.state("page_close_title", "")
	ui.command {
		id = "page_close",
		title = "The agent closes a page of s2",
		run = function()
			local list = {}
			for _, m in TRANSCRIPTS.s2 or {} do
				local blocks = {}
				for _, b in m.blocks or {} do
					if b.kind == "html" and b.title == page_close_title:peek() then
						b = table.clone(b)
						b.closed = true
					end
					table.insert(blocks, b)
				end
				local copy = table.clone(m)
				copy.blocks = if m.blocks then blocks else nil
				table.insert(list, copy)
			end
			TRANSCRIPTS.s2 = list
			store.messages:set(list)
		end,
	}
	stub.close_page = function(id: string, title: string)
		note(`close_page:{id}:{title}`)
	end
	ui.command {
		id = "pages_seed_live",
		title = "s2 shows a dev server's page and names .html files",
		run = function()
			seed {
				{ id = "x3", role = "user", text = "Run it" },
				page_reply("p3", {
					{ id = "tc4-html", kind = "html", url = "http://localhost:5391/app/?x=1", title = "Tray", height = 300 },
					{ id = "t", kind = "text", text = "Made [demo](out/demo.html) and `out/other.html`." },
				}),
			}
		end,
	}
	-- chat.rs `page_picks`: only trailing blocks in exactly the sent form are chips.
	local function block_of(par: string): (string?, { any })
		local lines = string.split(par, "\n")
		local card = string.match(lines[1] or "", '^Đã chọn trong "(.+)":$')
		local chips, missing = {}, false
		if not card then
			return nil, chips
		end
		for i = 2, #lines do
			local line = lines[i]
			local free = string.match(line, "^%- (.+)$")
			local g, code, label = string.match(line, "^(%S+) = (%S+) %((.*)%)$")
			if missing then
				return nil, {}
			elseif free then
				table.insert(chips, { kind = "pick", name = free, card = card, group = "", code = free, label = free })
			elseif g then
				table.insert(chips, { kind = "pick", name = label, card = card, group = g, code = code, label = label })
			elseif #chips > 0 and string.sub(line, 1, #"Chưa chọn:") == "Chưa chọn:" then
				missing = true
			else
				return nil, {}
			end
		end
		return if #chips > 0 then card else nil, chips
	end
	ui.command {
		id = "picks_echo",
		title = "s2's last prompt comes back with its picks",
		run = function()
			local text: string? = nil
			for i = #said, 1, -1 do
				local m = string.match(said[i], "^send:s2:(.*)$")
				if m then
					text = m
					break
				end
			end
			if not text then
				return
			end
			local pars = string.split((string.gsub(text, "%s+$", "")), "\n\n")
			if string.sub(pars[#pars] or "", 1, #"Open pages: ") == "Open pages: " then
				table.remove(pars)
			end
			local blocks = {}
			while #pars > 0 do
				local card, found = block_of(pars[#pars])
				if not card then
					break
				end
				table.insert(blocks, 1, found)
				table.remove(pars)
			end
			local chips = {}
			for _, b in blocks do
				for _, c in b do
					table.insert(chips, c)
				end
			end
			local words = { table.concat(pars, "\n\n") }
			local list = table.clone(TRANSCRIPTS.s2 or {})
			table.insert(list, { id = `echo{#list}`, role = "user", text = (string.gsub(table.concat(words, "\n"), "%s+$", "")), attachments = chips })
			TRANSCRIPTS.s2 = list
			store.messages:set(list)
		end,
	}
end

return ui.overlay {
	on_press = function()
		require("@app/screens/chat/pills").press_outside()
	end,
	-- (As the shell's root: the selection pill's Escape and Tab first, then a
	-- prediction's Tab or Right arrow.)
	on_key = function(e: any): boolean
		local typing = require("@app/screens/chat/typing")
		if typing.pill_key(e) or typing.prediction_key(e) or typing.context_key(e) then
			return true
		end
		if secrets_fail then
			typing.key(e)
		end
		return false
	end,
	w_full = true,
	h_full = true,
	ui.column {
		w_full = true,
		h_full = true,
		pt = ui.raw(38, "the title bar's height"),
		ui.presence(function(): string
			return `{route.current:get().name}:{remade:get()}`
		end, function(key: string): Node
			local name = string.match(key, "^(%a+)")
			if name == "session" then
				return chat.Session()
			end
			return chat.Home()
		end, { w_full = true, grow = 1, min_h = 0 }),
	},
	chat.Composer(),
	require("@ds/menu_at").Host {},
	ds.toast.Host {},
	ui.show(function(): boolean
		return test_fan:get()
	end, ui.div {
		absolute = true,
		left = 400,
		top = 6,
		require("@app/screens/chat/pills").Fan {
			name = "test-fan",
			chat = "s2",
			tiles = function(): { any }
				return require("@app/screens/chat/pills").fan_of("s2", { { key = "row", asking = false, count = 2 } }) or {}
			end,
		},
	}),
	ui.show(function(): boolean
		return test_thread_row:get()
	end, ui.div {
		absolute = true,
		left = 20,
		top = 420,
		w = 640,
		require("@app/screens/chat/pills").Row {
			id = "composer-pills-thread",
			bind = require("@app/screens/chat/pills").window_bind(),
			tasks = thread_row_tasks,
		},
	}),
	-- In the title bar's strip, what a drag may come from: the files pane's
	-- files (their paths), and something else (a sidebar section).
	ui.row {
		absolute = true,
		left = ui.raw(80, "past the traffic lights"),
		top = ui.raw(6, "in the title bar's strip"),
		gap = "$space.2",
		ui.div {
			id = "fixture-drag-files",
			w = 24,
			h = 24,
			bg = "$hover",
			on_drag = function(): any
				return { tree_files = { 1 }, paths = { "src/lib.rs" }, root = "/tmp/atlas" }
			end,
		},
		ui.div {
			id = "fixture-drag-section",
			w = 24,
			h = 24,
			bg = "$hover",
			on_drag = function(): any
				return { section = "later" }
			end,
		},
	},
}
