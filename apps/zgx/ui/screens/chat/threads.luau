local ds = require("@ds")
local Icon = require("@ds/icon")
local Mark = require("@ds/mark")
local FadeText = require("@ds/fade_text")
local Menu = require("@ds/menu")
local ContextMenu = require("@ds/context_menu")
local IconButton = require("@ds/icon_button").IconButton
local ProgressBar = require("@ds/progress").ProgressBar
local Checkbox = require("@ds/checkbox")
local Glass = require("@ds/glass")
local Transcript = require("@ds/transcript_threads")
local locale = require("@ds/locale")
local status = require("@ds/status")
local motion = require("@ds/motion")
local sessions = require("@account/sessions")
local lanes = require("@app/screens/chat/lanes")
local state = require("@app/screens/panel/state")

local M = {}

local published = ui.shared("chat.threads", {} :: { [string]: any })
local waiting = ui.shared("chat.waiting", {} :: { any })
local filter = ui.state("chat_threads_filter", {} :: { [string]: string })
local folds = ui.state("chat_threads_folds", {} :: { [string]: boolean })
local picked = ui.state("chat_threads_picked", {} :: { [string]: { [string]: boolean } })
local overview_open = ui.state("chat_threads_overview", {} :: { [string]: boolean })
local drafts = ui.state("chat_threads_drafts", {} :: { [string]: any })
local routes = ui.state("chat_threads_routes", nil :: any)

local ROLES = { "worker", "design", "validator", "research", "general" }

local CHIPS = { "working", "waiting", "review", "planned", "done" }
local FIRST = { "waiting", "review", "working", "planned", "done" }
local CAP = 50
local CLUSTER_CAP = 10
local CLUSTER_MIN = 3
-- A neighbour that must give way first needs a far larger shrink than its sibling (ds text loses width to both otherwise).
local GIVES = 1e12
M.MENU_MAX = 6
local GROUP_OF: { [string]: string } = {
	readyForReview = "review",
	waitingOnYou = "waiting",
	failed = "waiting",
	working = "working",
	planned = "planned",
	done = "done",
	skipped = "done",
	cancelled = "done",
}

function M.of(chat: string?): any
	return if chat then published:get()[chat] else nil
end

function M.rows(chat: string?): { any }
	local entry = M.of(chat)
	return if entry and entry.rows then entry.rows else {}
end

function M.group_of(row: any): string
	return GROUP_OF[row.state] or "working"
end

function M.question(chat: string?): string?
	if not chat then
		return nil
	end
	for _, it in waiting:get() do
		if it.chat == chat and it.ask then
			local q, a = it.ask.question, it.ask.approval
			if q and q.text and q.text ~= "" then
				return q.text
			elseif a then
				return a.command or a.detail or a.title
			end
		end
	end
	return nil
end

local function steps_in(rows: { any }?, order: { string }?): { any }
	local by: { [string]: any } = {}
	for _, r in rows or {} do
		if r.step then
			by[r.step] = r
		end
	end
	local out: { any } = {}
	for i, id in order or {} do
		table.insert(out, { id = id, at = i, row = by[id] })
	end
	return out
end

local function steps_of(chat: string?): ({ any }, any)
	local entry = M.of(chat)
	local plan = entry and entry.plan
	if not plan then
		return {}, nil
	end
	return steps_in(entry.rows, plan.order), plan
end

local function lines_of(steps: { any }): ({ any }, { [string]: any }, { [string]: string })
	local lines: { any } = {}
	local by_step: { [string]: any } = {}
	local by_thread: { [string]: string } = {}
	for _, s in steps do
		local r = s.row
		if r then
			local line = {
				id = s.id,
				number = r.number or s.at,
				title = r.step_title or r.title,
				mark = r.mark,
				model = r.model,
				harness = r.harness,
				state = r.state,
				chat = r.chat,
				line = r.line,
				attempt = r.attempt,
				earlier = r.earlier,
				background = r.background,
				quiet_since = r.quiet_since,
				activity = r.activity,
				activity_at = r.activity_at,
				turn_started_at = r.turn_started_at,
				turn = r.turn,
			}
			table.insert(lines, line)
			by_step[s.id] = line
			if r.chat then
				by_thread[r.chat] = s.id
			end
			for _, e in (if type(r.earlier) == "table" then r.earlier else {}) do
				if type(e) == "table" and e.id then
					by_thread[e.id] = s.id
				end
			end
		end
	end
	return lines, by_step, by_thread
end

local function build_card(chat: string?): any
	local steps, plan = steps_of(chat)
	if not plan then
		return nil
	end
	local lines, by_step, by_thread = lines_of(steps)
	local closed: { any } = {}
	for _, c in (if type(plan.closed) == "table" then plan.closed else {}) do
		local own = steps_in(c.rows, c.order)
		local l, b, t = lines_of(own)
		table.insert(closed, {
			number = c.number,
			done = c.done or 0,
			total = c.total or #own,
			review = c.review or 0,
			overview = c.overview,
			written = c.written,
			ended = c.closed,
			ran = c.ran,
			until_id = c["until"],
			count = #own,
			steps = l,
			by_step = b,
			threads = t,
			rows = c.rows or {},
			order = c.order or {},
		})
	end
	local progress = plan.progress or {}
	return {
		overview = plan.overview or "",
		pending = plan.pending == true,
		count = #steps,
		steps = lines,
		by_step = by_step,
		threads = by_thread,
		done = progress.done or 0,
		total = progress.total or #steps,
		number = plan.number or 1,
		review = plan.review or 0,
		closed = closed,
	}
end

local cards: { [string]: { entry: any, card: any } } = {}

function M.card(chat: string?): any
	local entry = M.of(chat)
	local hit = if chat then cards[chat] else nil
	if hit and hit.entry == entry then
		return hit.card
	end
	local card = build_card(chat)
	if chat then
		cards[chat] = if entry then { entry = entry, card = card } else nil
	end
	return card
end

function M.plan_running(chat: string?): boolean
	local c = M.card(chat)
	if not c or c.pending or c.count == 0 then
		return false
	end
	if c.done < c.total then
		return true
	end
	for _, s in c.steps do
		if s.state == "working" then
			return true
		end
	end
	return false
end

function M.working_rows(chat: string?): { any }
	local out: { any } = {}
	for _, r in M.rows(chat) do
		if M.group_of(r) == "working" then
			table.insert(out, r)
		end
	end
	return out
end

function M.working(chat: string?): number
	return #M.working_rows(chat)
end

M.opener = nil :: ((session: string, thread: string?) -> ())?
M.toggler = nil :: ((session: string) -> ())?
M.showing = nil :: ((session: string) -> boolean)?

function M.open(session: string?, thread: string?)
	local opener = M.opener
	if session and opener then
		opener(session, thread)
	end
end

function M.toggle(session: string?)
	local toggler = M.toggler
	if session and toggler then
		toggler(session)
	end
end

function M.shown(session: string?): boolean
	local showing = M.showing
	return session ~= nil and showing ~= nil and showing(session)
end

local function slot_of(thread: string): string
	return `threads-{thread}`
end

function M.lane_of(tab: any): any
	return if tab.thread then { id = slot_of(tab.thread), kind = "side_chat", chat = tab.thread } else nil
end

function M.release(tab: any)
	if tab.thread then
		lanes.watch(slot_of(tab.thread), nil)
	end
end

M.host = {
	follow = function(chats: { string })
		pcall(ui.invoke, "threads.follow", { chats = chats })
	end,
	call = function(name: string, args: any): any
		local ok, p = pcall(ui.call, name, args)
		return if ok then p else nil
	end,
}

local mounted: { [string]: number } = {}
local function follow()
	local chats: { string } = {}
	for id in mounted do
		table.insert(chats, id)
	end
	table.sort(chats)
	M.host.follow(chats)
end

local function mount(chat: string)
	mounted[chat] = (mounted[chat] or 0) + 1
	if mounted[chat] == 1 then
		follow()
	end
	ui.on_cleanup(function()
		local n = (mounted[chat] or 1) - 1
		mounted[chat] = if n > 0 then n else nil
		if n <= 0 then
			follow()
		end
	end)
end

local function failed(err: any)
	local why = if type(err) == "table" and err.message then tostring(err.message) else tostring(err)
	ds.toast.show { title = locale.s("chat.threads.failed", { err = why }), tone = "danger" }
end

local function settled(p: any)
	if p then
		p:after(function() end, failed)
	else
		failed("failed")
	end
end

local function call(name: string, args: any)
	settled(M.host.call(name, args))
end

function M.approve(chat: string?)
	if chat then
		call("threads.approve", { chat = chat })
	end
end

local function trim(s: string?): string
	return string.match(s or "", "^%s*(.-)%s*$") or ""
end

local function pick_of(t: any): any
	return if type(t) == "table" and t.harness then { harness = t.harness, model = t.model, effort = t.effort } else nil
end

local function same_pick(a: any, b: any): boolean
	if a == nil or b == nil then
		return a == b
	end
	return a.harness == b.harness and a.model == b.model and a.effort == b.effort
end

local function live_row(chat: string, id: string?): any
	if id then
		for _, r in M.rows(chat) do
			if r.step == id then
				return r
			end
		end
	end
	return nil
end

local function new_draft(chat: string): any?
	local steps, plan = steps_of(chat)
	if not plan then
		return nil
	end
	local fixed = 0
	for _, s in steps do
		if not s.row or s.row.locked then
			fixed = s.at
		end
	end
	local list: { any } = {}
	local base: { [string]: any } = {}
	for _, s in steps do
		local r = s.row
		if r then
			base[s.id] = { title = r.step_title or r.title, spec = r.spec or "", role = r.role, target = pick_of(r.target) }
			table.insert(list, {
				key = s.id,
				id = s.id,
				title = r.step_title or r.title,
				spec = r.spec or "",
				role = r.role,
				target = pick_of(r.target),
				locked = r.locked == true,
				fixed = s.at <= fixed,
				state = r.state,
			})
		end
	end
	return { overview = plan.overview or "", base_overview = plan.overview or "", steps = list, base = base, order = table.clone(plan.order or {}), fixed = fixed, removed = {}, confirm = false, saving = false, added = 0 }
end

function M.draft(chat: string): any?
	return drafts:get()[chat]
end

local function change(chat: string, f: (d: any) -> ())
	local d = drafts:peek()[chat]
	if not d then
		return
	end
	local next_d = table.clone(d)
	next_d.steps = table.clone(d.steps)
	next_d.removed = table.clone(d.removed)
	f(next_d)
	local all = table.clone(drafts:peek())
	all[chat] = next_d
	drafts:set(all)
end

local function change_step(chat: string, key: string, f: (s: any) -> ())
	change(chat, function(d)
		for i, s in d.steps do
			if s.key == key then
				local next_s = table.clone(s)
				f(next_s)
				d.steps[i] = next_s
			end
		end
	end)
end

local function tab_of(chat: string): (string?, string?)
	local k = state.key(chat, nil)
	if not k then
		return nil, nil
	end
	for _, t in state.of(k).tabs do
		if t.kind == "threads" and t.chat == chat then
			return k, t.id
		end
	end
	return k, nil
end

local function set_filter(chat: string, group: string)
	local all = table.clone(filter:peek())
	all[chat] = group
	filter:set(all)
end

local function clear_picks(chat: string)
	if picked:peek()[chat] then
		local all = table.clone(picked:peek())
		all[chat] = nil
		picked:set(all)
	end
end

function M.focus(session: string?, group: string)
	if not session then
		return
	end
	set_filter(session, group)
	clear_picks(session)
	M.open(session)
	local k, id = tab_of(session)
	if k and id then
		state.patch(k, id, { thread = false })
	end
end

function M.thread_shown(session: string?): string?
	if not session or not M.shown(session) then
		return nil
	end
	local k, id = tab_of(session)
	local t = if k and id then state.find(k, id) else nil
	return if t and t.thread then t.thread else nil
end

function M.focused(session: string?, group: string): boolean
	return session ~= nil and M.shown(session) and M.thread_shown(session) == nil and filter:peek()[session] == group
end

