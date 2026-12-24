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
local control = require("@ds/control")
local locale = require("@ds/locale")
local status = require("@ds/status")
local motion = require("@ds/motion")
local sessions = require("@account/sessions")
local lanes = require("@app/screens/chat/lanes")
local state = require("@app/screens/panel/state")

local M = {}

local published = ui.shared("chat.threads", {} :: { [string]: any })
local waiting = ui.shared("chat.waiting", {} :: { any })
local folds = ui.state("chat_threads_folds", {} :: { [string]: boolean })
type Mode = { find: boolean?, picked: { [string]: boolean }? }
local modes = ui.state("chat_threads_modes", {} :: { [string]: Mode })
local find_text = ui.state("chat_threads_find", "")
local NONE: Mode = {}
local overview_open = ui.state("chat_threads_overview", {} :: { [string]: boolean })
local drafts = ui.state("chat_threads_drafts", {} :: { [string]: any })
local routes = ui.state("chat_threads_routes", nil :: any)

local ROLES = { "worker", "design", "validator", "research", "general" }

-- The list's groups in their order, and those whose rows can go to Archived.
local ORDER = { "waiting", "review", "stopped", "working", "planned", "watching", "yours" }
local GOES: { [string]: boolean } = { review = true, stopped = true }
local CAP = 20
local KID_CAP = 10
local ARCHIVED_CAP = 50
local LINE_H = 26
local INDENT = 33
M.MENU_MAX = 6
function M.of(chat: string?): any
	return if chat then published:get()[chat] else nil
end

function M.rows(chat: string?): { any }
	local entry = M.of(chat)
	return if entry and entry.rows then entry.rows else {}
end

-- The row's group in the list, or nil for one listed in Archived. The core says it, as it lists the rows
-- (`zeron_proto::threads`): every app shows the same list, so no grouping is worked out here.
function M.group_of(r: any): string?
	return r.group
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
		if r.state == "working" and not r.archived then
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

function M.focus(session: string?)
	if not session then
		return
	end
	M.open(session)
	local k, id = tab_of(session)
	if k and id then
		state.patch(k, id, { thread = false, archived = false })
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

function M.focused(session: string?): boolean
	return session ~= nil and M.shown(session) and M.thread_shown(session) == nil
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
		return status.StatusIcon { kind = "input", size = size }
	elseif st == "cancelled" then
		return ui.div { shrink = 0, color = "$text.tertiary", Icon { name = "close-circle", size = size } }
	elseif st == "planned" then
		return ui.div { shrink = 0, color = "$text.tertiary", Icon { name = "status-working", size = size } }
	elseif st == "unseen" or st == "seen" then
		return ui.div {
			shrink = 0,
			w = size,
			h = size,
			items = "center",
			justify = "center",
			ui.div { w = 8, h = 8, rounded = "$radius.full", bg = if st == "unseen" then "$success" else nil, border = if st == "seen" then 1.4 else nil, border_color = if st == "seen" then "$text.tertiary" else nil },
		}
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


local MOVE_MS = (motion.LIST :: any).duration
local EASE = (motion.LIST :: any).ease

function M.key_of(row: any): string
	return if row.step then `step:{row.step}` else row.key
end

local function selecting(chat: string): boolean
	return (modes:get()[chat] or NONE).picked ~= nil
end

local function is_picked(chat: string, key: string): boolean
	local mine = (modes:get()[chat] or NONE).picked
	return mine ~= nil and mine[key] == true
end

local function set_mode(chat: string, mode: Mode?)
	if mode and mode.find then
		find_text:set("")
	end
	modes:set_key(chat, mode)
end

local function pick(chat: string, keys: { string }, on: boolean)
	local mine = table.clone((modes:peek()[chat] or NONE).picked or {})
	for _, k in keys do
		mine[k] = if on then true else nil
	end
	set_mode(chat, { picked = mine })
end

type Item = { key: string, group: string, title: string, rows: { any }, gone: { any }, batch: boolean, at: number? }

local function build_items(entry: any): { [string]: { Item } }
	local rows: { [string]: any } = {}
	for _, list in { entry.rows, entry.yours or {} } do
		for _, r in list do
			rows[M.key_of(r)] = r
		end
	end
	local gone: { [string]: any } = {}
	for _, a in entry.archived or {} do
		gone[a.chat] = a
	end
	local by: { [string]: { Item } } = {}
	for _, section in entry.sections or {} do
		local list: { Item } = {}
		for _, it in section.items do
			local item: Item = { key = it.key, group = section.group, title = it.title, rows = {}, gone = {}, batch = it.batch, at = it.at }
			for _, k in it.rows do
				table.insert(item.rows, rows[k])
			end
			for _, k in it.gone do
				table.insert(item.gone, rows[k] or gone[k])
			end
			table.insert(list, item)
		end
		by[section.group] = list
	end
	return by
end

local built: { [string]: { entry: any, items: { [string]: { Item } } } } = {}

local function items_of(chat: string): { [string]: { Item } }
	local entry = M.of(chat)
	if not entry then
		built[chat] = nil
		return {}
	end
	local hit = built[chat]
	if hit and hit.entry == entry then
		return hit.items
	end
	local items = build_items(entry)
	built[chat] = { entry = entry, items = items }
	return items
end

-- How many rows the list shows (a batch is one).
function M.count(chat: string?): number
	local n = 0
	for _, list in (if chat then items_of(chat) else {}) do
		n += #list
	end
	return n
end

local function matching(chat: string): { [string]: { Item } }
	local all = items_of(chat)
	if not (modes:get()[chat] or NONE).find then
		return all
	end
	local needle = string.lower(find_text:get())
	local out: { [string]: { Item } } = {}
	for g, list in all do
		for _, it in list do
			if string.find(string.lower(it.title), needle, 1, true) then
				out[g] = out[g] or {}
				table.insert(out[g], it)
			end
		end
	end
	return out
end

local function pickable(chat: string, group: string?): { Item }
	local all = items_of(chat)
	local out: { Item } = {}
	for _, g in ORDER do
		if GOES[g] and (group == nil or group == g) then
			for _, it in all[g] or {} do
				table.insert(out, it)
			end
		end
	end
	return out
end

local function keys_of(list: { Item }): { string }
	local out: { string } = {}
	for _, it in list do
		table.insert(out, it.key)
	end
	return out
