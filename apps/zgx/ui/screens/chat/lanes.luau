--!strict

local ds = require("@ds")
local locale = require("@ds/locale")
local SessionLanes = require("@ds/session_lanes")
local sessions = require("@account/sessions")
local Roster = require("@app/screens/chat/roster")
local route = require("@app/screens/shell/route")
local splits = require("@app/screens/shell/split")
local store = require("@app/screens/chat/store")

local M = {}

M.visible = ui.persist("chat_lanes_shown", false)

M.enabled = ui.state("chat_lanes_enabled", false)

function M.on(): boolean
	return M.enabled:get()
end

function M.shown(): boolean
	return M.enabled:get() and M.visible:get()
end

function M.toggle()
	M.visible:set(not M.visible:peek())
end

local function row(): sessions.Chat?
	local s = route.session:get()
	if not s then
		return nil
	end
	for _, c in sessions.now:get().chats do
		if c.id == s.id then
			return c
		end
	end
	return nil
end

function M.badge(): number
	local c = row()
	if not c then
		return 0
	end
	return (c.running_subagents or 0) + (c.working_side_chats or 0)
end

function M.side(id: string?): { sessions.Child }
	return sessions.children(id)
end

function M.subagents_of(messages: { any }): { any }
	local out, seen = {}, {}
	local function walk(tools: { any }?, at: number?)
		for _, t in tools or {} do
			local sub = t.subagent
			if sub and sub.ref and not seen[sub.ref] then
				seen[sub.ref] = true
				table.insert(out, { ref = sub.ref, title = sub.title or locale.s("chat.lanes.subagent"), status = sub.status, at = at, model = sub.model, kind = sub.kind, agent = sub.agent, background = sub.background })
			end
		end
	end
	local function blocks(list: { any }?, at: number?)
		for _, b in list or {} do
			walk(b.tools, at)
			blocks(b.blocks, at)
		end
	end
	for _, m in messages do
		walk(m.tools, m.started)
		blocks(m.blocks, m.started)
	end
	return out
end

local published = ui.shared("chat.subagents", {} :: { any })
local subagents = ui.computed(function(): { any }
	local out: { any } = {}
	for _, s in published:get() do
		table.insert(out, { ref = s.ref, title = s.title or locale.s("chat.lanes.subagent"), status = s.status, at = s.at, model = s.model, kind = s.kind, agent = s.agent, background = s.background })
	end
	return out
end)

function M.subagents(): { any }
	return subagents:get()
end

local CHILD = "chat:"

local asks = ui.shared("chat.asks", {} :: { [string]: string })
local ask_details = ui.shared("chat.ask_details", {} :: { [string]: any })
local OPTION = "option:"
local function ask_of(child: string): any
	local kind = asks:get()[child]
	local ask = ask_details:get()[child]
	if not kind or not ask then
		return nil
	end
	if ask.kind == "approval" then
		return {
			id = ask.request,
			code = ask.command,
			words = ask.detail,
			answers = {
				{ id = "deny", label = locale.s("chat.delegates.deny") },
				{ id = "once", label = locale.s("chat.delegates.allow"), primary = true },
			},
		}
	end
	local answers = {}
	for _, option in ask.options or {} do
		table.insert(answers, { id = OPTION .. option, label = option })
	end
	local picks = #answers > 0
	table.insert(answers, { id = "open", label = locale.s(if picks then "chat.delegates.other" else "chat.delegates.answer"), primary = not picks })
	return { id = ask.request, words = ask.detail, options = picks, answers = answers }