function M.edit(chat: string?)
	if not chat or not M.of(chat) or not M.of(chat).plan then
		return
	end
	M.open(chat)
	local d = drafts:peek()[chat]
	if not d or (M.changes(d)) == 0 then
		local all = table.clone(drafts:peek())
		all[chat] = new_draft(chat)
		drafts:set(all)
	end
	local k, id = tab_of(chat)
	if k and id then
		state.patch(k, id, { editing = true, thread = false, history = false })
	end
end

local function close_editor(chat: string)
	local all = table.clone(drafts:peek())
	all[chat] = nil
	drafts:set(all)
	local k, id = tab_of(chat)
	if k and id then
		state.patch(k, id, { editing = false })
	end
end

local function step_band(s: any): string
	return if s.id == nil then "new" elseif s.fixed then "fixed" else "tail"
end

function M.changes(d: any): (number, boolean)
	local n = 0
	if trim(d.overview) ~= trim(d.base_overview) then
		n += 1
	end
	n += #d.removed
	local bad = false
	local was: { string } = {}
	for _, id in d.order do
		if d.base[id] and not table.find(d.removed, id) then
			table.insert(was, id)
		end
	end
	local now: { string } = {}
	for _, s in d.steps do
		local title = trim(s.title)
		if s.id then
			table.insert(now, s.id)
			local b = d.base[s.id]
			if title == "" then
				bad = true
			end
			if title ~= "" and title ~= b.title then
				n += 1
			end
			if trim(s.spec) ~= trim(b.spec) then
				n += 1
			end
			if s.role ~= b.role then
				n += 1
			end
			if not same_pick(s.target, b.target) then
				n += 1
			end
		elseif title ~= "" then
			n += 1
		end
	end
	if table.concat(was, "\0") ~= table.concat(now, "\0") then
		n += 1
	end
	return n, bad
end

function M.edit_args(chat: string, d: any): any
	local steps: { any } = {}
	local tail: { string } = {}
	for _, s in d.steps do
		local title, spec = trim(s.title), trim(s.spec)
		if s.id then
			local b = d.base[s.id]
			local moved = not same_pick(s.target, b.target)
			if title ~= b.title or spec ~= trim(b.spec) or s.role ~= b.role or moved then
				table.insert(steps, { id = s.id, title = title, spec = spec, role = s.role, target = if moved then s.target or false else nil })
			end
			if not s.fixed then
				table.insert(tail, s.id)
			end
		elseif title ~= "" then
			table.insert(steps, { title = title, spec = spec, role = s.role, target = s.target })
		end
	end
	local order: { string } = {}
	for i, id in d.order do
		if i <= d.fixed and not table.find(d.removed, id) then
			table.insert(order, id)
		end
	end
	for _, id in tail do
		table.insert(order, id)
	end
	local overview = trim(d.overview)
	return {
		chat = chat,
		overview = if overview ~= trim(d.base_overview) then overview else nil,
		steps = steps,
		remove = table.clone(d.removed),
		order = order,
	}
end

local function save(chat: string)
	local d = drafts:peek()[chat]
	if not d or d.saving then
		return
	end
	local n, bad = M.changes(d)
	if n == 0 or bad then
		return
	end
	change(chat, function(x)
		x.saving = true
	end)
	local function refused(err: any)
		change(chat, function(x)
			x.saving = false
		end)
		local why = if type(err) == "table" and err.message then tostring(err.message) else tostring(err)
		ds.toast.show { title = locale.s("chat.threads.edit.failed", { err = why }), tone = "danger" }
	end
	local p = M.host.call("threads.edit", M.edit_args(chat, d))
	if not p then
		refused("failed")
		return
	end
	p:after(function()
		close_editor(chat)
	end, refused)
end

local function leave(chat: string)
	local d = drafts:peek()[chat]
	if d and (M.changes(d)) > 0 then
		change(chat, function(x)
			x.confirm = true
		end)
		return
	end
	close_editor(chat)
end

local function move_step(chat: string, key: string, to_key: string)
	change(chat, function(d)
		local from, to = nil, nil
		for i, s in d.steps do
			if s.key == key then
				from = i
			elseif s.key == to_key then
				to = i
			end
		end
		if not from or not to or step_band(d.steps[from]) ~= step_band(d.steps[to]) or d.steps[from].fixed then
			return
		end
		local s = table.remove(d.steps, from)
		table.insert(d.steps, to, s)
	end)
end

local function nudge(chat: string, key: string, by: number)
	local d = drafts:peek()[chat]
	if not d then
		return
	end
	for i, s in d.steps do
		if s.key == key then
			local other = d.steps[i + by]
			if other then
				move_step(chat, key, other.key)
			end
			return
		end
	end
end

function M.state_icon(st: string, size: number): Node
	if st == "working" then
		return status.StatusIcon { kind = "working", size = size }
	elseif st == "readyForReview" then
		return status.StatusIcon { kind = "done", size = size }
	elseif st == "failed" then
		return status.StatusIcon { kind = "failed", size = size }
	elseif st == "waitingOnYou" then
		return ui.div { shrink = 0, color = "$warning", Icon { name = "clock-circle", size = size } }
	elseif st == "cancelled" then
		return ui.div { shrink = 0, color = "$text.tertiary", Icon { name = "close-circle", size = size } }
	elseif st == "planned" then
		return ui.div { shrink = 0, color = "$text.tertiary", Icon { name = "status-working", size = size } }
	end
	return ui.div { shrink = 0, color = "$text.tertiary", Icon { name = "status-done", size = size } }
end

type Ctx = { session: string, key: string, tab: string }

local function open_row(ctx: Ctx, row: any)
	if not row.chat then
		return
	end
	if row.kind == "peer" then
		lanes.open_thread(row.chat)
		return
	end
	state.patch(ctx.key, ctx.tab, { thread = row.chat })
end

local function entries(ctx: Ctx, row: any): { any }
	local out: { any } = {}
	local function add(list: { any }, label: string, icon: string, act: () -> ())
		table.insert(list, { label = label, icon = icon, on_select = act })
	end
	if row.chat then
		add(out, locale.s("chat.threads.menu.open"), "chat-round-line", function()
			open_row(ctx, row)
		end)
	end
	if row.read_only then
		return out
	end
	if row.chat then
		if row.state == "working" or row.state == "waitingOnYou" then
			add(out, locale.s("chat.threads.menu.stop"), "stop", function()
				settled(sessions.stop(row.chat))
			end)
		end
		add(out, locale.s("common.archive"), "lucide-archive", function()
			sessions.archive(row.chat)
		end)
	end
	local marks: { any } = {}
	if row.step then
		local closed = row.state == "done" or row.state == "skipped"
		if row.state ~= "done" then
			add(marks, locale.s("chat.threads.menu.done"), "status-done", function()
				call("threads.mark", { step = row.step, state = "done" })
			end)
		end
		if not closed then
			add(marks, locale.s("chat.threads.menu.skip"), "arrow-right", function()
				call("threads.mark", { step = row.step, state = "skipped" })
			end)
		else
			add(marks, locale.s("chat.threads.menu.reopen"), "lucide-undo-2", function()
				call("threads.mark", { step = row.step, state = "open" })
			end)
		end
		if row.chat and row.state ~= "working" then
			add(marks, locale.s("chat.threads.menu.retry"), "restart", function()
				call("threads.retry", { step = row.step })
			end)
		end
	elseif row.chat then
		if row.state ~= "done" then
			add(marks, locale.s("chat.threads.menu.done"), "status-done", function()
				settled(sessions.settle(row.chat, true))
			end)
		else
			add(marks, locale.s("chat.threads.menu.reopen"), "lucide-undo-2", function()
				settled(sessions.settle(row.chat, false))
			end)
		end
	end
	if #marks > 0 and #out > 0 then
		table.insert(out, { separator = true })
	end
	for _, e in marks do
		table.insert(out, e)
	end
	return out
end

local function dom_id(key: string): string
	return (string.gsub(key, "[^%w%-]", "-"))
end

local function tag_of(row: any): string?
	if row.kind == "peer" then
		return `{locale.s("chat.threads.peer")} · {locale.s("chat.threads.read_only")}`
	elseif row.state == "skipped" then
		return locale.s("chat.threads.skipped")
	elseif row.state == "cancelled" then
		return locale.s("chat.threads.cancelled")
	end
	return nil
end

local function mark_of(row: any, size: number): Node?
	if not row.mark then
		return nil
	end
	return ui.div {
		shrink = 0,
		tooltip = row.model,
		Mark { name = row.mark :: any, size = size, bare = true },
	}
end

local function more_menu(ctx: Ctx, row: any, list: { any }, open: any): Node
	local anchor = IconButton {
		icon = "more-horizontal",
		label = locale.s("chat.threads.more", { title = row.title }),
		size = "sm",
		tone = "quiet",
		on_click = function()
			open:set(not open:peek())
		end,
	}
	local panel: { [any]: any } = { open = open, anchor = anchor, placement = { side = "bottom", align = "end", offset = 4 }, w = 200 }
	local group: { any } = {}
	local function flush()
		if #group > 0 then
			if #panel > 0 then
				table.insert(panel, Menu.Rule {})
			end
			table.insert(panel, Menu.Group(group))
			group = {}
		end
	end
	for _, e in list do
		if e.separator then
			flush()
		else
			table.insert(group, Menu.Row {
				icon = e.icon,
				label = e.label,
				role = "menuitem",
				on_click = function()
					open:set(false)
					e.on_select()
				end,
			})
		end
	end
	flush()
	return ui.menu(Menu.panel(panel))
end

local MOVE_MS = 220
local EASE = "cubicBezier(.2,.8,.2,1)"

function M.key_of(row: any): string
	return if row.step then `step:{row.step}` else row.key
end

local function line_of(r: any): string
	if r.state == "waitingOnYou" then
		return M.question(r.chat) or r.line or ""
	end
	local working = Transcript.working_line(r)
	if working then
		return working
	end
	local facts = if r.state ~= "working" and r.state ~= "planned" then Transcript.facts(r.turn) else nil
	local text = r.line or ""
	if facts then
		return if text ~= "" then `{facts} · {text}` else facts
	end
	return text
end

local function mark_kind(r: any): string
	return if Transcript.quiet(r) then "quiet" else r.state
end

local function picks_of(chat: string): { [string]: boolean }
	return picked:get()[chat] or {}
end

local function any_picked(chat: string): boolean
	return next(picks_of(chat)) ~= nil
end

local function pick(chat: string, key: string, on: boolean)
	local all = table.clone(picked:peek())
	local mine = table.clone(all[chat] or {})
	mine[key] = if on then true else nil
	all[chat] = if next(mine) then mine else nil
	picked:set(all)
end

local function pickable(r: any): boolean
	return not r.read_only and (r.chat ~= nil or r.step ~= nil)
end