end

local function all_picked(chat: string, list: { Item }): boolean
	for _, it in list do
		if not is_picked(chat, it.key) then
			return false
		end
	end
	return #list > 0
end

-- One that can go to Archived now: the person's own goes too, once it isn't at work.
local function leaves(it: Item): boolean
	return GOES[it.group] == true or (it.group == "yours" and it.rows[1].state ~= "working")
end

local function put_away(chat: string, list: { Item })
	local chats: { string } = {}
	local steps: { string } = {}
	for _, it in list do
		for _, r in it.rows do
			if r.chat and (GOES[M.group_of(r) or ""] or leaves(it)) then
				table.insert(chats, r.chat)
				if r.step and r.state == "readyForReview" then
					table.insert(steps, r.step)
					call("threads.mark", { step = r.step, state = "done" })
				end
			end
		end
	end
	if selecting(chat) then
		set_mode(chat, nil)
	end
	if #chats == 0 then
		return
	end
	sessions.archive_all(chats, function(n: number)
		ds.toast.show { title = locale.s("shell.sidebar.notice.archive_failed", { n = n }), tone = "danger" }
	end)
	ds.toast.show {
		title = locale.s("shell.sidebar.notice.archived", { n = #chats }),
		duration = 6000,
		action = { label = locale.s("shell.updates.undo"), run = "threads.bring_back", value = { chats = chats, steps = steps } },
	}
end
ds.toast.action("threads.bring_back", function(was: { chats: { string }, steps: { string } })
	for _, id in was.chats do
		sessions.unarchive(id)
	end
	for _, id in was.steps do
		call("threads.mark", { step = id, state = "open" })
	end
end)

local function sentence(it: Item): string
	local r = it.rows[1]
	for _, m in it.rows do
		if m.kept and it.group == "review" then
			return locale.s("chat.threads.kept", { why = m.kept })
		end
	end
	if not it.batch then
		local line = r.line or ""
		if it.group == "waiting" then
			return M.question(r.chat) or line
		elseif it.group == "yours" then
			local from = locale.s(`chat.threads.from.{r.origin}`)
			return if r.in_sidebar then locale.s("chat.threads.in_sidebar", { from = from }) else from
		elseif it.group == "watching" then
			return tag_of(r) or ""
		elseif r.reading then
			return locale.s("chat.threads.reading")
		elseif r.cut_off then
			return if line ~= "" then locale.s("chat.threads.cut_off", { line = line }) else locale.s("chat.threads.cut_off_bare")
		end
		return Transcript.working_line(r) or line
	end
	local running: any, failed_row: any = nil, nil
	local failed_n, cut, done = 0, 0, #it.gone
	for _, m in it.rows do
		if m.state == "working" then
			running = if not running or (m.activity_at or 0) > (running.activity_at or 0) then m else running
		elseif m.state == "failed" or m.cut_off then
			failed_row = failed_row or m
			if m.cut_off then
				cut += 1
			else
				failed_n += 1
			end
		else
			done += 1
		end
	end
	local total = #it.rows + #it.gone
	local said: { string } = {}
	if it.group == "working" then
		table.insert(said, locale.s("chat.threads.batch.some", { done = done, total = total }))
	elseif it.group == "review" then
		table.insert(said, locale.s("chat.threads.batch.all", { n = total }))
	end
	if failed_n > 0 then
		table.insert(said, locale.s("chat.threads.batch.failed", { n = failed_n }))
	end
	if cut > 0 then
		table.insert(said, locale.s("chat.threads.batch.cut_off", { n = cut }))
	end
	local last = if running then Transcript.working_line(running) or running.title elseif failed_row then failed_row.line else nil
	if last and last ~= "" then
		table.insert(said, last)
	end
	return table.concat(said, " · ")
end

local function time_of(it: Item): string
	local r = it.rows[1]
	local at = if it.group == "working" and not it.batch and not r.reading then r.turn_started_at or it.at else it.at
	return if at and it.group ~= "planned" then status.ago(status.since(at)) else ""
end

local function glyph_of(it: Item): string
	if it.group == "yours" then
		local st = it.rows[1].state
		return if st == "working" or st == "failed" then st elseif it.rows[1].unseen then "unseen" else "seen"
	end
	if it.group == "working" and not it.rows[1].reading then
		return if not it.batch and Transcript.quiet(it.rows[1]) then "quiet" else "working"
	elseif it.group == "stopped" then
		return "failed"
	elseif it.batch then
		return if it.group == "working" then "working" else "readyForReview"
	end
	return it.rows[1].state
end

local function Fold(open: any, body: () -> Node): Node
	return ui.column {
		w_full = true,
		overflow = "hidden",
		layout = "height",
		layout_clip = true,
		layout_duration = if motion.reduced_now() then 0 else MOVE_MS,
		layout_ease = EASE,
		ui.presence(function(): string?
			return if open:get() then "open" else nil
		end, body, { w_full = true, exit = { opacity = 0, duration = motion.FADE } }),
	}
end

local function MoreButton(id: string, left: () -> number, pl: number, on_click: () -> (), less: (() -> boolean)?): Node
	local function words(): string
		return if left() > 0 then locale.s("chat.threads.show_more", { n = math.min(CAP, left()) }) else locale.s("chat.threads.show_less")
	end
	return ui.show(
		function(): boolean
			return left() > 0 or (less ~= nil and less())
		end,
		ui.button {
			id = id,
			class = "threads-more-rows",
			label = words,
			bg = "#00000000",
			h = LINE_H,
			px = 0,
			pl = ui.raw(pl, "under the rows' titles"),
			items = "center",
			text_size = ui.raw(12.5, "the mockup's thread line"),
			color = "$text.secondary",
			hover = { color = "$text.primary" },
			on_click = on_click,
			ui.text { words, wrap = false },
		}
	)
end

local DOT: { [string]: string } = { working = "$accent", stopped = "$danger", review = "$success" }

-- A batch's threads, unfolded: the ones still here, the running ones first, then the archived.
local BatchLines = ui.component(function(props: { ctx: Ctx, now: () -> Item }): Node
	local ctx = props.ctx
	local cap = ui.use_state(KID_CAP)
	local all = ui.computed(function(): { any }
		local it = props.now()
		local out: { any } = {}
		for _, g in { "working", "stopped", "review" } do
			for _, r in it.rows do
				if M.group_of(r) == g then
					table.insert(out, { chat = r.chat, title = r.title, dot = if r.reading then DOT.review else DOT[g] })
				end
			end
		end
		for _, a in it.gone do
			table.insert(out, { chat = a.chat, title = a.title, dot = DOT.review })
		end
		return out
	end)
	local shown = ui.computed(function(): { any }
		return table.move(all:get(), 1, math.min(#all:get(), cap:get()), 1, {})
	end)
	return ui.column {
		w_full = true,
		ui.each(shown, function(r: any): Node
			return ui.button {
				class = "threads-batch-line",
				label = r.title,
				w_full = true,
				h = LINE_H,
				px = 0,
				pl = ui.raw(INDENT, "under the rows' titles"),
				pr = ui.raw(6, "the mockup's row"),
				gap = "$space.2",
				items = "center",
				rounded = "$zeron.corner.7",
				bg = "#00000000",
				text_size = ui.raw(12.5, "the mockup's thread line"),
				color = "$text.secondary",
				hover = { bg = "$hover", color = "$text.primary" },
				on_click = function()
					if r.chat then
						state.patch(ctx.key, ctx.tab, { thread = r.chat })
					end
				end,
				ui.div { w = 6, h = 6, shrink = 0, rounded = "$radius.full", bg = r.dot },
				FadeText { r.title, literal = true, grow = 1, min_w = 0 },
			}
		end, {
			key = function(r: any): string
				return `{r.chat or r.title}\0{r.dot}`
			end,
			w_full = true,
		}),
		MoreButton("threads-batch-more", function(): number
			return #all:get() - cap:get()
		end, INDENT, function()
			cap:set(cap:peek() + CAP)
		end),
	}
end)

local CHANGE_ICONS = { takeOver = "user-rounded", keep = "split-columns", putBack = "split-columns", handOver = "lucide-list-tree" }

local function entries(ctx: Ctx, it: Item): { any }
	local out: { any } = {}
	local marks: { any } = {}
	local row = it.rows[1]
	local function add(list: { any }, label: string, icon: string, act: () -> ())
		table.insert(list, { label = label, icon = icon, on_select = act })
	end
	if not it.batch and row.chat then
		add(out, locale.s("chat.threads.menu.open"), "chat-round-line", function()
			open_row(ctx, row)
		end)
		for _, change in row.changes or {} do
			add(out, locale.s(`chat.threads.menu.{change}`), CHANGE_ICONS[change], function()
				if change == "keep" then
					local req: any = require
					req("@app/screens/shell/sidebar").unfold(ctx.session)
				end
				call("threads.change", { chat = row.chat, change = change })
			end)
		end
		if not row.read_only and (row.state == "working" or row.state == "waitingOnYou") then
			add(out, locale.s("chat.threads.menu.stop"), "stop", function()
				settled(sessions.stop(row.chat))
			end)
		end
	end
	if leaves(it) then
		add(out, locale.s("common.archive"), "lucide-archive", function()
			put_away(ctx.session, { it })
		end)
	end
	if not it.batch and row.step then
		local function mark(st: string): () -> ()
			return function()
				call("threads.mark", { step = row.step, state = st })
			end
		end
		add(marks, locale.s("chat.threads.menu.done"), "status-done", mark("done"))
		add(marks, locale.s("chat.threads.menu.skip"), "arrow-right", mark("skipped"))
		if row.chat and row.state ~= "working" then
			add(marks, locale.s("chat.threads.menu.retry"), "restart", function()
				call("threads.retry", { step = row.step })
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

local ItemView = ui.component(function(props: { ctx: Ctx, now: () -> Item }): Node
	local ctx, now = props.ctx, props.now
	local chat = ctx.session
	local first = now()
	local key, batch = first.key, first.batch
	local dk = dom_id(key)
	local hovered = ui.use_state(false)
	local menu_open = ui.use_state(false)
	local menu_at: ((x: number, y: number) -> boolean)? = nil
	local more_ref = ui.ref()
	local reduced = motion.reduced_now()
	local function cornered(): boolean
		return (hovered:get() or menu_open:get()) and not selecting(chat) and (not batch or leaves(now()))
	end
	local open = ui.computed(function(): boolean
		return folds:get()[`{chat}:{key}`] == true
	end)
	local function goes(): boolean
		return GOES[now().group] == true
	end
	local line = ui.computed(function(): string
		return sentence(now())
	end)
	local function branch(): string?
		local it = now()
		return if GOES[it.group] and not batch then it.rows[1].branch else nil
	end
	local function toggle()
		folds:set_key(`{chat}:{key}`, if open:peek() then nil else true)
	end
	local function press()
		local it = now()
		if selecting(chat) then
			if goes() then
				pick(chat, { key }, not is_picked(chat, key))
			end
		elseif batch then
			toggle()
		else
			open_row(ctx, it.rows[1])
		end
	end
	local hook = {
		mt = ui.raw(5, "the mockup's hook"),
		gap = ui.raw(5, "the mockup's hook"),
		items = "center",
		text_size = ui.raw(12.5, "the mockup's hook"),
		line_height = ui.raw(17, "the mockup's hook"),
	}
	local body: { any } = {
		grow = 1,
		min_w = 0,
		ui.row {
			w_full = true,
			gap = "$space.2",
			items = "center",
			FadeText {
				function(): string
					return now().title
				end,
				literal = true,
				grow = 1,
				min_w = 0,
				weight = "$font.weight.medium",
				color = function(): string
					return if now().group == "planned" then "$text.secondary" else "$text.primary"
				end,
			},
			ui.text {
				function(): string
					return time_of(now())
				end,
				shrink = 0,
				wrap = false,
				tabular = true,
				text_size = ui.raw(12, "the mockup's row"),
				color = "$text.tertiary",
				opacity = function(): number
					return if cornered() then 0 else 1
				end,
			},
		},
		ui.show(function(): boolean
			return line:get() ~= ""
		end, function(): Node
			return Transcript.LineTip(function(): any
				return now().rows[1]
			end, function(): Node
				return ui.text {
					function(): string
						return line:get()
					end,
					literal = true,
					lines = 2,
					truncate = true,
					mt = ui.raw(1, "the mockup's row"),
					text_size = ui.raw(12.5, "the mockup's row"),
					line_height = ui.raw(17, "the mockup's row"),
					color = "$text.secondary",
				}
			end)
		end),
	}
	if batch then
		table.insert(body, ui.button {
			id = `threads-batch-{dk}`,
			label = function(): string
				local it = now()
				return locale.s("chat.threads.count", { n = #it.rows + #it.gone })
			end,
			expanded = function(): boolean
				return open:get()
			end,
			self = "start",
			p = 0,
			bg = "#00000000",
			mt = hook.mt,
			gap = hook.gap,
			items = "center",
			text_size = hook.text_size,
			line_height = hook.line_height,
			color = "$text.secondary",
			hover = { color = "$text.primary" },
			on_click = toggle,
			ui.text {
				function(): string
					local it = now()
					return locale.s("chat.threads.count", { n = #it.rows + #it.gone })
				end,
				wrap = false,
			},
			ui.div {
				shrink = 0,
				rotate = motion.tween(ui.computed(function(): number
					return if open:get() then 180 else 0
				end), { duration = MOVE_MS, ease = EASE }),
				Icon { name = "lucide-chevron-down", size = 12 },
			},
		})
	else
		table.insert(body, ui.presence(branch, function(name: string): Node
			return ui.row {
				w_full = true,
				min_w = 0,
				mt = hook.mt,
				gap = hook.gap,
				items = "center",
				text_size = hook.text_size,
				line_height = hook.line_height,
				color = "$text.secondary",
				Icon { name = "git-branch", size = 13 },
				ui.text { name, literal = true, wrap = false, truncate = true, min_w = 0 },
			}
		end, { w_full = true }))
	end
	local row = ui.row {
		id = `threads-row-{dk}`,
		class = "threads-row",
		role = "button",
		label = function(): string
			return now().title
		end,
		relative = true,
		w_full = true,
		px = ui.raw(6, "the mockup's row"),
		pt = ui.raw(8, "the mockup's row"),
		pb = ui.raw(9, "the mockup's row"),
		gap = ui.raw(11, "the mockup's row"),
		items = "start",
		rounded = "$zeron.corner.9",
		cursor = if batch or first.rows[1].chat then "pointer" else nil,
		opacity = ui.tween(ui.computed(function(): number
			return if selecting(chat) and not goes() then 0.45 else 1
		end), { duration = motion.FADE }),
		bg = function(): string
			if is_picked(chat, key) then
				return "$zeron.selected.flat.bg"
			end
			return if hovered:get() then "$hover" else "#00000000"
		end,
		on_hover = function(inside: boolean)
			hovered:set(inside)
		end,
		on_click = press,
		ui.show(function(): boolean
			return batch or branch() ~= nil
		end, ui.div {
			absolute = true,
			left = ui.raw(14, "the glyph's middle"),
			top = ui.raw(29, "under the glyph"),
			bottom = ui.raw(17, "the hook's middle"),
			w = 13,
			border = 1,
			border_sides = { 0, 0, 1, 1 },
			corners = { 0, 0, 0, 7 },
			border_color = "$border.strong",
		}),
		ui.div {
			shrink = 0,
			w = 16,
			h = 16,
			mt = ui.raw(1, "the mockup's row"),
			ui.presence(function(): string
				return if selecting(chat) and goes() then "check" else glyph_of(now())
			end, function(kind: string): Node
				if kind == "check" then
					return Checkbox {
						value = function(): boolean
							return is_picked(chat, key)
						end,
						on_change = function(on: boolean)
							pick(chat, { key }, on)
						end,
						name = locale.s("chat.threads.select", { title = first.title }),
					}
				end
				return ui.div {
					class = `threads-row-{kind}`,
					if kind == "quiet" then status.Spinner { size = 16, ink = "$zeron.tone.warning.ink" } else M.state_icon(kind, 16),
				}
			end, {
				shrink = 0,
				enter = if reduced then { opacity = { 0, 1 }, duration = motion.FADE } else { opacity = { from = 0, to = 1, duration = 150 }, scale = { 0.6, 1 }, duration = MOVE_MS, ease = EASE },
				exit = { opacity = 0, duration = motion.FADE },
			}),
		},
		ui.column(body),
		ui.div {
			absolute = true,
			right = ui.raw(4, "the mockup's row"),
			top = ui.raw(5, "the mockup's row"),
			ui.show(cornered, function(): Node
				if not batch then
					return IconButton {
						id = `threads-more-{dk}`,
						ref = more_ref,
						icon = "more-horizontal",
						label = locale.s("tasks.card.more"),
						size = "sm",
						tone = "quiet",
						lit = menu_open,
						on_click = function()
							local el = more_ref:peek()
							if el and menu_at then
								local menu_w = (ui.theme.get("zeron.menu.width") :: number?) or 232
								menu_at((el.x or 0) + (el.width or 0) - menu_w, (el.y or 0) + (el.height or 0) + 4)
							end
						end,
					}
				end
				return IconButton {
					id = `threads-archive-{dk}`,
					icon = "lucide-archive",
					label = locale.s("common.archive"),
					size = "sm",
					tone = "quiet",
					on_click = function()
						put_away(chat, { now() })
					end,
				}
			end),
		},
	}
	local menu = ContextMenu {
		ring = "$radius.lg",
		w_full = true,
		open = menu_open,
		hook = function(at: (x: number, y: number) -> boolean)
			menu_at = at
		end,
		items = function(): { any }?
			local list = entries(ctx, now())
			return if #list > 0 then list else nil
		end,
		row,
	}
	if not batch then
		return menu
	end
	return ui.column {
		w_full = true,
		menu,
		Fold(open, function(): Node
			return BatchLines { ctx = ctx, now = now }
		end),
	}
end)

local function word_button(props: { id: string, words: () -> string, shown: (() -> boolean)?, strong: boolean?, on_click: () -> () }): Node
	return ui.button {
		id = props.id,
		label = props.words,
		shrink = 0,
		bg = "#00000000",
		px = ui.raw(6, "the mockup's text button"),
		py = ui.raw(2, "the mockup's text button"),
		rounded = "$radius.sm",
		text_size = ui.raw(12, "the mockup's text button"),
		color = if props.strong then "$text.primary" else "$text.secondary",
		opacity = if props.shown
			then ui.tween(ui.computed(function(): number
				return if (props.shown :: any)() then 1 else 0
			end), { duration = motion.FADE })
			else nil,
		focus = control.ring,
		hover = { color = "$text.primary", bg = "$hover" },
		on_click = props.on_click,
		ui.text { props.words, wrap = false },
	}
end

-- A search looks through every group, folded or not.
local function is_folded(chat: string, group: string): boolean
	return folds:get()[`{chat}:title:{group}`] == true and not (modes:get()[chat] or NONE).find
end

local GroupTitle = ui.component(function(props: { chat: string, group: string, first: () -> boolean, n: () -> number }): Node
	local chat, group, first, n = props.chat, props.group, props.first, props.n
	local hovered = ui.use_state(false)
	local function words(): string
		return `{locale.s(`chat.threads.group.{group}`)} · {n()}`
	end
	local title: { any } = {
		id = `threads-group-{group}`,
		w_full = true,
		h = ui.raw(28, "the mockup's group title"),
		mt = function(): number
			return if first() then 0 else 12
		end,
		px = ui.raw(6, "the mockup's group title"),
		items = "center",
		justify = "between",
		on_hover = function(inside: boolean)
			hovered:set(inside)
		end,
		ui.button {
			id = `threads-group-{group}-fold`,
			label = words,
			expanded = function(): boolean
				return not is_folded(chat, group)
			end,
			grow = 1,
			h_full = true,
			p = 0,
			gap = ui.raw(5, "the mockup's hook"),
			items = "center",
			justify = "start",
			bg = "#00000000",
			text_size = ui.raw(12.5, "the mockup's group title"),
			color = "$text.secondary",
			focus = control.ring,
			hover = { color = "$text.primary" },
			on_click = function()
				local key = `{chat}:title:{group}`
				if not (modes:peek()[chat] or NONE).find then
					folds:set_key(key, if folds:peek()[key] then nil else true)
				end
			end,
			ui.text { words, wrap = false },
			ui.div {
				shrink = 0,
				color = "$text.tertiary",
				rotate = motion.tween(ui.computed(function(): number
					return if is_folded(chat, group) then -90 else 0
				end), { duration = MOVE_MS, ease = EASE }),
				Icon { name = "lucide-chevron-down", size = 12 },
			},
		},
	}
	if GOES[group] then
		table.insert(title, word_button {
			id = `threads-group-{group}-all`,
			words = function(): string
				if not selecting(chat) then
					return locale.s("chat.threads.archive_all")
				end
				return locale.s(if all_picked(chat, pickable(chat, group)) then "chat.threads.unselect_all" else "chat.threads.select_all")
			end,
			shown = function(): boolean
				return hovered:get() or selecting(chat)
			end,
			on_click = function()
				local list = pickable(chat, group)
				if selecting(chat) then
					pick(chat, keys_of(list), not all_picked(chat, list))
				else
					put_away(chat, list)
				end
			end,
		})
	end
	if group == "yours" then
		table.insert(title, ui.row {
			gap = "$zeron.space.hair",
			IconButton { id = "threads-new", icon = "plus", label = locale.s("chat.threads.new"), tooltip = locale.s("chat.threads.new"), size = "sm", tone = "quiet", on_click = function()
				lanes.new_side_chat(chat)
			end },
			IconButton { id = "threads-fork", icon = "git-branch", label = locale.s("panel.empty.fork"), tooltip = locale.s("panel.empty.fork"), size = "sm", tone = "quiet", on_click = function()
				lanes.fork(chat)
			end },
		})
	end
	return ui.row(title)
end)

local function archived_rows(chat: string): { any }
	local entry = M.of(chat)
	local out: { any } = {}
	if not entry then
		return out
	end
	local step_at: { [string]: string } = {}
	for _, r in entry.rows do
		if r.archived and r.chat and r.step then
			step_at[r.chat] = r.step
		elseif not r.archived and M.group_of(r) == nil then
			table.insert(out, { key = M.key_of(r), chat = r.chat, step = r.step, title = r.title or "", at = r.updated, settled = r.state == "done", tag = tag_of(r), stays = r.state == "cancelled" })
		end
	end
	for _, a in entry.archived or {} do
		table.insert(out, { key = a.chat, chat = a.chat, step = step_at[a.chat], title = a.title, at = a.at, settled = a.settled, archived = true })
	end
	table.sort(out, function(a: any, b: any): boolean
		if a.at ~= b.at then
			return (a.at or 0) > (b.at or 0)
		end
		return a.key < b.key
	end)
	return out
end

local function archived_count(chat: string): number
	local entry = M.of(chat)
	if not entry then
		return 0
	end
	local n = entry.archived_count or 0
	for _, r in entry.rows do
		if not r.archived and M.group_of(r) == nil then
			n += 1
		end
	end
	return n
end

local function bring_back(a: any)
	if a.archived then
		sessions.unarchive(a.chat)
	end
	if a.step then
		call("threads.mark", { step = a.step, state = "open" })
	elseif a.settled then
		settled(sessions.settle(a.chat, false))
	end
end

local function day_of(at: number?): string
	if not at then
		return locale.s("chat.threads.skipped")
	end
	local day = locale.month_day(at)
	if day == locale.month_day(os.time()) then
		return locale.s("chat.threads.day.today")
	elseif day == locale.month_day(os.time() - 86400) then
		return locale.s("chat.threads.day.yesterday")
	end
	return day
end

local ArchivedRow = ui.component(function(props: { ctx: Ctx, a: any }): Node
	local ctx, a = props.ctx, props.a
	local hovered = ui.use_state(false)
	local dk = dom_id(a.key)
	return ui.row {
		id = `threads-archived-{dk}`,
		class = "threads-archived-row",
		role = "button",
		label = a.title,
		w_full = true,
		h = 30,
		px = ui.raw(6, "the mockup's archived row"),
		gap = ui.raw(9, "the mockup's archived row"),
		items = "center",
		rounded = "$zeron.corner.8",
		cursor = if a.chat then "pointer" else "default",
		bg = function(): string
			return if hovered:get() then "$hover" else "#00000000"
		end,
		on_hover = function(inside: boolean)
			hovered:set(inside)
		end,
		on_click = function()
			if a.chat then
				state.patch(ctx.key, ctx.tab, { thread = a.chat })
			end
		end,
		ui.div { shrink = 0, color = "$text.tertiary", Icon { name = "lucide-check", size = 14 } },
		FadeText { a.title, literal = true, grow = 1, min_w = 0 },
		ui.presence(function(): string
			return if hovered:get() and not a.stays then "back" else "time"
		end, function(which: string): Node
			if which == "back" then
				return word_button {
					id = `threads-bring-back-{dk}`,
					words = function(): string
						return locale.s("chat.threads.bring_back")
					end,
					on_click = function()
						bring_back(a)
					end,
				}
			end
			return ui.text { a.tag or (if a.at then status.ago(status.since(a.at)) else ""), literal = true, wrap = false, tabular = true, text_size = ui.raw(12, "the mockup's row"), color = "$text.tertiary" }
		end, { shrink = 0 }),
	}
end)

local function PageHead(props: { back: string, back_label: Label, on_back: () -> (), [number]: any }): Node
	return ui.row {
		w_full = true,
		h = ui.raw(40, "the mockup's page head"),
		shrink = 0,
		px = ui.raw(8, "the mockup's page head"),
		gap = "$space.1",
		items = "center",
		IconButton {
			id = props.back,
			icon = "alt-arrow-left",
			label = props.back_label,
			size = "sm",
			tone = "quiet",
			on_click = props.on_back,
		},
		ui.row { grow = 1, min_w = 0, gap = "$space.2", items = "center", table.unpack(props) },
	}
end

local Archived = ui.component(function(props: { ctx: Ctx }): Node
	local ctx = props.ctx
	local chat = ctx.session
	local cap = ui.use_state(ARCHIVED_CAP)
	local all = ui.computed(function(): { any }
		local rows = archived_rows(chat)
		local needle = if (modes:get()[chat] or NONE).find then string.lower(find_text:get()) else ""
		if needle == "" then
			return rows
		end
		local out: { any } = {}
		for _, a in rows do
			if string.find(string.lower(a.title), needle, 1, true) then
				table.insert(out, a)
			end
		end
		return out
	end)
	local shown = ui.computed(function(): { any }
		local out: { any } = {}
		local day: string? = nil
		for i, a in all:get() do
			if i > cap:get() then
				break
			end
			local d = day_of(a.at)
			if d ~= day then
				day = d
				table.insert(out, { key = `day:{d}`, day = d, first = i == 1 })
			end
			table.insert(out, { key = `{a.key}\0{tostring(a.settled)}`, a = a })
		end
		return out
	end)
	return ui.column {
		id = "threads-archived-page",
		w_full = true,
		grow = 1,
		min_h = 0,
		PageHead {
			back = "threads-archived-back",
			back_label = locale.t("chat.threads.back"),
			on_back = function()
				state.patch(ctx.key, ctx.tab, { archived = false })
			end,
			ui.text {
				function(): string
					return `{locale.s("chat.threads.archived")} · {archived_count(chat)}`
				end,
				id = "threads-archived-title",
				wrap = false,
				weight = "$font.weight.semibold",
			},
		},
		ui.scroll {
			w_full = true,
			grow = 1,
			min_h = 0,
			ui.column {
				w_full = true,
				px = "$space.2",
				pb = ui.raw(10, "the mockup's list"),
				ui.each(shown, function(x: any): Node
					if x.day then
						return ui.row {
							w_full = true,
							h = ui.raw(28, "the mockup's group title"),
							mt = if x.first then 0 else ui.raw(12, "the mockup's group title"),
							px = ui.raw(6, "the mockup's group title"),
							items = "center",
							ui.text { x.day, literal = true, wrap = false, text_size = ui.raw(12.5, "the mockup's group title"), color = "$text.secondary" },
						}
					end
					return ArchivedRow { ctx = ctx, a = x.a }
				end, {
					key = function(x: any): string
						return x.key
					end,
					w_full = true,
					animate = if motion.reduced_now() then nil else { duration = MOVE_MS, ease = EASE },
					exit = { opacity = 0, duration = motion.FADE },
				}),
				MoreButton("threads-archived-more", function(): number
					return #all:get() - cap:get()
				end, 29, function()
					cap:set(cap:peek() + ARCHIVED_CAP)
				end),
			},
		},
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

function M.history(ctx: Ctx)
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


local function has_plan(chat: string): boolean
	local entry = M.of(chat)
	return entry ~= nil and entry.plan ~= nil
end

local List = ui.component(function(props: { ctx: Ctx }): Node
	local ctx = props.ctx
	local chat = ctx.session
	local reduced = motion.reduced_now()
	local caps = ui.use_state({} :: { [string]: number })
	local groups = ui.computed(function(): { [string]: { Item } }
		return matching(chat)
	end)
	local by_key = ui.computed(function(): { [string]: Item }
		local out: { [string]: Item } = {}
		for _, list in groups:get() do
			for _, it in list do
				out[it.key] = it
			end
		end
		return out
	end)
	local function count(g: string): number
		local list = groups:get()[g]
		return if list then #list else 0
	end
	local function cap_of(g: string): number
		return caps:get()[g] or CAP
	end
	local first = ui.computed(function(): string?
		for _, g in ORDER do
			if count(g) > 0 then
				return g
			end
		end
		return nil
	end)
	local flat = ui.computed(function(): { { key: string, kind: string, group: string } }
		local out: { { key: string, kind: string, group: string } } = {}
		for _, g in ORDER do
			local list = groups:get()[g] or {}
			if #list > 0 then
				table.insert(out, { key = `title:{g}`, kind = "title", group = g })
				if is_folded(chat, g) then
					continue
				end
				for i = 1, math.min(#list, cap_of(g)) do
					table.insert(out, { key = list[i].key, kind = "item", group = g })
				end
				if #list > CAP then
					table.insert(out, { key = `more:{g}`, kind = "more", group = g })
				end
			end
		end
		return out
	end)
	local function line(x: { key: string, kind: string, group: string }): Node
		local g, k = x.group, x.key
		if x.kind == "title" then
			return GroupTitle {
				chat = chat,
				group = g,
				first = function(): boolean
					return first:get() == g and not has_plan(chat)
				end,
				n = function(): number
					return count(g)
				end,
			}
		elseif x.kind == "more" then
			return MoreButton(`threads-more-{g}`, function(): number
				return count(g) - cap_of(g)
			end, INDENT, function()
				local cap = caps:peek()[g] or CAP
				caps:set_key(g, if count(g) > cap then cap + CAP else nil)
			end, function(): boolean
				return count(g) > CAP
			end)
		end
		local last = by_key:peek()[k]
		return ItemView {
			ctx = ctx,
			now = function(): Item
				last = by_key:get()[k] or last
				return last
			end,
		}
	end
	local function empty_words(which: string): Node
		return ui.column {
			id = `threads-{which}`,
			w_full = true,
			items = "center",
			px = "$space.4",
			py = ui.raw(44, "the mockup's quiet list"),
			gap = "$space.1",
			text_size = ui.raw(12.5, "the mockup's quiet list"),
			color = "$text.secondary",
			ui.text { locale.t(`chat.threads.{which}`), wrap = true },
			if which == "quiet" then ui.show(function(): boolean
				return archived_count(chat) > 0
			end, ui.text { locale.t("chat.threads.quiet_more"), wrap = true, color = "$text.tertiary" }) else nil,
		}
	end
	return ui.column {
		id = "threads-list",
		w_full = true,
		grow = 1,
		min_h = 0,
		ui.scroll {
			id = "threads-scroll",
			w_full = true,
			grow = 1,
			min_h = 0,
			ui.column {
				w_full = true,
				px = "$space.2",
				pt = ui.raw(6, "the mockup's list"),
				pb = ui.raw(10, "the mockup's list"),
				PlanBar(ctx),
				ui.presence(function(): string
					if #flat:get() > 0 then
						return ""
					elseif (modes:get()[chat] or NONE).find and find_text:get() ~= "" then
						return "none_here"
					elseif #M.rows(chat) == 0 and archived_count(chat) == 0 then
						return if has_plan(chat) then "" else "empty"
					end
					return "quiet"
				end, function(which: string): Node
					return if which == "" then ui.div {} else empty_words(which)
				end, { w_full = true, enter = { opacity = { 0, 1 }, duration = 150 }, exit = { opacity = 0, duration = motion.FADE } }),
				ui.each(flat, line, {
					key = function(x: any): string
						return x.key
					end,
					w_full = true,
					animate = if reduced then nil else { duration = MOVE_MS, ease = EASE },
					enter = { opacity = { 0, 1 }, duration = if reduced then motion.FADE else 150 },
					exit = { opacity = 0, duration = motion.FADE },
				}),
			},
		},
		ui.show(function(): boolean
			return archived_count(chat) > 0 and not selecting(chat)
		end, ui.button {
			id = "threads-archived",
			label = function(): string
				return `{locale.s("chat.threads.archived")} {archived_count(chat)}`
			end,
			w_full = true,
			shrink = 0,
			h = ui.raw(42, "the mockup's foot"),
			px = ui.raw(14, "the mockup's foot"),
			gap = ui.raw(9, "the mockup's foot"),
			items = "center",
			rounded = 0,
			bg = "#00000000",
			border = 1,
			border_sides = { 1, 0, 0, 0 },
			border_color = "$zeron.divider.subtle",
			color = "$text.secondary",
			text_size = "$font.size.sm",
			hover = { color = "$text.primary", bg = "$hover" },
			on_click = function()
				state.patch(ctx.key, ctx.tab, { archived = true })
			end,
			Icon { name = "lucide-archive", size = 14 },
			ui.text { locale.t("chat.threads.archived"), wrap = false },
			ui.text {
				function(): string
					return tostring(archived_count(chat))
				end,
				id = "threads-archived-count",
				wrap = false,
				tabular = true,
				color = "$text.tertiary",
			},
			ui.div { grow = 1 },
			Icon { name = "alt-arrow-right", size = 14 },
		}),
	}
end)

local EDIT, HISTORY, ARCHIVED = "\0edit", "\0history", "\0archived"

local function page_of(t: any): string
	local entry = if t.editing or t.history then M.of(t.chat) else nil
	local plan = entry and entry.plan
	if t.editing and plan then
		return EDIT
	elseif t.thread then
		return t.thread
	elseif t.history and closed_of(plan) > 0 then
		return HISTORY
	end
	return if t.archived then ARCHIVED else ""
end

local function mode_on(t: any): string?
	local page = if t and t.kind == "threads" and t.chat then page_of(t) else nil
	if page ~= "" and page ~= ARCHIVED then
		return nil
	end
	local mode = modes:get()[t.chat]
	if mode and mode.find then
		return "find"
	end
	return if mode and mode.picked and page == "" then "pick" else nil
end

-- Whether the search field or the Select bar lies over the panel's tabs.
function M.covers(t: any): boolean
	return mode_on(t) ~= nil
end

M.Tools = ui.component(function(props: { tab: () -> any }): Node
	return ui.presence(function(): string
		local t = props.tab()
		local page = if t and t.kind == "threads" and t.chat then page_of(t) else nil
		if page == ARCHIVED then
			return `find\0{t.chat}`
		elseif page == "" and M.count(t.chat) > 0 then
			return `{if #pickable(t.chat, nil) > 0 then "both" else "find"}\0{t.chat}`
		end
		return ""
	end, function(which: string): Node
		local kind, chat = string.match(which, "^(%a+)%z(.+)$")
		if not kind or not chat then
			return ui.div {}
		end
		local function tool(id: string, icon: any, label: Label, mode: () -> Mode): Node
			return IconButton {
				id = id,
				icon = icon,
				label = label,
				tooltip_side = "bottom",
				size = "sm",
				tone = "quiet",
				on_click = function()
					set_mode(chat, mode())
				end,
			}
		end
		return ui.row {
			gap = "$zeron.space.hair",
			ml = "$space.1",
			items = "center",
			tool("threads-find", "magnifer", locale.t("chat.threads.find"), function(): Mode
				return { find = true }
			end),
			if kind == "both" then tool("threads-select", "checklist", locale.t("chat.threads.pick"), function(): Mode
				return { picked = {} }
			end) else nil,
		}
	end, { shrink = 0, enter = { opacity = { 0, 1 }, duration = 150 }, exit = { opacity = 0, duration = 0 } })
end)

M.Bar = ui.component(function(props: { tab: () -> any }): Node
	local keys = ui.ref()
	-- The bar that goes lets the keyboard go first, or it lands on the list's first row and scrolls there.
	ui.effect(function()
		if not mode_on(props.tab()) then
			local el = keys:peek()
			if el then
				el:blur()
			end
		end
	end)
	return ui.presence(function(): string?
		local t = props.tab()
		local on = mode_on(t)
		return if on then `{on}\0{t.chat}` else nil
	end, function(which: string): Node
		local kind, chat = string.match(which, "^(%a+)%z(.+)$")
		local function leave_mode()
			set_mode(chat :: string, nil)
		end
		local function close_button(label: Label): Node
			return IconButton { id = "threads-bar-close", icon = "close", label = label, tooltip_side = "bottom", size = "sm", tone = "quiet", on_click = leave_mode }
		end
		if kind == "find" then
			return ui.row {
				id = "threads-find-bar",
				w_full = true,
				h_full = true,
				px = "$space.2",
				gap = "$space.1",
				items = "center",
				ds.TextField {
					value = find_text,
					placeholder = locale.t("chat.threads.find"),
					name = locale.t("chat.threads.find"),
					icon = "search",
					inputmode = "search",
					input_ref = keys,
					size = "sm",
					grow = 1,
					autofocus = true,
					on_key = function(e: any): boolean
						if e.key == "Escape" then
							leave_mode()
							return true
						end
						return false
					end,
				},
				close_button(locale.t("chat.threads.find_close")),
			}
		end
		local n = ui.computed(function(): number
			local k = 0
			for _, it in pickable(chat :: string, nil) do
				if is_picked(chat :: string, it.key) then
					k += #it.rows
				end
			end
			return k
		end)
		return ui.row {
			id = "threads-select-bar",
			ref = keys,
			w_full = true,
			h_full = true,
			pl = ui.raw(14, "the mockup's select bar"),
			pr = "$space.2",
			gap = "$space.1",
			items = "center",
			focusable = true,
			on_mount = function(el: any)
				el:focus()
			end,
			on_key = function(e: any): boolean
				if e.key == "Escape" then
					leave_mode()
					return true
				end
				return false
			end,
			ui.text {
				function(): string
					return locale.s("chat.threads.picked", { n = n:get() })
				end,
				id = "threads-picked",
				grow = 1,
				min_w = 0,
				wrap = false,
				truncate = true,
				tabular = true,
				weight = "$font.weight.medium",
				text_size = "$font.size.sm",
			},
			word_button {
				id = "threads-select-all",
				words = function(): string
					return locale.s(if all_picked(chat :: string, pickable(chat :: string, nil)) then "chat.threads.unselect_all" else "chat.threads.select_all")
				end,
				on_click = function()
					local list = pickable(chat :: string, nil)
					pick(chat :: string, keys_of(list), not all_picked(chat :: string, list))
				end,
			},
			ui.show(function(): boolean
				return n:get() > 0
			end, word_button {
				id = "threads-archive-picked",
				strong = true,
				words = function(): string
					return locale.s("common.archive")
				end,
				on_click = function()
					local go: { Item } = {}
					for _, it in pickable(chat :: string, nil) do
						if is_picked(chat :: string, it.key) then
							table.insert(go, it)
						end
					end
					put_away(chat :: string, go)
				end,
			}),
			close_button(locale.t("chat.threads.pick_close")),
		}
	end, { absolute = true, left = 0, right = 0, top = 0, bottom = 0, enter = { opacity = { 0, 1 }, duration = 150 }, exit = { opacity = 0, duration = motion.FADE } })
end)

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
	return ui.column {
		id = "threads-history",
		w_full = true,
		grow = 1,
		min_h = 0,
		PageHead {
			back = "threads-history-back",
			back_label = locale.t("chat.threads.back"),
			on_back = function()
				state.patch(ctx.key, ctx.tab, { history = false })
			end,
			ui.text { locale.t("chat.threads.history.head"), wrap = false, weight = "$font.weight.semibold" },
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
		PageHead {
			back = "threads-back",
			back_label = locale.t("chat.threads.back"),
			on_back = function()
				state.patch(ctx.key, ctx.tab, { thread = false })
			end,
			ui.presence(st, function(s: string): Node
				return if s == "" then ui.div {} else M.state_icon(s, 16)
			end, { shrink = 0 }),
			FadeText { title, id = "threads-thread-title", literal = true, min_w = 0, grow = 1, weight = "$font.weight.semibold" },
			ui.presence(function(): string
				local r = row()
				return if r and r.mark then `{r.mark}\0{r.model or ""}` else ""
			end, function(which: string): Node
				local r = row()
				return if which == "" or not r then ui.div {} else mark_of(r, 14) or ui.div {}
			end, { shrink = 0, mr = "$space.1" }),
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
			Icon { name = "status-input", size = 12 },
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
							M.focus(chat)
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
					M.focus(chat)
				end,
			},
		},
	}
end

M.Tab = ui.component(function(props: { tab: any, panel_key: string }): Node
	local ctx: Ctx = { session = props.tab.chat or "", key = props.panel_key, tab = props.tab.id }
	mount(ctx.session)
	local function depth(page: string): number
		return if page == "" then 0 elseif page == ARCHIVED then 1 else 2
	end
	local before: string? = nil
	return ui.presence(function(): string
		for _, t in state.of(ctx.key).tabs do
			if t.id == ctx.tab then
				return page_of(t)
			end
		end
		return ""
	end, function(page: string): Node
		local from = before
		before = page
		local function body(): Node
			if page == "" then
				return List { ctx = ctx }
			elseif page == ARCHIVED then
				return Archived { ctx = ctx }
			elseif page == EDIT then
				return Editor { chat = ctx.session }
			elseif page == HISTORY then
				return History { ctx = ctx }
			end
			return ThreadView { ctx = ctx, thread = page }
		end
		local turned = from ~= nil and from ~= page and not motion.reduced_now()
		return ui.column {
			w_full = true,
			grow = 1,
			min_h = 0,
			opacity = if turned then 0 else nil,
			on_mount = if turned
				then function(el: any)
					local side = if depth(page) >= depth(from :: string) then 24 else -24
					anime.animate(el, { opacity = { 0, 1 }, duration = 150 })
					anime.animate(el, { x = { side, 0 }, duration = MOVE_MS, ease = EASE })
				end
				else nil,
			body(),
		}
	end, { w_full = true, grow = 1, min_h = 0 })
end)

return M