end
M.ask_of = ask_of
function M.tasks(session: string?): { any }
	local asking, active, finished = {}, {}, {}
	for _, s in subagents:get() do
		local task = { id = s.ref, kind = "agent", name = s.title }
		if s.status == "done" or s.status == "failed" then
			task.ended = s.status
			task.failed = s.status == "failed" or nil
			table.insert(finished, 1, task)
		else
			table.insert(active, task)
		end
	end
	local children = table.clone(sessions.children(session))
	table.sort(children, function(a: any, b: any): boolean
		return (a.created or 0) < (b.created or 0)
	end)
	for _, c in children do
		if c.child_kind ~= nil then
			local task: any = {
				id = CHILD .. c.id,
				kind = "agent",
				name = c.title,
				detail = sessions.ran_on(c),
			}
			local st = c.status
			if st == "working" or st == "waiting" or st == "input" then
				task.since = c.since
				task.stops = true
				if st == "input" then
					task.state = if asks:get()[c.id] == "approval" then "approval" else "input"
					task.ask = ask_of(c.id)
				elseif st == "waiting" then
					task.state = "waiting"
				end
				table.insert(if task.state == "approval" or task.state == "input" then asking else active, task)
			else
				task.ended = if st == "failed" then "failed" else "done"
				task.failed = st == "failed" or nil
				table.insert(finished, 1, task)
			end
		end
	end
	table.move(active, 1, #active, #asking + 1, asking)
	table.move(finished, 1, #finished, #asking + 1, asking)
	return asking
end

function M.open_task(session: string, ref: string)
	if string.sub(ref, 1, #CHILD) == CHILD then
		local id = string.sub(ref, #CHILD + 1)
		for _, c in sessions.children(session) do
			if c.id == id then
				M.open(session, { kind = "side_chat", id = c.id, title = c.title })
				return
			end
		end
		return
	end
	for _, s in subagents:peek() do
		if s.ref == ref then
			M.open_subagent(session, s)
			return
		end
	end
end

function M.child_of(ref: string): string?
	return if string.sub(ref, 1, #CHILD) == CHILD then string.sub(ref, #CHILD + 1) else nil
end

function M.answer_task(session: string, ref: string, answer: string, failed: () -> ())
	local child = M.child_of(ref)
	if answer == "open" then
		M.open_task(session, ref)
	elseif child then
		M.answer_child(child, answer, failed)
	end
end

function M.answer_child(child: string, answer: string, failed: () -> ())
	local ask = ask_details:peek()[child]
	local option = if string.sub(answer, 1, #OPTION) == OPTION then string.sub(answer, #OPTION + 1) else nil
	store.respond_child(child, if ask then ask.request else "", if option then "option" else answer, option):after(function() end, failed)
end

-- A lane's chat, as the host watches it in `slot`.
local views: { [string]: any } = {}
function M.view(slot: string): any
	if not views[slot] then
		views[slot] = {
			session = ui.shared(`chat.lane.{slot}.session`, nil :: any),
			messages = ui.shared(`chat.lane.{slot}.messages`, {} :: { any }),
			subagents = ui.shared(`chat.lane.{slot}.subagents`, {} :: { any }),
			draft = ui.shared(`chat.lane.{slot}.draft`, { id = "", text = "" } :: any),
			stats = ui.shared(`chat.lane.{slot}.stats`, nil :: any),
			token_rate = ui.shared(`chat.lane.{slot}.token_rate`, nil :: number?),
			turn_tokens = ui.shared(`chat.lane.{slot}.turn_tokens`, nil :: string?),
		}
	end
	return views[slot]
end

-- Watch `id` in `slot` (none: let it go). A finished subagent (`frozen`,
-- under `chat`) is read from its upload first, as the shipping app does.
-- (A host older than this has no such action: its lanes just keep their streams.)
function M.on_screen(slot: string, shown: boolean)
	pcall(ui.invoke, "chat.lane_on_screen", { slot = slot, shown = shown })
end

function M.watch(slot: string, id: string?, frozen: boolean?, chat: string?)
	ui.invoke("chat.open_lane", {
		slot = slot,
		id = if id then id else ui.null,
		frozen = frozen == true,
		chat = if chat then chat else ui.null,
	})
end

function M.new_id(): string
	local function hex(n: number): string
		local out = {}
		for _ = 1, n do
			table.insert(out, string.format("%x", math.random(0, 15)))
		end
		return table.concat(out)
	end
	return `{hex(8)}-{hex(4)}-4{hex(3)}-{string.format("%x", math.random(8, 11))}{hex(3)}-{hex(12)}`
end

M.opener = nil :: ((session: string, lane: { kind: string, id: string, title: string, data: any? }) -> ())?

-- Whether a side chat of the session has a tab: the panel's, as `opener`.
M.side_tab_open = nil :: ((session: string) -> boolean)?

-- The panel closed if a side chat's tab is what it shows: whether it was.
M.hide_side = nil :: ((session: string) -> boolean)?

-- The side chat's composer takes the keys now, if gpui's `typing_target`
-- would pick it: the keyboard left in the panel, or the panel expanded.
M.typing_takes = nil :: ((session: string) -> boolean)?

M.threads_opener = nil :: ((session: string, id: string) -> ())?

-- (⌘ on macOS, Ctrl elsewhere: the sidebar's own reading of zgx's `cmd`.)
local PRIMARY = if string.find(ui.shortcut_text("cmd"), "⌘", 1, true) then ui.modifiers.meta else ui.modifiers.control

function M.open(session: string, lane: { kind: string, id: string, title: string, data: any? })
	if lane.kind == "side_chat" then
		local c = M.child_row(lane.id)
		if Roster.is_thread(c) then
			local focused = splits.focused:peek()
			if PRIMARY:peek() and focused and focused ~= lane.id and splits.can_take(lane.id) then
				splits.drop(lane.id, focused, "right", true)
			else
				route.open_session(lane.id)
			end
			return
		end
		local to_threads = M.threads_opener
		if to_threads and c and c.delegation ~= nil then
			to_threads(session, lane.id)
			return
		end
	end
	local opener = M.opener
	if opener then
		opener(session, lane)
	end
end

function M.open_subagent(session: string, sub: any)
	local frozen = sub.status == "done" or sub.status == "failed"
	M.open(session, { kind = "subagent", id = sub.ref, title = sub.title or locale.s("chat.lanes.subagent"), data = { frozen = frozen, parent = session, agent = sub.agent } })
end

M.child_row = sessions.child

-- The shipping app's `delegate_owner_line`: the chat that opened `chat`, named, and the way back to it.
function M.OwnerLine(props: { id: string, chat: string, owner: string, words: string, action: string }): Node
	local function title(): string
		local p = require("@app/screens/chat/shared").chat_of(props.owner)
		return if p then p.title else locale.s("chat.lane_tab.this_chat")
	end
	local c0 = M.child_row(props.chat)
	local mark = if c0 then c0.mark or c0.agent else nil
	return ui.row {
		id = `{props.id}-{props.chat}`,
		w_full = true,
		justify = "center",
		items = "center",
		gap = ui.raw(6, "side_chats.rs delegate_owner_line"),
		py = ui.raw(4, "side_chats.rs delegate_owner_line"),
		px = "$space.3",
		text_size = ui.raw(11, "side_chats.rs delegate_owner_line"),
		color = "$text.secondary",
		selectable = false,
		ui.div {
			shrink = 0,
			color = "$text.tertiary",
			aria_hidden = true,
			if mark then ds.AgentMark.Mark { label = mark, mark = mark, seed = mark, size = 12, bare = true } else ds.Icon { name = "bot", size = 12 },
		},
		ds.FadeText {
			function(): string
				return locale.s(props.words, { title = title() })
			end,
			literal = true,
			shrink = 1,
			min_w = 0,
		},
		ui.button {
			id = `{props.id}-open-{props.chat}`,
			label = locale.t(props.action),
			h = "auto" :: any,
			p = 0,
			bg = "#00000000",
			hover = { bg = "#00000000", color = "$text.primary" },
			active = { bg = "#00000000" },
			color = "$text.primary",
			cursor = "pointer",
			shrink = 0,
			on_click = function()
				route.open_session(props.owner)
			end,
			ui.text { locale.t(props.action), wrap = false, weight = "$font.weight.medium" },
		},
	}
end

-- (The panel's, as `opener`.)
M.open_ids = nil :: ((session: string) -> { [string]: boolean })?

function M.is_open(session: string?, id: string): boolean
	local ids = if session and M.open_ids then M.open_ids(session) else nil
	return ids ~= nil and ids[id] == true
end

-- The shipping app's `pending_child`: a child asked for before it's listed.
local PENDING_MS = 10000
M.pending = ui.state("chat_lanes_pending", nil :: { parent: string, chat: string?, agent: string?, n: number }?)
local pending_n = 0

local function one_line(text: string?): string
	return (string.gsub(string.gsub(text or "", "%s+", " "), "^%s*(.-)%s*$", "%1"))
end

local function resolve_pending()
	local p = M.pending:peek()
	if not p then
		return
	end
	local s = route.session:peek()
	if not s or s.id ~= p.parent then
		M.pending:set(nil)
		return
	end
	if p.chat then
		local c = M.child_row(p.chat)
		if c then
			M.pending:set(nil)
			M.open(p.parent, { kind = "side_chat", id = c.id, title = c.title })
		end
	elseif p.agent then
		local want = one_line(p.agent)
		for _, sub in M.subagents() do
			if one_line(sub.title) == want then
				M.pending:set(nil)
				M.open_subagent(p.parent, sub)
				return
			end
		end
	end
end

local function await(parent: string, target: { chat: string?, agent: string? })
	local s = route.session:peek()
	if not s or s.id ~= parent then
		route.open_session(parent)
	end
	pending_n += 1
	local n = pending_n
	M.pending:set({ parent = parent, chat = target.chat, agent = target.agent, n = n })
	resolve_pending()
	if M.pending:peek() then
		ui.after(PENDING_MS, function()
			local p = M.pending:peek()
			if p and p.n == n then
				M.pending:set(nil)
			end
		end)
	end
end

ui.effect(function()
	if not M.pending:get() then
		return
	end
	sessions.now:get()
	route.session:get()
	subagents:get()
	resolve_pending()
end)

-- The shipping app's `open_child`.
function M.open_child(session: string, id: string, title: string?)
	local c = M.child_row(id)
	if c then
		M.open(session, { kind = "side_chat", id = id, title = c.title or title or locale.s("chat.lanes.side_chat") })
		return
	end
	await(session, { chat = id })
end

-- The shipping app's `open_agent_of`.
function M.open_agent_of(parent: string, label: string)
	await(parent, { agent = label })
end

-- The shipping app's `open_thread`.
function M.open_thread(id: string)
	local c = M.child_row(id)
	if c and c.parent and not Roster.is_thread(c) then
		await(c.parent, { chat = id })
		return
	end
	route.open_session(id)
end

M.unsent = ui.state("chat_lanes_unsent", {} :: { [string]: string })
M.take_keys = ui.state("chat_lanes_take_keys", {} :: { [string]: boolean })
M.starts = ui.state("chat_lanes_starts", {} :: { [string]: { project: string?, device: string? } })

local function set_in(s: State<any>, key: string, value: any)
	local now = table.clone(s:peek())
	now[key] = value
	s:set(now)
end

function M.new_side_chat(session: string?, at: { project: string?, device: string? }?)
	if not session then
		ds.toast.show { title = locale.s("chat.lanes.need_conversation"), tone = "warning" }
		return
	end
	local id = M.new_id()
	if at and (at.project or at.device) then
		set_in(M.starts, id, { project = at.project, device = at.device })
	end
	set_in(M.unsent, id, session)
	set_in(M.take_keys, id, true)
	M.open(session, { kind = "side_chat", id = id, title = locale.s("chat.lanes.new_side_chat") })
end

-- A side chat of `session`: a bare ask toggles one that's showing, else opens
-- the newest still live, else a new one; with words, always a new one, sent them.
-- `shown_in`: the session whose panel it opens in, when that isn't `session`'s
-- (one asked for from a side chat's own composer).
function M.open_side(session: string, prompt: string?, shown_in: string?)
	if prompt and prompt ~= "" then
		local made = M.new_id()
		set_in(M.unsent, made, session)
		M.open(shown_in or session, { kind = "side_chat", id = made, title = locale.s("chat.lanes.new_side_chat") })
		M.send_first(made, prompt)
		return
	end
	if M.hide_side and M.hide_side(shown_in or session) then
		return
	end
	local now = os.time()
	local newest: any = nil
	for _, c in M.side(session) do
		if (c.kind == nil or c.kind == "side_chat") and (c.expires == nil or c.expires > now) then
			if not newest or (c.created or 0) > (newest.created or 0) then
				newest = c
			end
		end
	end
	if newest then
		M.open(shown_in or session, { kind = "side_chat", id = newest.id, title = newest.title })
	elseif shown_in then
		local id = M.new_id()
		set_in(M.unsent, id, session)
		M.open(shown_in, { kind = "side_chat", id = id, title = locale.s("chat.lanes.new_side_chat") })
	else
		M.new_side_chat(session)
	end
end

-- Ask in side chat (the annotation pill's): the newest live side chat of
-- `session`, else a new one, opened with the text staged on its draft as an
-- annotation (no anchor there: no badge, no pencil), as Zeron's
-- `take_annotation_requests` seeds one.
function M.ask_side(session: string, text: string, source: string?)
	local now = os.time()
	local newest: any = nil
	for _, c in M.side(session) do
		if (c.kind == nil or c.kind == "side_chat") and (c.expires == nil or c.expires > now) then
			if not newest or (c.created or 0) > (newest.created or 0) then
				newest = c
			end
		end
	end
	local id = if newest then newest.id else M.new_id()
	if not newest then
		set_in(M.unsent, id, session)
	end
	require("@app/screens/chat/shared").add_annotation(id, { text = text, source = source })
	M.open(session, { kind = "side_chat", id = id, title = if newest then newest.title else locale.s("chat.lanes.new_side_chat") })
end

-- A side chat's first message: the chat made, then the message sent to it
-- with what its composer picked (`picks`: model, harness, effort, access).
-- Made where its parent is, unless `place` says otherwise (a new chat's
-- plan, screens/chat/where: project or none, device, branch, folder, a
-- worktree made off the branch as it starts). A promise of nothing, or of
-- why not.
function M.send_first(id: string, text: string, picks: { [string]: any }?, place: { [string]: any }?): any
	local parent = M.unsent:peek()[id]
	local result = { ok = nil :: boolean?, err = nil :: any, waiting = {} :: { any } }
	local promise = {
		after = function(_self: any, done: (any) -> (), failed: ((any) -> ())?)
			if result.ok == true then
				done(nil)
			elseif result.ok == false then
				if failed then
					failed(result.err)
				end
			else
				table.insert(result.waiting, { done = done, failed = failed })
			end
		end,
	}
	local function settle(ok: boolean, err: any)
		result.ok, result.err = ok, err
		for _, w in result.waiting do
			if ok then
				w.done(nil)
			elseif w.failed then
				w.failed(err)
			end
		end
	end
	local made: { [string]: any } = { parent = parent, id = id }
	if place then
		made.project, made.device, made.branch, made.cwd = place.project, place.device, place.branch, place.cwd
		made.no_project = place.project == nil or nil
	end
	sessions.create(made):after(function()
		set_in(M.unsent, id, nil)
		local req: { [string]: any } = if picks then table.clone(picks) else {}
		req.session, req.text, req.fresh = id, text, true
		if place then
			req.project, req.branch, req.cwd = place.project, place.branch, place.cwd
			req.worktree = place.worktree or nil
		end
		store.send(req :: any):after(function()
			settle(true, nil)
		end, function(err: any)
			settle(false, err)
		end)
	end, function(err: any)
		settle(false, { message = locale.s("chat.lanes.couldnt_create") })
	end)
	return promise
end

M.forks = ui.state("chat_lanes_forks", {} :: { [string]: any })

local function start_fork(id: string, source: string)
	set_in(M.forks, id, { source = source, state = "forking" })
	sessions.fork(source, nil, id):after(function()
		set_in(M.forks, id, nil)
	end, function(err: any)
		local why = if type(err) == "table" and err.message then tostring(err.message) else tostring(err)
		set_in(M.forks, id, { source = source, state = "failed", error = why })
	end)
end

function M.fork(session: string?)
	if not session then
		ds.toast.show { title = locale.s("chat.lanes.need_conversation"), tone = "warning" }
		return
	end
	local id = M.new_id()
	M.open(session, { kind = "side_chat", id = id, title = locale.s("chat.lanes.side_chat") })
	start_fork(id, session)
end

function M.retry_fork(id: string)
	local f = M.forks:peek()[id]
	if f then
		start_fork(id, f.source)
	end
end

function M.Card(): Node
	local function session(): string?
		local s = route.session:get()
		return if s then s.id else nil
	end
	return SessionLanes {
		session = session,
		side = function(): { any }
			return M.side(session())
		end,
		subagents = function(): { any }
			local s = store.session:get()
			return if s and s.id == session() then M.subagents() else {}
		end,
		on_new = function()
			M.new_side_chat(session())
		end,
		on_fork = function()
			M.fork(session())
		end,
		on_open_side = function(child: any)
			local s = session()
			if s then
				M.open(s, { kind = "side_chat", id = child.id, title = child.title })
			end
		end,
		on_open_subagent = function(sub: any)
			local s = session()
			if s then
				M.open_subagent(s, sub)
			end
		end,
	}
end

function M.Overlay(): Node
	return ui.show(M.shown, ui.column {
		absolute = true,
		top = ui.raw(12, "the card's inset from the page's corner"),
		right = ui.raw(12, "the card's inset from the page's corner"),
		M.Card(),
	})
end

return M