local function RowView(ctx: Ctx, now: () -> any, here: boolean): Node
	local hovered = ui.use_state(false)
	local menu_open = ui.use_state(false)
	local r0 = now()
	local opens = r0.chat ~= nil
	local chat = ctx.session
	local can_pick = pickable(r0)
	local function is_picked(): boolean
		return picks_of(chat)[M.key_of(now())] == true
	end
	local reduced = motion.reduced_now()
	local fade_in = if reduced then { opacity = { 0, 1 }, duration = motion.FADE } else { opacity = { 0, 1 }, delay = 60, duration = 180 }
	local fade_out = { opacity = 0, duration = motion.FADE }
	local function list(): { any }
		return entries(ctx, now())
	end
	local title: { any } = { items = "baseline", gap = ui.raw(6, "the mockup's step number"), min_w = 0, shrink = 1 }
	if r0.number then
		table.insert(title, ui.text {
			function(): string
				return tostring(now().number or "")
			end,
			color = "$text.tertiary",
			tabular = true,
			shrink = 0,
			wrap = false,
		})
	end
	table.insert(title, FadeText {
		function(): string
			return now().title or ""
		end,
		literal = true,
		min_w = 0,
		shrink = 1,
		color = function(): string
			local st = now().state
			return if st == "planned" then "$text.secondary" elseif st == "failed" then "$danger" else "$text.primary"
		end,
	})
	table.insert(title, ui.div {
		self = "center",
		shrink = 0,
		Transcript.Chips {
			chips = function(): { any }
				return Transcript.chips(now())
			end,
		},
	})
	local lines: { any } = {
		grow = 1,
		min_w = 0,
		items = "center",
		gap = ui.raw(6, "the mockup's row"),
		ui.row(title),
		ui.presence(function(): string?
			local l = line_of(now())
			return if l ~= "" then l else nil
		end, function(l: string): Node
			return Transcript.LineTip(now, function(): Node
				return ui.text { l, literal = true, wrap = false, truncate = true, text_size = ui.raw(12, "the mockup's row"), color = "$text.secondary" }
			end)
		end, { min_w = 0, shrink = GIVES, enter = fade_in, exit = fade_out }),
		ui.presence(function(): string?
			return tag_of(now())
		end, function(tag: string): Node
			return ui.text { tag, literal = true, wrap = false, truncate = true, text_size = ui.raw(11.5, "the mockup's row"), color = "$text.tertiary" }
		end, { min_w = 0, shrink = GIVES }),
	}
	local corner: { any } = {
		shrink = 0,
		items = "center",
		gap = ui.raw(6, "the mockup's row"),
		ui.show(
			function(): boolean
				local r = now()
				return r.state ~= "planned" and r.updated ~= nil
			end,
			ui.text {
				function(): string
					local at = now().updated
					return if at then status.ago(status.since(at)) else ""
				end,
				text_size = ui.raw(11.5, "the mockup's row"),
				color = "$text.tertiary",
				wrap = false,
				opacity = function(): number
					return if hovered:get() or menu_open:get() then 0 else 1
				end,
			}
		),
		ui.presence(function(): string?
			local r = now()
			return if r.mark then `{r.mark}\0{r.model or ""}` else nil
		end, function(): Node
			return mark_of(now(), 14) or ui.div {}
		end, {
			shrink = 0,
			opacity = function(): number
				return if hovered:get() or menu_open:get() then 0 else 1
			end,
		}),
	}
	return ContextMenu {
		ring = "$radius.lg",
		w_full = true,
		items = function(): { any }?
			local l = list()
			return if #l > 0 then l else nil
		end,
		ui.row {
			id = if here then `threads-row-{dom_id(M.key_of(r0))}` else nil,
			class = "threads-row",
			role = if opens or can_pick then "button" else nil,
			label = function(): string
				return now().title or ""
			end,
			relative = true,
			w_full = true,
			px = ui.raw(8, "the mockup's row"),
			py = ui.raw(5, "the mockup's row"),
			gap = ui.raw(9, "the mockup's row"),
			items = "center",
			rounded = "$zeron.corner.9",
			cursor = if opens or can_pick then "pointer" else nil,
			bg = function(): string
				if is_picked() then
					return "$zeron.selected.flat.bg"
				end
				return if hovered:get() or menu_open:get() then "$hover" else "#00000000"
			end,
			on_hover = function(inside: boolean)
				hovered:set(inside)
			end,
			on_click = if opens or can_pick
				then function()
					local r = now()
					if can_pick and any_picked(chat) then
						pick(chat, M.key_of(r), not is_picked())
					elseif r.chat then
						open_row(ctx, r)
					end
				end
				else nil,
			ui.div {
				relative = true,
				shrink = 0,
				w = 16,
				h = 16,
				ui.presence(function(): string
					return mark_kind(now())
				end, function(kind: string): Node
					local st = now().state
					return ui.div {
						class = `threads-row-{st}`,
						if kind == "quiet" then status.Spinner { size = 16, ink = "$zeron.tone.warning.ink" } else M.state_icon(st, 16),
					}
				end, {
					shrink = 0,
					enter = if reduced then { opacity = { 0, 1 }, duration = motion.FADE } else { opacity = { from = 0, to = 1, duration = 160 }, scale = { 0.6, 1 }, duration = MOVE_MS, ease = EASE },
					exit = { opacity = 0, duration = if reduced then motion.FADE else 160 },
				}),
				ui.show(
					function(): boolean
						return can_pick and (hovered:get() or any_picked(chat))
					end,
					ui.div {
						absolute = true,
						left = 0,
						top = 0,
						Checkbox {
							value = is_picked,
							on_change = function(on: boolean)
								pick(chat, M.key_of(now()), on)
							end,
							name = locale.s("chat.threads.select", { title = r0.title or "" }),
						},
					}
				),
			},
			ui.row(lines),
			ui.row(corner),
			ui.div {
				absolute = true,
				right = ui.raw(6, "the mockup's row"),
				top = ui.raw(3, "the mockup's row"),
				opacity = function(): number
					return if hovered:get() or menu_open:get() then 1 else 0
				end,
				ui.presence(function(): string?
					local l = list()
					if #l == 0 then
						return nil
					end
					local r = now()
					return `{r.state}\0{r.chat or ""}`
				end, function(): Node
					return more_menu(ctx, now(), list(), menu_open)
				end),
			},
		},
	}
end

local arrivals = 0
local function grouped(chat: string, mine: { [string]: { g: string, at: number } }): { [string]: { any } }
	local by: { [string]: { any } } = {}
	local seen: { [string]: boolean } = {}
	for i, r in M.rows(chat) do
		local g, k = M.group_of(r), M.key_of(r)
		seen[k] = true
		local p = mine[k]
		if not p or p.g ~= g then
			local at = 0
			if p then
				arrivals += 1
				at = arrivals
			end
			p = { g = g, at = at }
			mine[k] = p
		end
		by[g] = by[g] or {}
		table.insert(by[g], { r = r, at = p.at, i = i })
	end
	for k in mine do
		if not seen[k] then
			mine[k] = nil
		end
	end
	local out: { [string]: { any } } = {}
	for g, list in by do
		if g ~= "planned" then
			table.sort(list, function(a: any, b: any): boolean
				if a.at ~= b.at then
					return a.at > b.at
				end
				return a.i < b.i
			end)
		end
		local rows: { any } = {}
		for _, x in list do
			table.insert(rows, x.r)
		end
		out[g] = rows
	end
	return out
end

local function stem_of(title: string): string?
	local base = string.gsub(title, "%s*%b()%s*$", "")
	local s = string.gsub(base, "%s*#?%d+%s*$", "")
	return if s ~= base and s ~= "" then s else nil
end

local SEG_INK: { [string]: string } = {
	working = "$zeron.status.working",
	waitingOnYou = "$warning",
	failed = "$danger",
	readyForReview = "$success",
}
local SEG_ORDER = { "$zeron.status.working", "$warning", "$danger", "$success", "$text.tertiary" }

local function Bar(counts: any): Node
	local parts: { any } = {
		w = ui.raw(64, "the mockup's cluster bar"),
		h = ui.raw(5, "the mockup's cluster bar"),
		shrink = 0,
		gap = ui.raw(1.5, "the mockup's cluster bar"),
		rounded = "$radius.full",
		overflow = "hidden",
	}
	for _, ink in SEG_ORDER do
		table.insert(parts, ui.div {
			h_full = true,
			bg = ink,
			grow = function(): number
				return counts:get()[ink] or 0
			end,
			hidden = function(): boolean
				return (counts:get()[ink] or 0) == 0
			end,
		})
	end
	return ui.row(parts)
end

local function newest(rows: { any }): number?
	local at: number? = nil
	for _, r in rows do
		if r.updated and (not at or r.updated > at) then
			at = r.updated
		end
	end
	return at
end

local function MoreButton(id: string, left: () -> number, on_click: () -> ()): Node
	return ui.show(
		function(): boolean
			return left() > 0
		end,
		ui.button {
			id = id,
			class = "threads-more-rows",
			label = function(): string
				return locale.s("chat.threads.show_more", { n = math.min(CAP, left()) })
			end,
			bg = "#00000000",
			pl = ui.raw(33, "the mockup's more"),
			py = ui.raw(5, "the mockup's more"),
			text_size = ui.raw(12, "the mockup's more"),
			color = "$text.secondary",
			hover = { color = "$text.primary" },
			on_click = on_click,
			ui.text {
				function(): string
					return locale.s("chat.threads.show_more", { n = math.min(CAP, left()) })
				end,
				wrap = false,
			},
		}
	)
end

local function rows_by_key(list: any): any
	return ui.computed(function(): { [string]: any }
		local out: { [string]: any } = {}
		for _, r in list:get() do
			out[M.key_of(r)] = r
		end
		return out
	end)
end

local function keyed_row(ctx: Ctx, by_key: any, r: any): Node
	local k, last = M.key_of(r), r
	return ui.presence(function(): string
		return if by_key:get()[k] then "here" else "leaving"
	end, function(which: string): Node
		return RowView(ctx, function(): any
			local x = by_key:get()[k]
			if x then
				last = x
			end
			return last
		end, which == "here")
	end, { w_full = true })
end

local ClusterView = ui.component(function(props: { ctx: Ctx, stem: string, members: () -> { any } }): Node
	local ctx, stem = props.ctx, props.stem
	local fold = `{ctx.session}:{stem}`
	local open = ui.computed(function(): boolean
		return folds:get()[fold] == true
	end)
	local list = ui.computed(props.members)
	local by_key = rows_by_key(list)
	local cap = ui.use_state(CLUSTER_CAP)
	local shown = ui.computed(function(): { any }
		local all, out = list:get(), {}
		for i = 1, math.min(#all, cap:get()) do
			table.insert(out, all[i])
		end
		return out
	end)
	local segments = ui.computed(function(): { [string]: number }
		local n: { [string]: number } = {}
		for _, r in list:get() do
			local ink = SEG_INK[r.state] or "$text.tertiary"
			n[ink] = (n[ink] or 0) + 1
		end
		return n
	end)
	local hovered = ui.use_state(false)
	local reduced = motion.reduced_now()
	return ui.column {
		w_full = true,
		ui.row {
			id = `threads-cluster-{dom_id(stem)}`,
			class = "threads-cluster",
			role = "button",
			label = function(): string
				return locale.s("chat.threads.cluster", { title = stem, n = #list:get() })
			end,
			expanded = function(): boolean
				return open:get()
			end,
			w_full = true,
			px = ui.raw(8, "the mockup's row"),
			py = ui.raw(5, "the mockup's row"),
			gap = ui.raw(9, "the mockup's row"),
			items = "center",
			rounded = "$zeron.corner.9",
			cursor = "pointer",
			bg = function(): string
				return if hovered:get() then "$hover" else "#00000000"
			end,
			on_hover = function(inside: boolean)
				hovered:set(inside)
			end,
			on_click = function()
				local all = table.clone(folds:peek())
				all[fold] = if open:peek() then nil else true
				folds:set(all)
			end,
			ui.div {
				w = 16,
				h = 16,
				shrink = 0,
				items = "center",
				justify = "center",
				color = "$text.tertiary",
				rotate = motion.tween(ui.computed(function(): number
					return if open:get() then 0 else -90
				end), { duration = if reduced then 0 else 200, ease = EASE }),
				Icon { name = "lucide-chevron-down", size = 12 },
			},
			ui.row {
				grow = 1,
				min_w = 0,
				gap = ui.raw(6, "the mockup's cluster"),
				items = "baseline",
				ui.text { stem, literal = true, wrap = false, truncate = true, min_w = 0, shrink = 1 },
				ui.text {
					function(): string
						return tostring(#list:get())
					end,
					id = `threads-cluster-{dom_id(stem)}-count`,
					tabular = true,
					shrink = 0,
					wrap = false,
					text_size = ui.raw(12, "the mockup's cluster"),
					color = "$text.tertiary",
				},
			},
			Bar(segments),
			ui.text {
				function(): string
					local at = newest(list:get())
					return if at then status.ago(status.since(at)) else ""
				end,
				text_size = ui.raw(11.5, "the mockup's row"),
				color = "$text.tertiary",
				wrap = false,
				shrink = 0,
			},
		},
		ui.column {
			w_full = true,
			overflow = "hidden",
			layout = "height",
			layout_clip = true,
			layout_duration = if reduced then 0 else MOVE_MS,
			layout_ease = EASE,
			max_h = function(): number
				return if open:get() then 1e6 else 0
			end,
			ui.show(
				open,
				ui.column {
					w_full = true,
					pl = ui.raw(22, "the mockup's cluster rows"),
					ui.each(shown, function(r: any): Node
						return keyed_row(ctx, by_key, r)
					end, {
						key = function(r: any): string
							return M.key_of(r)
						end,
						w_full = true,
						exit = { opacity = 0, duration = motion.FADE },
					}),
					MoreButton(`threads-cluster-{dom_id(stem)}-more`, function(): number
						return #list:get() - cap:get()
					end, function()
						cap:set(cap:peek() + CAP)
					end),
				}
			),
		},
	}
end)

local GroupSection = ui.component(function(props: { ctx: Ctx, group: string, rows: () -> { any } }): Node
	local ctx, group = props.ctx, props.group
	local chat = ctx.session
	local list = ui.computed(props.rows)
	local reduced = motion.reduced_now()
	local built_at = ui.now()
	local cap = ui.use_state(CAP)
	local by_key = rows_by_key(list)
	local items = ui.computed(function(): { any }
		local rows = list:get()
		local count: { [string]: number } = {}
		for _, r in rows do
			local s = stem_of(r.title or "")
			if s then
				count[s] = (count[s] or 0) + 1
			end
		end
		local out: { any } = {}
		local seen: { [string]: boolean } = {}
		for _, r in rows do
			local s = stem_of(r.title or "")
			if s and count[s] >= CLUSTER_MIN then
				if not seen[s] then
					seen[s] = true
					table.insert(out, { key = `cluster:{s}`, stem = s })
				end
			else
				table.insert(out, { key = M.key_of(r) })
			end
		end
		return out
	end)
	local shown = ui.computed(function(): { any }
		local all, out = items:get(), {}
		for i = 1, math.min(#all, cap:get()) do
			table.insert(out, all[i])
		end
		return out
	end)
	local function members(stem: string): { any }
		local out: { any } = {}
		for _, r in list:get() do
			if stem_of(r.title or "") == stem then
				table.insert(out, r)
			end
		end
		return out
	end
	local function item(it: any): Node
		if it.stem then
			return ClusterView {
				ctx = ctx,
				stem = it.stem,
				members = function(): { any }
					return members(it.stem)
				end,
			}
		end
		local arriving = ui.now() - built_at > 100
		return ui.column {
			w_full = true,
			layout = if arriving and not reduced then "height" else nil,
			layout_clip = arriving,
			layout_enter = arriving and not reduced,
			layout_duration = MOVE_MS,
			layout_ease = EASE,
			keyed_row(ctx, by_key, by_key:peek()[it.key]),
		}
	end
	return ui.column {
		id = `threads-section-{group}`,
		w_full = true,
		ui.presence(function(): string
			return if #list:get() > 0 then "rows" else "none"
		end, function(which: string): Node
			if which == "none" then
				return ui.row {
					w_full = true,
					justify = "center",
					py = ui.raw(24, "the mockup's empty chip"),
					ui.text {
						locale.t("chat.threads.none_here"),
						id = "threads-none",
						text_size = ui.raw(12.5, "the mockup's empty chip"),
						color = "$text.tertiary",
					},
				}
			end
			return ui.row {
				w_full = true,
				px = ui.raw(6, "the mockup's group head"),
				pt = ui.raw(10, "the mockup's group head"),
				pb = ui.raw(5, "the mockup's group head"),
				items = "center",
				ui.text {
					function(): string
						return locale.s("chat.threads.count", { n = #list:get() })
					end,
					id = "threads-section-count",
					grow = 1,
					wrap = false,
					text_size = ui.raw(12.5, "the mockup's group head"),
					color = "$text.secondary",
				},
				ui.button {
					id = "threads-select-all",
					label = locale.t("chat.threads.select_all"),
					bg = "#00000000",
					px = ui.raw(6, "the mockup's select all"),
					py = ui.raw(2, "the mockup's select all"),
					rounded = "$radius.sm",
					text_size = ui.raw(11.5, "the mockup's select all"),
					color = "$text.tertiary",
					hover = { color = "$text.primary", bg = "$hover" },
					on_click = function()
						local all = table.clone(picked:peek())
						local mine = table.clone(all[chat] or {})
						for _, r in list:peek() do
							if pickable(r) then
								mine[M.key_of(r)] = true
							end
						end
						all[chat] = if next(mine) then mine else nil
						picked:set(all)
					end,
					ui.text { locale.t("chat.threads.select_all"), wrap = false },
				},
			}
		end, { w_full = true, enter = { opacity = { 0, 1 }, duration = motion.FADE } }),
		ui.each(shown, item, {
			key = function(it: any): string
				return it.key
			end,
			w_full = true,
			animate = if reduced then nil else { duration = MOVE_MS, ease = EASE },
			enter = if reduced then { opacity = { 0, 1 }, duration = motion.FADE } else { opacity = { 0, 1 }, y = { 6, 0 }, duration = MOVE_MS, ease = EASE },
			exit = { opacity = 0, duration = motion.FADE },
		}),
		MoreButton("threads-more", function(): number
			return #items:get() - cap:get()
		end, function()
			cap:set(cap:peek() + CAP)
		end),
	}
end)

local function closed_of(p: any): number
	return if p and type(p.closed) == "table" then #p.closed else 0
end

local function review_of(p: any): number
	return if p and type(p.review) == "number" then p.review else 0
end

local function plan_title(p: any): string
	return if closed_of(p) > 0 then locale.s("chat.threads.plan.numbered", { n = p.number or 1 }) else locale.s("chat.threads.plan.title")
end

local history_at = -1e9

function M.history(ctx: Ctx)
	history_at = ui.now()
	state.patch(ctx.key, ctx.tab, { history = true })
end

local function PlanBar(ctx: Ctx): Node
	local chat = ctx.session
	local function plan(): any
		local e = M.of(chat)
		return e and e.plan
	end
	return ui.presence(function(): string
		local p = plan()
		return if not p then "" elseif p.pending then "pending" else "running"
	end, function(which: string): Node
		if which == "" then
			return ui.div {}
		end
		local pending = which == "pending"
		local function shown(): boolean
			return pending or overview_open:get()[chat] == true
		end
		local head: { any } = {
			w_full = true,
			items = "center",
			gap = ui.raw(6, "the mockup's plan bar"),
			ui.text {
				function(): string
					return plan_title(plan())
				end,
				id = "threads-plan-title",
				weight = "$font.weight.semibold",
				wrap = false,
			},
			Transcript.Roll {
				id = "threads-plan-progress",
				value = function(): string
					local p = plan()
					return if p and p.progress then `{p.progress.done}/{p.progress.total}` else ""
				end,
				font = "$font.mono",
				text_size = ui.raw(12, "the mockup's plan bar"),
				color = "$text.tertiary",
			},
			ui.div { grow = 1 },
		}
		if not pending then
			table.insert(head, ds.Button {
				ui.text {
					function(): string
						return locale.s(if overview_open:get()[chat] then "chat.threads.plan.hide" else "chat.threads.plan.overview")
					end,
					wrap = false,
				},
				label = locale.t("chat.threads.plan.overview"),
				id = "threads-plan-overview",
				tone = "ghost",
				size = "xs",
				expanded = shown,
				on_click = function()
					local now = table.clone(overview_open:peek())
					now[chat] = if now[chat] then nil else true
					overview_open:set(now)
				end,
			})
		end
		table.insert(head, ui.show(function(): boolean
			return closed_of(plan()) > 0
		end, ds.Button {
			Icon { name = "clock-circle", size = 12 },
			ui.text { locale.t("chat.threads.plan.history"), wrap = false },
			ui.show(function(): boolean
				return review_of(plan()) > 0
			end, ui.row {
				id = "threads-plan-history-count",
				h = ui.raw(16, "the mockup's history count"),
				min_w = ui.raw(16, "the mockup's history count"),
				px = ui.raw(4, "the mockup's history count"),
				items = "center",
				justify = "center",
				rounded = "$radius.full",
				bg = "$zeron.tone.warning.wash",
				ui.text {
					function(): string
						return tostring(review_of(plan()))
					end,
					wrap = false,
					tabular = true,
					text_size = ui.raw(10.5, "the mockup's history count"),
					weight = "$font.weight.semibold",
					color = "$zeron.tone.warning.ink",
				},
			}),
			label = function(): string
				return locale.s("chat.threads.plan.history_label", { n = review_of(plan()) })
			end,
			id = "threads-plan-history",
			tone = "ghost",
			size = "xs",
			on_click = function()
				M.history(ctx)
			end,
		}))
		table.insert(head, ds.Button {
			locale.t("chat.threads.plan.edit"),
			id = "threads-plan-edit",
			tone = "ghost",
			size = "xs",
			on_click = function()
				M.edit(chat)
			end,
		})
		if pending then
			table.insert(head, ds.Button {
				locale.t("ds.pills.approve"),
				id = "threads-plan-approve",
				tone = "accent",
				size = "xs",
				on_click = function()
					M.approve(chat)
				end,
			})
		end
		return ui.column {
			id = "threads-plan",
			class = if pending then "threads-plan-pending" else "threads-plan-running",
			w_full = true,
			shrink = 0,
			mb = ui.raw(4, "the mockup's plan bar"),
			px = ui.raw(12, "the mockup's plan bar"),
			py = ui.raw(10, "the mockup's plan bar"),
			gap = ui.raw(6, "the mockup's plan bar"),
			rounded = "$zeron.corner.10",
			border = 1,
			border_color = "$border.subtle",
			text_size = ui.raw(13, "the mockup's plan bar"),
			ui.row(head),
			if pending
				then ui.text { locale.t("chat.threads.plan.waiting"), id = "threads-plan-waiting", wrap = true, text_size = ui.raw(12.5, "the mockup's plan bar"), color = "$warning" }
				else ui.div {
					w_full = true,
					shrink = 0,
					ProgressBar {
						size = "thin",
						w_full = true,
						label = locale.t("chat.threads.plan.title"),
						value = function(): number?
							local p = plan()
							local total = if p and p.progress then p.progress.total else 0
							return if total > 0 then p.progress.done / total else 0
						end,
					},
				},
			ui.show(
				function(): boolean
					local p = plan()
					return shown() and p ~= nil and (p.overview or "") ~= ""
				end,
				ui.text {
					function(): string
						local p = plan()
						return if p then p.overview or "" else ""
					end,
					id = "threads-plan-overview-text",
					literal = true,
					wrap = true,
					text_size = ui.raw(12.5, "the mockup's plan bar"),
					color = "$text.secondary",
				}
			),
		}
	end, { w_full = true, shrink = 0 })
end

local function chip_of(chat: string, counts: { [string]: number }): string
	local g = filter:get()[chat]
	if g then
		return g
	end
	for _, x in FIRST do
		if (counts[x] or 0) > 0 then
			return x
		end
	end
	return FIRST[1]
end

local function Chip(chat: string, group: string, n: () -> number, current: () -> string): Node
	local name = locale.s(`chat.threads.group.{group}`)
	return ui.button {
		id = `threads-group-{group}`,
		class = "threads-chip",
		label = function(): string
			return `{name} · {n()}`
		end,
		hidden = function(): boolean
			return group == "planned" and n() == 0
		end,
		h = ui.raw(26, "the mockup's chip"),
		px = ui.raw(9, "the mockup's chip"),
		gap = ui.raw(6, "the mockup's chip"),
		items = "center",
		shrink = 0,
		rounded = "$radius.md",
		text_size = ui.raw(12.5, "the mockup's chip"),
		bg = function(): string
			return if current() == group then "$hover" else "#00000000"
		end,
		color = function(): string
			return if current() == group then "$text.primary" else "$text.secondary"
		end,
		opacity = function(): number
			return if n() == 0 then 0.5 else 1
		end,
		hover = { color = "$text.primary" },
		on_click = function()
			set_filter(chat, group)
			clear_picks(chat)
		end,
		ui.text { name, literal = true, wrap = false },
		ui.div {
			color = "$text.tertiary",
			Transcript.Roll {
				id = `threads-group-{group}-count`,
				value = function(): string
					return tostring(n())
				end,
			},
		},
	}
end

local function bulk(chat: string, kind: string)
	local mine = picks_of(chat)
	for _, r in M.rows(chat) do
		if mine[M.key_of(r)] then
			if kind == "done" and M.group_of(r) ~= "done" then
				if r.step then
					call("threads.mark", { step = r.step, state = "done" })
				elseif r.chat then
					settled(sessions.settle(r.chat, true))
				end
			elseif kind == "stop" and r.chat and (r.state == "working" or r.state == "waitingOnYou") then
				settled(sessions.stop(r.chat))
			elseif kind == "archive" and r.chat then
				sessions.archive(r.chat)
			end
		end
	end
	clear_picks(chat)
end

local function Bulk(chat: string): Node
	local rows = ui.computed(function(): { any }
		local mine, out = picks_of(chat), {}
		for _, r in M.rows(chat) do
			if mine[M.key_of(r)] then
				table.insert(out, r)
			end
		end
		return out
	end)
	local function has(test: (r: any) -> boolean): () -> boolean
		return function(): boolean
			for _, r in rows:get() do
				if test(r) then
					return true
				end
			end
			return false
		end
	end
	local function action(id: string, words: string, kind: string, shown: () -> boolean, tone: string): Node
		return ui.show(shown, ds.Button {
			locale.t(words),
			id = id,
			tone = tone,
			size = "sm",
			on_click = function()
				bulk(chat, kind)
			end,
		})
	end
	local reduced = motion.reduced_now()
	return ui.presence(function(): string?
		return if #rows:get() > 0 then "on" else nil
	end, function(): Node
		return ui.row(Glass.style({
			id = "threads-bulk",
			w_full = true,
			h = ui.raw(40, "the mockup's bulk bar"),
			pl = ui.raw(12, "the mockup's bulk bar"),
			pr = ui.raw(6, "the mockup's bulk bar"),
			gap = ui.raw(6, "the mockup's bulk bar"),
			items = "center",
			rounded = ui.raw(11, "the mockup's bulk bar"),
			ui.text {
				function(): string
					return locale.s("chat.threads.picked", { n = #rows:get() })
				end,
				id = "threads-bulk-count",
				grow = 1,
				wrap = false,
				text_size = ui.raw(12.5, "the mockup's bulk bar"),
			},
			action("threads-bulk-done", "chat.threads.menu.done", "done", has(function(r: any): boolean
				return M.group_of(r) ~= "done"
			end), "primary"),
			action("threads-bulk-stop", "chat.threads.menu.stop", "stop", has(function(r: any): boolean
				return r.chat ~= nil and (r.state == "working" or r.state == "waitingOnYou")
			end), "ghost"),
			action("threads-bulk-archive", "common.archive", "archive", has(function(r: any): boolean
				return r.chat ~= nil
			end), "ghost"),
			ds.Button {
				locale.t("chat.threads.clear"),
				id = "threads-bulk-clear",
				tone = "ghost",
				size = "sm",
				on_click = function()
					clear_picks(chat)
				end,
			},
		}, "surface"))
	end, {
		absolute = true,
		left = ui.raw(10, "the mockup's bulk bar"),
		right = ui.raw(10, "the mockup's bulk bar"),
		bottom = ui.raw(10, "the mockup's bulk bar"),
		enter = if reduced then { opacity = { 0, 1 }, duration = motion.FADE } else { opacity = { 0, 1 }, y = { 14, 0 }, duration = 180, ease = EASE },
		exit = { opacity = 0, duration = if reduced then motion.FADE else 140 },
	})
end

local function List(ctx: Ctx): Node
	local chat = ctx.session
	local placed: { [string]: { g: string, at: number } } = {}
	local query = ui.use_state("")
	local groups = ui.computed(function(): { [string]: { any } }
		return grouped(chat, placed)
	end)
	local matching = ui.computed(function(): { [string]: { any } }
		local needle = string.lower(query:get())
		local all = groups:get()
		if needle == "" then
			return all
		end
		local out: { [string]: { any } } = {}
		for g, rows in all do
			local keep: { any } = {}
			for _, r in rows do
				if string.find(string.lower(r.title or ""), needle, 1, true) then
					table.insert(keep, r)
				end
			end
			out[g] = keep
		end
		return out
	end)
	local function count(g: string): number
		local rows = matching:get()[g]
		return if rows then #rows else 0
	end
	local current = ui.computed(function(): string
		local counts: { [string]: number } = {}
		for _, g in CHIPS do
			counts[g] = count(g)
		end
		return chip_of(chat, counts)
	end)
	local chips: { any } = {
		id = "threads-chips",
		w_full = true,
		shrink = 0,
		px = ui.raw(10, "the mockup's chips"),
		pb = ui.raw(8, "the mockup's chips"),
		gap = ui.raw(4, "the mockup's chips"),
		items = "center",
		border = 1,
		border_sides = { 0, 0, 1, 0 },
		border_color = "$zeron.divider.subtle",
	}
	for _, g in CHIPS do
		table.insert(chips, Chip(chat, g, function(): number
			return count(g)
		end, function(): string
			return current:get()
		end))
	end
	return ui.column {
		id = "threads-list",
		relative = true,
		w_full = true,
		grow = 1,
		min_h = 0,
		ui.row {
			w_full = true,
			h = ui.raw(44, "the mockup's list head"),
			shrink = 0,
			pl = ui.raw(14, "the mockup's list head"),
			pr = ui.raw(10, "the mockup's list head"),
			gap = ui.raw(8, "the mockup's list head"),
			items = "center",
			ui.text {
				function(): string
					return locale.s("chat.threads.count", { n = #M.rows(chat) })
				end,
				id = "threads-count",
				grow = 1,
				text_size = ui.raw(13, "the mockup's list head"),
				color = "$text.secondary",
				wrap = false,
			},
			ui.show(
				function(): boolean
					return #M.rows(chat) > 0
				end,
				ds.SearchField {
					value = query,
					placeholder = locale.t("chat.threads.find"),
					name = locale.t("chat.threads.find"),
					size = "sm",
					w = 200,
				}
			),
		},
		ui.presence(function(): string
			local entry = M.of(chat)
			return if #M.rows(chat) == 0 and not (entry and entry.plan) then "empty" else "list"
		end, function(which: string): Node
			if which == "empty" then
				return ui.text {
					locale.t("chat.threads.empty"),
					id = "threads-empty",
					wrap = true,
					px = ui.raw(16, "the mockup's empty list"),
					py = ui.raw(12, "the mockup's empty list"),
					text_size = ui.raw(12, "the mockup's empty list"),
					color = "$text.tertiary",
				}
			end
			return ui.column {
				w_full = true,
				grow = 1,
				min_h = 0,
				ui.row(chips),
				ui.scroll {
					w_full = true,
					grow = 1,
					min_h = 0,
					ui.column {
						w_full = true,
						px = ui.raw(8, "the mockup's list"),
						pt = ui.raw(6, "the mockup's list"),
						pb = ui.raw(60, "the mockup's list, room for the bulk bar"),
						PlanBar(ctx),
						ui.presence(function(): string
							return current:get()
						end, function(g: string): Node
							return GroupSection {
								ctx = ctx,
								group = g,
								rows = function(): { any }
									return matching:get()[g] or {}
								end,
							}
						end, { w_full = true, enter = { opacity = { 0, 1 }, duration = motion.FADE } }),
					},
				},
			}
		end, { w_full = true, grow = 1, min_h = 0 }),
		Bulk(chat),
	}
end

local history_folds = ui.state("chat_threads_history_open", {} :: { [string]: boolean })

local function closed_plan(chat: string, number: number): any?
	local c = M.card(chat)
	for _, p in (if c then c.closed else {}) do
		if p.number == number then
			return p
		end
	end
	return nil
end

local function history_word(r: any): string?
	local st = r.state
	if st == "readyForReview" then
		return locale.s("chat.threads.group.review")
	elseif st == "waitingOnYou" then
		return locale.s("chat.threads.group.waiting")
	elseif st == "working" then
		return locale.s("chat.threads.group.working")
	elseif st == "planned" then
		return locale.s("ds.threads.plan.not_run")
	elseif st == "failed" then
		return locale.s("ds.status.failed")
	end
	return tag_of(r)
end

local HistoryRow = ui.component(function(props: { ctx: Ctx, now: () -> any }): Node
	local ctx, now = props.ctx, props.now
	local dk = dom_id(now().id or "")
	local hovered = ui.use_state(false)
	return ui.row {
		id = `threads-history-row-{dk}`,
		class = "threads-history-row",
		label = function(): string
			return now().title or ""
		end,
		w_full = true,
		p = ui.raw(6, "the mockup's history row"),
		gap = ui.raw(8, "the mockup's history row"),
		items = "start",
		rounded = "$zeron.corner.7",
		bg = function(): string
			return if hovered:get() and now().chat then "$hover" else "#00000000"
		end,
		cursor = function(): string
			return if now().chat then "pointer" else "default"
		end,
		on_hover = function(inside: boolean)
			hovered:set(inside)
		end,
		on_click = function()
			local c = now().chat
			if c then
				state.patch(ctx.key, ctx.tab, { thread = c })
			end
		end,
		ui.presence(function(): string
			return now().state or "done"
		end, function(st: string): Node
			return ui.div { mt = ui.raw(1, "the mockup's history row"), M.state_icon(st, 16) }
		end, { shrink = 0 }),
		ui.text {
			function(): string
				return tostring(now().number or "")
			end,
			min_w = ui.raw(14, "the mockup's step number"),
			shrink = 0,
			tabular = true,
			wrap = false,
			align = "right",
			color = "$text.tertiary",
		},
		ui.column {
			grow = 1,
			min_w = 0,
			gap = ui.raw(1, "the mockup's history row"),
			FadeText {
				function(): string
					return now().title or ""
				end,
				literal = true,
				min_w = 0,
				shrink = 1,
				color = "$text.primary",
			},
			ui.row {
				gap = ui.raw(4, "the mockup's history row"),
				items = "center",
				text_size = ui.raw(11.5, "the mockup's history row"),
				color = "$text.tertiary",
				ui.presence(function(): string?
					return history_word(now())
				end, function(w: string): Node
					return ui.text { w, literal = true, wrap = false }
				end, { shrink = 0 }),
				Transcript.Chips {
					chips = function(): { any }
						return Transcript.chips(now())
					end,
				},
				ui.show(
					function(): boolean
						return now().state == "readyForReview"
					end,
					ui.row {
						gap = ui.raw(4, "the mockup's history row"),
						items = "center",
						ui.text { "·", literal = true, wrap = false },
						ui.button {
							id = `threads-history-done-{dk}`,
							label = function(): string
								return `{locale.s("chat.threads.menu.done")} {now().title or ""}`
							end,
							p = 0,
							bg = "#00000000",
							color = "$text.secondary",
							hover = { color = "$text.primary", underline = true },
							on_click = function()
								call("threads.mark", { step = now().id, state = "done" })
							end,
							ui.text { locale.t("chat.threads.menu.done"), wrap = false },
						},
					}
				),
				ui.show(
					function(): boolean
						return now().state == "planned"
					end,
					ui.row {
						gap = ui.raw(4, "the mockup's history row"),
						items = "center",
						ui.text { "·", literal = true, wrap = false },
						ui.button {
							id = `threads-history-carry-{dk}`,
							label = function(): string
								return locale.s("chat.threads.history.carry_label", { title = now().title or "" })
							end,
							p = 0,
							bg = "#00000000",
							color = "$text.secondary",
							hover = { color = "$text.primary", underline = true },
							on_click = function()
								call("threads.carry", { step = now().id })
							end,
							ui.text { locale.t("chat.threads.history.carry"), wrap = false },
						},
					}
				),
			},
		},
	}
end)

local HistoryCard = ui.component(function(props: { ctx: Ctx, number: number }): Node
	local ctx, number = props.ctx, props.number
	local chat = ctx.session
	local fold = `{chat}:{number}`
	local last = closed_plan(chat, number) or {}
	local function now(): any
		local p = closed_plan(chat, number)
		if p then
			last = p
		end
		return last
	end
	local open = ui.computed(function(): boolean
		return history_folds:get()[fold] == true
	end)
	local steps = ui.computed(function(): { any }
		return now().steps or {}
	end)
	local by_id = ui.computed(function(): { [string]: any }
		local out: { [string]: any } = {}
		for _, s in steps:get() do
			out[s.id] = s
		end
		return out
	end)
	local reduced = motion.reduced_now()
	local opened_at = -1e9
	local function when(): string
		local p = now()
		local date = if type(p.written) == "number" then locale.month_day(p.written) else ""
		local ran = if type(p.ran) == "number" then Transcript.elapsed(p.ran) else ""
		return if date ~= "" and ran ~= "" then locale.s("chat.threads.history.when", { date = date, ran = ran }) else date .. ran
	end
	local function item(s: any, i: number): Node
		local id, seen = s.id, s
		local stagger = ui.now() - opened_at < 100 and not motion.reduced_now()
		return ui.column {
			w_full = true,
			opacity = if stagger then 0 else nil,
			on_mount = if stagger
				then function(el: any)
					anime.animate(el, { opacity = { 0, 1 }, y = { -4, 0 }, duration = 180, delay = 35 * math.min(i - 1, 8), ease = EASE })
				end
				else nil,
			HistoryRow {
				ctx = ctx,
				now = function(): any
					local x = by_id:get()[id]
					if x then
						seen = x
					end
					return seen
				end,
			},
		}
	end
	return ui.column {
		id = `threads-history-plan-{number}`,
		class = "threads-history-plan",
		w_full = true,
		mt = ui.raw(8, "the mockup's history card"),
		p = ui.raw(8, "the mockup's history card"),
		rounded = "$zeron.corner.9",
		border = 1,
		border_color = "$border.subtle",
		ui.button {
			id = `threads-history-plan-{number}-head`,
			label = function(): string
				local p = now()
				return locale.s("chat.threads.history.card", { number = number, done = p.done or 0, total = p.total or 0 })
			end,
			expanded = function(): boolean
				return open:get()
			end,
			w_full = true,
			p = 0,
			bg = "#00000000",
			gap = ui.raw(8, "the mockup's history card"),
			items = "center",
			text_size = ui.raw(13, "the mockup's history card"),
			color = "$text.secondary",
			hover = { color = "$text.primary" },
			on_click = function()
				local all = table.clone(history_folds:peek())
				if open:peek() then
					all[fold] = nil
				else
					all[fold] = true
					opened_at = ui.now()
				end
				history_folds:set(all)
			end,
			ui.div {
				shrink = 0,
				color = "$text.tertiary",
				rotate = motion.tween(ui.computed(function(): number
					return if open:get() then 0 else -90
				end), { duration = 200, ease = EASE }),
				Icon { name = "lucide-chevron-down", size = 12 },
			},
			ui.text { locale.s("chat.threads.plan.numbered", { n = number }), weight = "$font.weight.semibold", color = "$text.primary", wrap = false, shrink = 0 },
			ui.text {
				function(): string
					local p = now()
					return `{p.done or 0}/{p.total or 0}`
				end,
				tabular = true,
				wrap = false,
				shrink = 0,
				color = "$text.tertiary",
			},
			ui.show(function(): boolean
				return (now().review or 0) > 0
			end, Transcript.Chip {
				id = `threads-history-plan-{number}-review`,
				text = function(): string
					return locale.s("chat.threads.history.review", { n = now().review or 0 })
				end,
			}),
			ui.div { grow = 1 },
			ui.text { when, literal = true, wrap = false, truncate = true, min_w = 0, text_size = ui.raw(11.5, "the mockup's history card"), color = "$text.tertiary" },
		},
		ui.column {
			w_full = true,
			overflow = "hidden",
			layout = "height",
			layout_clip = true,
			layout_duration = if reduced then 0 else MOVE_MS,
			layout_ease = EASE,
			ui.presence(function(): string?
				return if open:get() then "open" else nil
			end, function(): Node
				return ui.column {
					id = `threads-history-plan-{number}-steps`,
					w_full = true,
					pt = ui.raw(6, "the mockup's history card"),
					ui.show(function(): boolean
						return (now().overview or "") ~= ""
					end, ui.text {
						function(): string
							return now().overview or ""
						end,
						literal = true,
						wrap = true,
						px = ui.raw(6, "the mockup's history row"),
						pb = ui.raw(4, "the mockup's history card"),
						text_size = ui.raw(12.5, "the mockup's history card"),
						color = "$text.secondary",
					}),
					ui.each(steps, item, {
						key = function(s: any): string
							return s.id
						end,
						w_full = true,
					}),
				}
			end, { w_full = true, exit = { opacity = 0, duration = motion.FADE } }),
		},
	}
end)

local History = ui.component(function(props: { ctx: Ctx }): Node
	local ctx = props.ctx
	local chat = ctx.session
	local numbers = ui.computed(function(): { number }
		local out: { number } = {}
		local c = M.card(chat)
		for _, p in (if c then c.closed else {}) do
			table.insert(out, p.number)
		end
		return out
	end)
	local opening = ui.now() - history_at < 300
	return ui.column {
		id = "threads-history",
		w_full = true,
		grow = 1,
		min_h = 0,
		opacity = if opening then 0 else nil,
		on_mount = if opening
			then function(el: any)
				if motion.reduced_now() then
					anime.animate(el, { opacity = { 0, 1 }, duration = motion.FADE })
				else
					anime.animate(el, { opacity = { 0, 1 }, duration = 160 })
					anime.animate(el, { x = { el.width or 320, 0 }, duration = MOVE_MS, ease = EASE })
				end
			end
			else nil,
		ui.row {
			w_full = true,
			h = ui.raw(36, "the mockup's list head"),
			shrink = 0,
			px = ui.raw(6, "the mockup's thread head"),
			gap = "$space.1",
			items = "center",
			border = 1,
			border_sides = { 0, 0, 1, 0 },
			border_color = "$zeron.divider.subtle",
			ui.button {
				id = "threads-history-back",
				label = function(): string
					local e = M.of(chat)
					return plan_title(e and e.plan)
				end,
				bg = "#00000000",
				h = 24,
				pl = ui.raw(2, "the mockup's back"),
				pr = ui.raw(6, "the mockup's back"),
				gap = ui.raw(4, "the mockup's back"),
				items = "center",
				rounded = "$radius.sm",
				text_size = ui.raw(12.5, "the mockup's back"),
				color = "$text.secondary",
				hover = { bg = "$hover", color = "$text.primary" },
				on_click = function()
					state.patch(ctx.key, ctx.tab, { history = false })
				end,
				Icon { name = "alt-arrow-left", size = 14 },
				ui.text {
					function(): string
						local e = M.of(chat)
						return plan_title(e and e.plan)
					end,
					wrap = false,
				},
			},
			ui.text { locale.t("chat.threads.history.head"), grow = 1, weight = "$font.weight.semibold", text_size = ui.raw(13.5, "the mockup's editor head"), wrap = false },
		},
		ui.scroll {
			w_full = true,
			grow = 1,
			min_h = 0,
			ui.column {
				w_full = true,
				px = ui.raw(8, "the mockup's list"),
				pb = ui.raw(20, "the mockup's list"),
				ui.each(numbers, function(n: number): Node
					return HistoryCard { ctx = ctx, number = n }
				end, {
					key = function(n: number): string
						return tostring(n)
					end,
					w_full = true,
				}),
			},
		},
	}
end)

local ThreadView = ui.component(function(props: { ctx: Ctx, thread: string }): Node
	local ctx, thread = props.ctx, props.thread
	local Lane = (require :: any)("@app/screens/chat/lane_tab")
	local slot = slot_of(thread)
	ui.on_cleanup(function()
		lanes.watch(slot, nil)
	end)
	local function row(): any
		for _, r in M.rows(ctx.session) do
			if r.chat == thread then
				return r
			end
		end
		local c = M.card(ctx.session)
		for _, p in (if c then c.closed else {}) do
			for _, r in p.rows do
				if r.chat == thread then
					return r
				end
			end
		end
		return nil
	end
	local function title(): string
		local r = row()
		if r then
			return r.title
		end
		local c = lanes.child_row(thread)
		return if c and c.title then c.title else ""
	end
	local function st(): string
		local r = row()
		return if r then r.state else ""
	end
	return ui.column {
		id = "threads-thread",
		w_full = true,
		grow = 1,
		min_h = 0,
		ui.row {
			w_full = true,
			h = ui.raw(36, "the mockup's list head"),
			shrink = 0,
			px = ui.raw(6, "the mockup's thread head"),
			gap = "$space.1",
			items = "center",
			border = 1,
			border_sides = { 0, 0, 1, 0 },
			border_color = "$zeron.divider.subtle",
			ui.button {
				id = "threads-back",
				label = locale.t("chat.threads.back"),
				bg = "#00000000",
				h = 24,
				pl = ui.raw(2, "the mockup's back"),
				pr = ui.raw(6, "the mockup's back"),
				gap = ui.raw(4, "the mockup's back"),
				items = "center",
				rounded = "$radius.sm",
				text_size = ui.raw(12.5, "the mockup's back"),
				color = "$text.secondary",
				hover = { bg = "$hover", color = "$text.primary" },
				on_click = function()
					state.patch(ctx.key, ctx.tab, { thread = false })
				end,
				Icon { name = "alt-arrow-left", size = 14 },
				ui.text { locale.t("panel.tab.threads"), wrap = false },
			},
		},
		ui.row {
			w_full = true,
			shrink = 0,
			px = ui.raw(16, "the mockup's thread title"),
			pt = ui.raw(10, "the mockup's thread title"),
			pb = ui.raw(4, "the mockup's thread title"),
			gap = ui.raw(8, "the mockup's thread title"),
			items = "center",
			ui.presence(st, function(s: string): Node
				return if s == "" then ui.div {} else M.state_icon(s, 18)
			end, { shrink = 0 }),
			FadeText { title, id = "threads-thread-title", literal = true, min_w = 0, grow = 1, weight = "$font.weight.medium", text_size = ui.raw(14, "the mockup's thread title") },
			ui.presence(function(): string
				local r = row()
				return if r and r.mark then `{r.mark}\0{r.model or ""}` else ""
			end, function(which: string): Node
				local r = row()
				if which == "" or not r then
					return ui.div {}
				end
				return ui.row {
					gap = ui.raw(5, "the mockup's thread sub line"),
					items = "center",
					shrink = 0,
					mark_of(r, 12),
					if r.model then ui.text { r.model, literal = true, wrap = false, text_size = ui.raw(12, "the mockup's thread sub line"), color = "$text.secondary" } else nil,
				}
			end, { shrink = 0 }),
		},
		ui.show(function(): boolean
			return st() == "waitingOnYou"
		end, ui.row {
			id = "threads-waiting-banner",
			mx = ui.raw(16, "the mockup's banner"),
			my = ui.raw(6, "the mockup's banner"),
			px = ui.raw(8, "the mockup's banner"),
			py = ui.raw(4, "the mockup's banner"),
			gap = ui.raw(6, "the mockup's banner"),
			items = "center",
			shrink = 0,
			rounded = "$zeron.corner.8",
			border = 1,
			border_color = "$warning",
			color = "$warning",
			Icon { name = "clock-circle", size = 12 },
			ui.text {
				function(): string
					local r = row()
					local line = M.question(thread) or (if r and r.line then r.line else "")
					return if line ~= "" then locale.s("chat.threads.waiting", { line = line }) else locale.s("chat.threads.group.waiting")
				end,
				wrap = true,
				min_w = 0,
				text_size = ui.raw(12, "the mockup's banner"),
			},
		}),
		ui.column {
			w_full = true,
			grow = 1,
			min_h = 0,
			Lane.Tab { tab = { id = slot, kind = "side_chat", chat = thread, title = title(), placeholder = "chat.threads.placeholder" }, panel_key = ctx.key },
		},
	}
end)

local dragging = ui.state("chat_threads_dragging", nil :: string?)

local function load_routes()
	if routes:peek() ~= nil then
		return
	end
	routes:set(false)
	local p = M.host.call("settings.engine", { method = "GetRoutingSettings", params = {} })
	if p then
		p:after(function(v: any)
			routes:set(if type(v) == "table" then v else false)
		end, function() end)
	end
end

local function model_word(harness: string?, model: string?): string?
	if not model then
		return nil
	end
	return (require("@app/screens/chat/store") :: any).model_label(harness, model) or model
end

local function route_word(role: string?): string?
	local r = routes:get()
	local x = if role and type(r) == "table" and r.roles then r.roles[role] else nil
	if not x then
		return nil
	elseif x.kind == "target" then
		local name = Transcript.harness_name(x.harness)
		local model = model_word(x.harness, x.model)
		return if model then `{name} {model}` else name
	elseif x.kind == "sameAsParent" then
		return locale.s("chat.threads.edit.same_as_lead")
	end
	return nil
end

local function caps(key: string): Node
	return ui.text {
		string.upper(locale.s(key)),
		pt = ui.raw(12, "the mockup's editor label"),
		pb = ui.raw(6, "the mockup's editor label"),
		text_size = ui.raw(11, "the mockup's editor label"),
		weight = "$font.weight.medium",
		color = "$text.tertiary",
		wrap = false,
	}
end

local function default_model(chat: string, s: any): string?
	if not s then
		return nil
	end
	local d = drafts:get()[chat]
	local b = if d and s.id then d.base[s.id] else nil
	local r = live_row(chat, s.id)
	if b and b.role == s.role and r and r.routed then
		return r.routed.model
	end
	local routed = routes:get()
	local x = if s.role and type(routed) == "table" and routed.roles then routed.roles[s.role] else nil
	if x and x.kind == "target" then
		return if x.model then `{x.harness}/{x.model}` else nil
	end
	local entry = M.of(chat)
	local agent = entry and entry.plan and entry.plan.agent
	return agent and agent.model
end

local function role_menu(chat: string, key: string, now: () -> any, pick: { model: State<string?>, effort: State<string?> }): Node
	local open = ui.use_state(false)
	local first = now() or {}
	local locked = first.locked == true
	local dk = dom_id(key)
	local function ran(): any
		return live_row(chat, first.id) or first
	end
	local function started(): boolean
		return locked or ran().locked == true
	end
	local function said(): string
		return if started() then model_word(ran().harness, ran().model) or "" else ""
	end
	local anchor = ui.button {
		id = `threads-edit-role-{dk}`,
		label = function(): string
			local s = now()
			return locale.s("chat.threads.edit.role", { title = if s then s.title else "" })
		end,
		disabled = started,
		bg = "#00000000",
		h = 22,
		px = ui.raw(4, "the mockup's role button"),
		gap = ui.raw(5, "the mockup's role button"),
		items = "center",
		rounded = "$radius.sm",
		text_size = ui.raw(12, "the mockup's role button"),
		color = "$text.secondary",
		hover = if locked then {} else { bg = "$hover", color = "$text.primary" },
		cursor = if locked then "default" else "pointer",
		on_click = function()
			if not started() then
				open:set(not open:peek())
			end
		end,
		ui.show(
			started,
			Mark {
				name = function(): any
					return ran().mark
				end :: any,
				size = 12,
				bare = true,
			}
		),
		ui.text {
			function(): string
				local s = now()
				return if s and s.role then s.role else locale.s("chat.threads.edit.no_role")
			end,
			wrap = false,
		},
		ui.show(function(): boolean
			return said() ~= ""
		end, ui.text {
			function(): string
				return `· {said()}`
			end,
			literal = true,
			wrap = false,
			color = "$text.tertiary",
		}),
		ui.show(function(): boolean
			return not started()
		end, Icon { name = "lucide-chevron-down", size = 12 }),
	}
	local rows: { any } = {}
	for _, role in ROLES do
		table.insert(rows, Menu.Row {
			id = `threads-edit-role-{dk}-{role}`,
			label = role,
			role = "menuitemradio",
			checked = function(): boolean
				local s = now()
				return s ~= nil and s.role == role
			end,
			trail = {
				ui.text {
					function(): string
						return route_word(role) or ""
					end,
					literal = true,
					wrap = false,
					text_size = ui.raw(11.5, "the mockup's role menu"),
					color = "$text.tertiary",
				},
			},
			on_click = function()
				open:set(false)
				change_step(chat, key, function(s)
					s.role = role
				end)
			end,
		})
	end
	local default_row = Menu.Row {
		id = `threads-edit-model-{dk}-default`,
		label = locale.s("chat.threads.edit.default_model"),
		role = "menuitemradio",
		checked = function(): boolean
			local s = now()
			return s ~= nil and s.target == nil
		end,
		trail = {
			ui.text {
				function(): string
					local v = default_model(chat, now())
					return if v then model_word(nil, v) or "" else ""
				end,
				literal = true,
				wrap = false,
				text_size = ui.raw(11.5, "the mockup's role menu"),
				color = "$text.tertiary",
			},
		},
		on_click = function()
			open:set(false)
			ui.batch(function()
				pick.model:set(nil)
				pick.effort:set(nil)
			end)
			change_step(chat, key, function(s)
				s.target = nil
			end)
		end,
	}
	return ui.menu(Menu.panel {
		open = open,
		anchor = anchor,
		placement = { side = "bottom", align = "start", offset = 4 },
		w = 240,
		Menu.Group(rows),
		Menu.Rule(),
		Menu.Group { default_row },
	})
end

local function model_chip(chat: string, key: string, now: () -> any, pick: { model: State<string?>, effort: State<string?> }): Node
	local store = require("@app/screens/chat/store") :: any
	local function shown(): string?
		return pick.model:get() or default_model(chat, now())
	end
	local primed = false
	ui.effect(function()
		local m, e = pick.model:get(), pick.effort:get()
		if not primed then
			primed = true
			return
		end
		local v = m or (if e then default_model(chat, now()) else nil)
		local chosen = if v then { harness = string.match(v, "^([^/]+)/") or v, model = v, effort = e } else nil
		local s = now()
		if s and not same_pick(s.target, chosen) then
			change_step(chat, key, function(x)
				x.target = chosen
			end)
		end
	end)
	return ds.ModelPicker {
		model = pick.model,
		effort = pick.effort,
		harnesses = function(): { any }
			local c: any = store.catalog:get()
			return c.tabs or c.harnesses or {}
		end,
		models = function(): { any }
			return store.catalog:get().models or {}
		end,
		default_model = function(): string?
			local s = now()
			return if s and s.target and not s.target.model then nil else default_model(chat, s)
		end,
		model_label = function(): string?
			local v = shown()
			if v then
				return string.match(v, "^[^/]+/(.+)$") or v
			end
			local s = now()
			return if s and s.target then Transcript.harness_name(s.target.harness) else nil
		end,
		looking = function(): boolean
			return store.catalog:get().complete ~= true
		end,
		label = locale.s("chat.threads.edit.model", { title = (now() or {}).title or "" }),
		tone = "chip",
		placement = { side = "bottom", align = "start", offset = 4 },
	}
end

local StepRow = ui.component(function(props: { chat: string, key: string, number: () -> number }): Node
	local chat, key = props.chat, props.key
	local dk = dom_id(key)
	local function find(d: any): any
		if d then
			for _, s in d.steps do
				if s.key == key then
					return s
				end
			end
		end
		return nil
	end
	local function now(): any
		return find(drafts:get()[chat])
	end
	local first = find(drafts:peek()[chat]) or {}
	local title = ui.use_state(first.title or "")
	local spec = ui.use_state(first.spec or "")
	ui.effect(function()
		local v = title:get()
		local s = find(drafts:peek()[chat])
		if s and s.title ~= v then
			change_step(chat, key, function(x)
				x.title = v
			end)
		end
	end)
	ui.effect(function()
		local v = spec:get()
		local s = find(drafts:peek()[chat])
		if s and s.spec ~= v then
			change_step(chat, key, function(x)
				x.spec = v
			end)
		end
	end)
	local locked = first.locked == true
	local movable = not locked and not first.fixed
	local pick = {
		model = ui.use_state(if first.target then first.target.model else nil),
		effort = ui.use_state(if first.target then first.target.effort else nil),
	}
	local hovered = ui.use_state(false)
	local function open(): boolean
		local s = now()
		return s ~= nil and s.open == true
	end
	local function name(): string
		local s = now()
		return if s and trim(s.title) ~= "" then trim(s.title) else locale.s("chat.threads.edit.title_placeholder")
	end
	local lead: Node
	if locked then
		lead = ui.div { w = 16, shrink = 0, items = "center", tooltip = locale.s("chat.threads.edit.started"), M.state_icon(first.state or "working", 14) }
	elseif movable then
		lead = ui.div {
			id = `threads-edit-grip-{dk}`,
			class = "threads-edit-grip",
			label = locale.t("chat.threads.edit.drag"),
			w = 16,
			h = 24,
			shrink = 0,
			items = "center",
			justify = "center",
			color = function(): string
				return if hovered:get() or dragging:get() == key then "$text.secondary" else "$text.tertiary"
			end,
			cursor = function(): string
				return if dragging:get() == key then "grabbing" else "grab"
			end,
			on_drag = function(): any
				dragging:set(key)
				return { plan_step = key, plan_chat = chat }
			end,
			drag_preview = function(): Node
				local card: { [any]: any } = {
					w = 280,
					h = 36,
					px = "$space.3",
					gap = "$space.2",
					items = "center",
					rounded = "$radius.lg",
					color = "$text.primary",
					Icon { name = "grip", size = 14 },
					ui.text { name(), literal = true, grow = 1, wrap = false, truncate = true },
				}
				Glass.style(card, "menu")
				return ui.row(card)
			end,
			on_drag_end = function()
				dragging:set(nil)
			end,
			Icon { name = "grip", size = 14 },
		}
	else
		lead = ui.div { w = 16, shrink = 0 }
	end
	return ui.column {
		id = `threads-edit-step-{dk}`,
		class = if locked then "threads-edit-step threads-edit-step-locked" else "threads-edit-step",
		w_full = true,
		px = ui.raw(6, "the mockup's editor row"),
		py = ui.raw(6, "the mockup's editor row"),
		gap = ui.raw(4, "the mockup's editor row"),
		rounded = "$zeron.corner.10",
		bg = function(): string
			return if open() then "$hover" else "#00000000"
		end,
		opacity = function(): number
			return if dragging:get() == key then 0.35 else 1
		end,
		on_hover = function(inside: boolean)
			hovered:set(inside)
		end,
		drop_when = function(payload: any): boolean
			return movable and type(payload) == "table" and payload.plan_chat == chat and payload.plan_step ~= nil and payload.plan_step ~= key
		end,
		on_drag_over = function(payload: any, e: any)
			local d = drafts:peek()[chat]
			if not d then
				return
			end
			local from, here = nil, nil
			for i, s in d.steps do
				if s.key == payload.plan_step then
					from = i
				elseif s.key == key then
					here = i
				end
			end
			if not from or not here then
				return
			end
			local past_middle = e.local_y > e.h / 2
			if (from < here and past_middle) or (from > here and not past_middle) then
				move_step(chat, payload.plan_step, key)
			end
		end,
		on_drop = function(_payload: any) end,
		on_key = function(e: any): boolean?
			if movable and e.alt and (e.key == "ArrowUp" or e.key == "ArrowDown") then
				nudge(chat, key, if e.key == "ArrowUp" then -1 else 1)
				return true
			end
			return nil
		end,
		ui.row {
			w_full = true,
			items = "center",
			gap = ui.raw(6, "the mockup's editor row"),
			lead,
			ui.text {
				function(): string
					return tostring(props.number())
				end,
				min_w = 14,
				shrink = 0,
				tabular = true,
				text_size = ui.raw(12, "the mockup's editor row"),
				color = "$text.tertiary",
				wrap = false,
			},
			ui.div {
				grow = 1,
				min_w = 0,
				ds.TextField {
					value = title,
					size = "sm",
					w_full = true,
					name = function(): string
						return locale.s("chat.threads.edit.title_name", { n = props.number() })
					end,
					placeholder = locale.t("chat.threads.edit.title_placeholder"),
					autofocus = first.id == nil,
					error = function(): string?
						local s = now()
						return if s and s.id and trim(s.title) == "" then locale.s("chat.threads.edit.bad") else nil
					end,
				},
			},
			ui.div {
				shrink = 0,
				rotate = function(): number
					return if open() then 180 else 0
				end,
				IconButton {
					id = `threads-edit-spec-{dk}`,
					icon = "lucide-chevron-down",
					label = function(): string
						return locale.s("chat.threads.edit.spec_toggle", { n = props.number() })
					end :: any,
					size = "sm",
					tone = "quiet",
					on_click = function()
						change_step(chat, key, function(s)
							s.open = not s.open
						end)
					end,
				},
			},
			if locked
				then ui.div { w = 28, shrink = 0 }
				else IconButton {
					id = `threads-edit-remove-{dk}`,
					icon = "close",
					label = function(): string
						return locale.s("chat.threads.edit.remove", { n = props.number() })
					end :: any,
					size = "sm",
					tone = "quiet",
					on_click = function()
						change(chat, function(d)
							for i, s in d.steps do
								if s.key == key then
									table.remove(d.steps, i)
									if s.id then
										table.insert(d.removed, s.id)
									end
									break
								end
							end
						end)
					end,
				},
		},
		ui.row {
			pl = ui.raw(42, "the mockup's editor row"),
			items = "center",
			role_menu(chat, key, now, pick),
			if locked
				then nil
				else ui.show(function(): boolean
					local s = now()
					local r = if s then live_row(chat, s.id) else nil
					return not (r and r.locked == true)
				end, model_chip(chat, key, now, pick)),
		},
		ui.show(
			open,
			ui.column {
				w_full = true,
				pl = ui.raw(42, "the mockup's editor row"),
				pr = ui.raw(6, "the mockup's editor row"),
				gap = ui.raw(6, "the mockup's editor row"),
				ds.TextArea {
					value = spec,
					w_full = true,
					rows = 2,
					max_rows = 10,
					size = "sm",
					name = function(): string
						return locale.s("chat.threads.edit.spec_name", { n = props.number() })
					end,
					placeholder = locale.t("chat.threads.edit.spec_placeholder"),
				},
				if locked
					then ui.text { locale.t("chat.threads.edit.locked"), id = `threads-edit-locked-{dk}`, wrap = true, text_size = ui.raw(11.5, "the mockup's editor row"), color = "$text.tertiary" }
					else nil,
			}
		),
	}
end)

local function Foot(chat: string): Node
	local function counts(): (number, boolean)
		local d = drafts:get()[chat]
		if not d then
			return 0, false
		end
		return M.changes(d)
	end
	return ui.presence(function(): string
		local d = drafts:get()[chat]
		return if d and d.confirm then "confirm" else "edit"
	end, function(which: string): Node
		local row: { any } = {
			id = "threads-edit-foot",
			w_full = true,
			h = ui.raw(48, "the mockup's editor foot"),
			shrink = 0,
			px = ui.raw(14, "the mockup's editor foot"),
			gap = ui.raw(6, "the mockup's editor foot"),
			items = "center",
			border = 1,
			border_sides = { 1, 0, 0, 0 },
			border_color = "$zeron.divider.subtle",
			text_size = ui.raw(12.5, "the mockup's editor foot"),
		}
		if which == "confirm" then
			table.insert(row, ui.text {
				function(): string
					return locale.s("chat.threads.edit.discard_ask", { n = (counts()) })
				end,
				id = "threads-edit-discard-ask",
				grow = 1,
				wrap = false,
				color = "$warning",
			})
			table.insert(row, ds.Button {
				locale.t("chat.threads.edit.keep"),
				id = "threads-edit-keep",
				tone = "secondary",
				size = "sm",
				on_click = function()
					change(chat, function(d)
						d.confirm = false
					end)
				end,
			})
			table.insert(row, ds.Button {
				locale.t("chat.threads.edit.discard"),
				id = "threads-edit-discard",
				tone = "ghost",
				size = "sm",
				color = "$danger",
				on_click = function()
					close_editor(chat)
				end,
			})
			return ui.row(row)
		end
		table.insert(row, ui.text {
			function(): string
				local n, bad = counts()
				return if bad then locale.s("chat.threads.edit.bad") elseif n > 0 then locale.s("chat.threads.edit.count", { n = n }) else locale.s("chat.threads.edit.none")
			end,
			id = "threads-edit-count",
			grow = 1,
			wrap = false,
			color = "$text.secondary",
		})
		table.insert(row, ds.Button {
			locale.t("chat.threads.edit.cancel"),
			id = "threads-edit-cancel",
			tone = "ghost",
			size = "sm",
			on_click = function()
				leave(chat)
			end,
		})
		table.insert(row, ds.Button {
			locale.t("chat.threads.edit.save"),
			id = "threads-edit-save",
			size = "sm",
			disabled = function(): boolean
				local n, bad = counts()
				return n == 0 or bad
			end,
			busy = function(): boolean
				local d = drafts:get()[chat]
				return d ~= nil and d.saving == true
			end,
			on_click = function()
				save(chat)
			end,
		})
		return ui.row(row)
	end, { w_full = true, shrink = 0 })
end

local Editor = ui.component(function(props: { chat: string }): Node
	local chat = props.chat
	if not drafts:peek()[chat] then
		local all = table.clone(drafts:peek())
		all[chat] = new_draft(chat)
		drafts:set(all)
	end
	load_routes()
	local d0 = drafts:peek()[chat]
	local overview = ui.use_state(if d0 then d0.overview else "")
	ui.effect(function()
		local v = overview:get()
		local d = drafts:peek()[chat]
		if d and d.overview ~= v then
			change(chat, function(x)
				x.overview = v
			end)
		end
	end)
	local keys = ui.computed(function(): { string }
		local out: { string } = {}
		local d = drafts:get()[chat]
		for _, s in (if d then d.steps else {}) do
			table.insert(out, s.key)
		end
		return out
	end)
	local function number_of(key: string): () -> number
		return function(): number
			return table.find(keys:get(), key) or 0
		end
	end
	return ui.column {
		id = "threads-edit",
		w_full = true,
		grow = 1,
		min_h = 0,
		ui.row {
			w_full = true,
			h = ui.raw(36, "the mockup's list head"),
			shrink = 0,
			px = ui.raw(6, "the mockup's thread head"),
			gap = "$space.1",
			items = "center",
			border = 1,
			border_sides = { 0, 0, 1, 0 },
			border_color = "$zeron.divider.subtle",
			ui.button {
				id = "threads-edit-back",
				label = locale.t("chat.threads.back"),
				bg = "#00000000",
				h = 24,
				pl = ui.raw(2, "the mockup's back"),
				pr = ui.raw(6, "the mockup's back"),
				gap = ui.raw(4, "the mockup's back"),
				items = "center",
				rounded = "$radius.sm",
				text_size = ui.raw(12.5, "the mockup's back"),
				color = "$text.secondary",
				hover = { bg = "$hover", color = "$text.primary" },
				on_click = function()
					leave(chat)
				end,
				Icon { name = "alt-arrow-left", size = 14 },
				ui.text { locale.t("panel.tab.threads"), wrap = false },
			},
			ui.text { locale.t("chat.threads.edit.head"), grow = 1, weight = "$font.weight.semibold", text_size = ui.raw(13.5, "the mockup's editor head"), wrap = false },
			IconButton {
				id = "threads-edit-close",
				icon = "close",
				label = locale.s("chat.threads.edit.close"),
				size = "sm",
				tone = "quiet",
				on_click = function()
					leave(chat)
				end,
			},
		},
		ui.scroll {
			w_full = true,
			grow = 1,
			min_h = 0,
			ui.column {
				w_full = true,
				px = ui.raw(12, "the mockup's editor"),
				pb = ui.raw(16, "the mockup's editor"),
				caps("chat.threads.edit.overview"),
				ds.TextArea { value = overview, w_full = true, rows = 2, max_rows = 8, size = "sm", name = locale.t("chat.threads.edit.overview") },
				caps("chat.threads.edit.steps"),
				ui.each(keys, function(key: string): Node
					return StepRow { chat = chat, key = key, number = number_of(key) }
				end, {
					key = function(key: string): string
						return key
					end,
					w_full = true,
					gap = ui.raw(2, "the mockup's editor rows"),
				}),
				ui.button {
					id = "threads-edit-add",
					label = locale.t("chat.threads.edit.add"),
					mt = ui.raw(8, "the mockup's add step"),
					w_full = true,
					h = ui.raw(36, "the mockup's add step"),
					px = ui.raw(12, "the mockup's add step"),
					gap = ui.raw(6, "the mockup's add step"),
					items = "center",
					rounded = "$zeron.corner.10",
					border = 1,
					border_color = "$border.subtle",
					bg = "#00000000",
					color = "$text.secondary",
					hover = { bg = "$hover", color = "$text.primary" },
					on_click = function()
						change(chat, function(d)
							d.added += 1
							table.insert(d.steps, { key = `new-{d.added}`, title = "", spec = "", role = "worker", locked = false, fixed = false, open = false })
						end)
					end,
					Icon { name = "plus", size = 14 },
					ui.text { locale.t("chat.threads.edit.add"), wrap = false },
				},
			},
		},
		Foot(chat),
	}
end)

-- The Working pill's card when a few threads run at once: each opens straight in the Threads tab.
function M.Menu(props: { chat: string?, close: () -> () }): Node
	local chat = props.chat
	local rows = ui.computed(function(): { any }
		return M.working_rows(chat)
	end)
	return ui.column {
		id = "threads-menu",
		w_full = true,
		Menu.Group {
			Menu.Heading {
				function(): string
					return locale.s("chat.threads.menu_head", { n = #rows:get() })
				end,
				first = true,
			},
			ui.each(rows, function(r: any): Node
				return Menu.Row {
					id = `threads-menu-{dom_id(M.key_of(r))}`,
					lead = M.state_icon("working", 14),
					label = r.title or "",
					on_click = function()
						props.close()
						if r.chat and r.kind == "peer" then
							lanes.open_thread(r.chat)
						elseif r.chat then
							M.open(chat, r.chat)
						else
							M.focus(chat, "working")
						end
					end,
					trail = {
						ui.text {
							if r.updated then status.ago(status.since(r.updated)) else "",
							shrink = 0,
							wrap = false,
							text_size = ui.raw(11.5, "the mockup's pill menu"),
							color = "$text.tertiary",
						},
					},
				}
			end, {
				key = function(r: any): string
					return M.key_of(r)
				end,
				w_full = true,
				gap = "$zeron.list.gap",
			}),
		},
		Menu.Rule {},
		Menu.Group {
			Menu.Row {
				id = "threads-menu-all",
				icon = "chat-round-line",
				label = locale.t("chat.threads.show_all"),
				on_click = function()
					props.close()
					M.focus(chat, "working")
				end,
			},
		},
	}
end

M.Tab = ui.component(function(props: { tab: any, panel_key: string }): Node
	local ctx: Ctx = { session = props.tab.chat or "", key = props.panel_key, tab = props.tab.id }
	mount(ctx.session)
	return ui.presence(function(): string
		for _, t in state.of(ctx.key).tabs do
			if t.id == ctx.tab then
				local entry = if t.editing or t.history then M.of(ctx.session) else nil
				local plan = entry and entry.plan
				if t.editing and plan then
					return "\0edit"
				elseif t.thread then
					return t.thread
				end
				return if t.history and closed_of(plan) > 0 then "\0history" else ""
			end
		end
		return ""
	end, function(thread: string): Node
		if thread == "" then
			return List(ctx)
		elseif thread == "\0edit" then
			return Editor { chat = ctx.session }
		elseif thread == "\0history" then
			return History { ctx = ctx }
		end
		return ThreadView { ctx = ctx, thread = thread }
	end, { w_full = true, grow = 1, min_h = 0 })
end)

return M
