local ds = require("@ds")
local locale = require("@ds/locale")
local Ask = require("@ds/composer_ask")
local Menu = require("@ds/menu")
local toast = require("@ds/toast")
local Recorder = require("@ds/shortcut_recorder")
local sessions = require("@account/sessions")
local boundary = require("@app/screens/shell/boundary")
local chat_shared = require("@app/screens/chat/shared")
local keys = require("@app/screens/shell/keys")
local rail_usage = require("@app/screens/shell/rail_usage")
local route = require("@app/screens/shell/route")

local M = {}

local PILL_H = 28
local WIDTH, MARK, ACTION_H, ROW_H, HEAD_H, GROUP_H = 360, 28, 26, 52, 44, 24
local MOST_LIST_H, EDGE_FADE = 420, 20
local DOT, DOT_RING = 10, 2
local FLASH_MS = 3000
-- The blue asks wear (blue.600 on light, blue.400 on dark): light has no `$info` of its own.
local ASK = "$zeron.status.connecting"
-- crates/proto agent.rs `RESUME_PROMPT`: what gpui's Resume sends.
local RESUME_PROMPT = "Resume without asking to continue."

local waiting = ui.shared("chat.waiting", {} :: { any })
local usage = ui.shared("chat.roster_usage", {} :: { [string]: any })
local doing = ui.shared("chat.roster_doing", {} :: { [string]: string })

M.open = ui.state("shell_live_open", false)
M.jump = nil :: (() -> ())?
local flash = ui.state("shell_live_flash", nil :: any)

local function same_keys(a: string?, b: string): boolean
	if not a then
		return false
	end
	local x, y = string.split(a, "+"), string.split(b, "+")
	table.sort(x)
	table.sort(y)
	return table.concat(x, "+") == table.concat(y, "+")
end

local function chat_store(): any
	return boundary.load("@app/screens/chat/store")
end

local function viewing(): string?
	local s = route.session:get()
	return if route.current:get().name == "session" and s then s.id else nil
end

local function under_way(s: string?): boolean
	return s == "working" or s == "waiting"
end

local board = ui.computed(function(): any
	local asked: { [string]: any } = {}
	local shown: { any } = {}
	for _, w in waiting:get() do
		if not chat_shared.plan_dismissed(w) then
			asked[w.chat] = w
			table.insert(shown, w)
		end
	end
	local out = { needs = {}, working = {}, done = {} }
	local listed: { [string]: boolean } = {}
	for _, c in sessions.now:get().chats or {} do
		listed[c.id] = true
		local w = asked[c.id]
		if w then
			table.insert(out.needs, { id = c.id, kind = w.kind, chat = c, item = w })
		elseif c.status == "input" then
			table.insert(out.needs, { id = c.id, kind = "ask", chat = c })
		elseif sessions.goal_waits(c) then
			table.insert(out.needs, { id = c.id, kind = "goal", chat = c })
		elseif c.status == "failed" then
			table.insert(out.needs, { id = c.id, kind = "failed", chat = c })
		elseif under_way(c.status) then
			table.insert(out.working, { id = c.id, kind = "working", chat = c })
		elseif c.status == "done" then
			table.insert(out.done, { id = c.id, kind = "done", chat = c })
		end
	end
	for _, w in shown do
		if not listed[w.chat] then
			table.insert(out.needs, { id = w.chat, kind = w.kind, chat = { id = w.chat, title = w.title or "" }, item = w })
		end
	end
	local function newest(a: any, b: any): boolean
		return (a.chat.updated or 0) > (b.chat.updated or 0)
	end
	table.sort(out.needs, newest)
	table.sort(out.done, newest)
	table.sort(out.working, function(a: any, b: any): boolean
		return (a.chat.started or a.chat.updated or 0) > (b.chat.started or b.chat.updated or 0)
	end)
	return out
end)
M.board = board

local needs_n = ui.computed(function(): number
	return #board:get().needs
end)
local working_n = ui.computed(function(): number
	return #board:get().working
end)

function M.shown(): boolean
	return needs_n:get() + working_n:get() > 0 or flash:get() ~= nil
end

-- (Kept here, not in the pill: it's gone while nothing runs, the moment its finish shows.)
local was: { [string]: string }? = nil
ui.effect(function()
	local now = sessions.now:get()
	if now.state ~= "ready" then
		return
	end
	local seen: { [string]: string } = {}
	for _, c in now.chats or {} do
		seen[c.id] = c.status or ""
		local before = was and was[c.id]
		if before and under_way(before) and (c.status == nil or c.status == "done") and not sessions.goal_waits(c) then
			-- (A time, so each finish is a new value: writing an equal one notifies nobody.)
			flash:set(os.clock())
		end
	end
	was = seen
end)
ui.effect(function()
	if flash:get() then
		ui.after(FLASH_MS, function()
			flash:set(nil)
		end)
	end
end)

local function mark_of(c: any, size: number): Node
	return ds.AgentMark {
		label = c.title or "",
		mark = c.mark or c.agent,
		icon = c.agent_icon,
		seed = c.harness,
		size = size,
	}
end

local function label(): string
	local n, w = needs_n:get(), working_n:get()
	local parts: { string } = {}
	if n > 0 then
		table.insert(parts, locale.s("shell.live.needs", { n = n }))
	end
	if w > 0 then
		table.insert(parts, locale.s("shell.live.working", { n = w }))
	end
	return if #parts > 0 then table.concat(parts, " · ") else locale.s("shell.live.all_done")
end

-- What needs you alone, once anything does: what else runs is in the list.
local function words(): string
	local n = needs_n:get()
	return if n > 0 then locale.s("shell.live.needs", { n = n }) else label()
end

local TONES = { failed = "$zeron.status.failed", working = "$accent", done = "$zeron.status.done" }
local function tone_of(kind: string): string
	return TONES[kind] or ASK
end

local function answerable(r: any): boolean
	local item = r.item
	if r.kind ~= "ask" or not item or item.secret or not item.ask then
		return false
	end
	local a = item.ask
	if a.kind == "approval" then
		return true
	end
	local q = a.question
	return q ~= nil and not q.multi and #(q.options or {}) > 0
end

local function line_of(r: any, store: any): string
	local c = r.chat
	if r.kind == "ask" then
		local a = r.item and r.item.ask
		local words = if a and a.question then a.question.text elseif a and a.approval then a.approval.title else nil
		return if words and words ~= "" then words else locale.s("shell.live.asking")
	elseif r.kind == "plan" or r.kind == "plan_approval" then
		return locale.s("shell.live.plan", { n = #(r.item.steps or {}) })
	elseif r.kind == "failed" then
		local u = usage:get()[c.id]
		return (u and u.error) or locale.s("shell.live.failed")
	elseif r.kind == "goal" then
		return locale.s("shell.live.goal_paused")
	elseif r.kind == "done" then
		return if c.preview and c.preview ~= "" then c.preview else locale.s("shell.live.done")
	end
	local parts: { string } = {}
	local now = doing:get()[c.id]
	if now then
		table.insert(parts, now)
	end
	if c.model then
		table.insert(parts, (store and store.model_label(c.harness, c.model)) or c.model)
	end
	local kids = (c.running_subagents or 0) + (c.working_side_chats or 0)
	if kids > 0 then
		table.insert(parts, locale.s("shell.live.agents", { n = kids }))
	end
	return table.concat(parts, " · ")
end

local function failed(what: string, err: any)
	toast.show {
		title = locale.s("shell.live.failed_named", { name = what }),
		body = if type(err) == "string" then err else nil,
		tone = "danger",
	}
end

local function answer(r: any, args: any)
	local w = boundary.load("@app/screens/chat/waiting")
	if w then
		w.answer(r.item, args)
	end
end

local function retry(r: any)
	local store = chat_store()
	local p = store and store.send { session = r.id, text = RESUME_PROMPT }
	if p then
		p:after(function()
			sessions.seen(r.id)
		end, function(err: any)
			failed(r.chat.title or "", err)
		end)
	end
end

local function action(id: string, words: string, look: string, run: () -> ()): Node
	local primary, quiet = look == "primary", look == "quiet"
	return ui.button {
		id = id,
		label = words,
		h = ACTION_H,
		px = ui.raw(if quiet then 4 else 12, "an action's inset; quiet words close by"),
		shrink = 0,
		items = "center",
		justify = "center",
		rounded = "$radius.full",
		bg = if primary then "$text.primary" elseif quiet then "#00000000" else "$hover",
		color = if primary then "$background" elseif quiet then "$text.tertiary" else "$text.secondary",
		hover = if primary then { opacity = 0.85 } elseif quiet then { color = "$text.primary", bg = "#00000000" } else { color = "$text.primary" },
		active = if quiet then { bg = "#00000000" } else nil,
		cursor = "pointer",
		on_click = run,
		ui.text { words, literal = true, text_size = "$font.size.xs", weight = "$font.weight.medium" },
	}
end

local function tile(r: any): Node
	return ui.div {
		relative = true,
		shrink = 0,
		w = MARK,
		h = MARK,
		mark_of(r.chat, MARK),
		ui.div {
			absolute = true,
			right = -3,
			bottom = -3,
			w = DOT,
			h = DOT,
			rounded = "$radius.full",
			bg = tone_of(r.kind),
			border = DOT_RING,
			border_color = "$zeron.popup.solid",
		},
	}
end

local function open_thread(r: any, close: () -> ())
	close()
	route.open_session(r.id)
	if r.kind == "goal" then
		local goal = boundary.load("@app/screens/chat/goal")
		if goal then
			goal.land(r.id)
		end
	end
end

local function right_of(at: State<any>, clock: State<number>, expanded: any, close: () -> ()): Node
	local r = at:peek()
	if r.kind == "working" then
		return ui.row {
			shrink = 0,
			gap = "$space.2",
			items = "center",
			ui.text {
				function(): string
					local now, c = clock:get(), at:get().chat
					return locale.elapsed(now - (c.started or c.updated or now))
				end,
				text_size = "$font.size.xs",
				color = "$text.tertiary",
				tabular = true,
			},
			-- (Still: a ring here turns the tray's own window over every frame, beside the pill's.)
			ui.div { shrink = 0, color = "$accent", ds.Icon { name = "status-working", size = 12 } },
		}
	elseif r.kind == "done" then
		return ui.row {
			shrink = 0,
			gap = "$space.2",
			items = "center",
			ui.text {
				function(): string
					local now, c = clock:get(), at:get().chat
					return locale.ago(now - (c.updated or now))
				end,
				literal = true,
				text_size = "$font.size.xs",
				color = "$text.tertiary",
				tabular = true,
			},
			ui.div { color = "$zeron.status.done", ds.Icon { name = "check", size = 14 } },
		}
	end
	local row: { any } = { shrink = 0, gap = "$space.1", items = "center" }
	if r.kind == "ask" then
		table.insert(row, action(`live-open-{r.id}`, locale.s("shell.live.open"), if answerable(r) then "quiet" else "primary", function()
			open_thread(at:peek(), close)
		end))
		if answerable(r) then
			table.insert(row, action(`live-answer-{r.id}`, locale.s("shell.live.answer"), "primary", function()
				expanded:set(if expanded:peek() == r.id then nil else r.id)
			end))
		end
	elseif r.kind == "plan" or r.kind == "plan_approval" then
		table.insert(row, action(`live-view-{r.id}`, locale.s("shell.live.view"), "quiet", function()
			open_thread(at:peek(), close)
		end))
		table.insert(row, action(`live-approve-{r.id}`, locale.s("shell.live.approve"), "primary", function()
			answer(at:peek(), { decision = "once" })
		end))
	elseif r.kind == "goal" then
		table.insert(row, action(`live-dismiss-{r.id}`, locale.s("shell.live.dismiss"), "quiet", function()
			sessions.seen(r.id)
		end))
		table.insert(row, action(`live-open-{r.id}`, locale.s("shell.live.open"), "primary", function()
			open_thread(at:peek(), close)
		end))
	else
		table.insert(row, action(`live-dismiss-{r.id}`, locale.s("shell.live.dismiss"), "quiet", function()
			sessions.seen(r.id)
		end))
		table.insert(row, action(`live-retry-{r.id}`, locale.s("shell.live.retry"), "secondary", function()
			retry(at:peek())
		end))
	end
	return ui.row(row)
end

local function options_of(at: State<any>, expanded: any): Node
	local r = at:peek()
	local a = r.item.ask
	local row: { any } = {
		id = `live-options-{r.id}`,
		w_full = true,
		pl = ui.raw(52, "under the row's words: its inset, the tile and their gap"),
		pr = "$space.3",
		pt = ui.raw(2, "close under the row's words"),
		pb = ui.raw(10, "room under the pills inside the wash"),
		gap = ui.raw(6, "pills, close"),
		wrap = true,
	}
	local function pick(words: string, args: any, primary: boolean, id: string)
		table.insert(row, action(id, words, if primary then "primary" else "secondary", function()
			expanded:set(nil)
			answer(at:peek(), args)
		end))
	end
	if a.kind == "approval" then
		pick(locale.s("ds.composer.allow"), { decision = "once" }, true, `live-option-{r.id}-allow`)
		pick(locale.s("ds.composer.deny"), { decision = "deny" }, false, `live-option-{r.id}-deny`)
	else
		for i, o in a.question.options do
			pick(o.label or o.value, { decision = "answer", values = { o.value } }, i == 1, `live-option-{r.id}-{i}`)
		end
	end
	if a.kind ~= "approval" then
		return ui.row(row)
	end
	-- What Allow would allow, whole: the row's one line only asks.
	local command, detail = a.approval.command, a.approval.detail
	return ui.column {
		w_full = true,
		ui.column {
			w_full = true,
			pl = row.pl,
			pr = row.pr,
			py = "$space.1",
			gap = "$space.1",
			if command then Ask.Command { command = command, small = true } else nil,
			if detail
				then ui.text { detail, literal = true, wrap = true, text_size = "$font.size.xs", color = "$text.secondary" }
				else nil,
		},
		ui.row(row),
	}
end

local function row(at: State<any>, clock: State<number>, expanded: any, close: () -> ()): Node
	local r = at:peek()
	local store = chat_store()
	local function title(): string
		return at:get().chat.title or ""
	end
	local main = ui.row {
		id = `live-row-{r.id}`,
		role = "button",
		label = title,
		w_full = true,
		min_h = ui.raw(ROW_H, "a row of two lines and its room"),
		px = "$space.3",
		py = "$space.2",
		gap = "$space.3",
		items = "center",
		cursor = "pointer",
		on_click = function()
			open_thread(at:peek(), close)
		end,
		tile(r),
		ui.column {
			grow = 1,
			min_w = 0,
			gap = ui.raw(1, "a name and its line, one thing"),
			ui.row {
				w_full = true,
				min_w = 0,
				gap = "$space.1",
				items = "baseline",
				ds.FadeText { title, literal = true, shrink = 1, min_w = 0, text_size = "$font.size.sm", weight = "$font.weight.medium", color = "$text.primary" },
				ui.show(function(): boolean
					return viewing() == r.id
				end, ui.text { ui.t("shell.live.viewing"), shrink = 0, wrap = false, text_size = "$font.size.xs", color = "$text.tertiary" }),
			},
			ui.text {
				function(): string
					return line_of(at:get(), store)
				end,
				literal = true,
				w_full = true,
				min_w = 0,
				truncate = true,
				text_size = "$font.size.xs",
				color = if r.kind == "working" or r.kind == "done" then "$text.secondary" else tone_of(r.kind),
				tabular = true,
			},
		},
		right_of(at, clock, expanded, close),
	}
	if not answerable(r) then
		return ui.div { w_full = true, px = "$space.1", ui.div { w_full = true, rounded = "$radius.md", hover = { bg = "$hover" }, main } }
	end
	return ui.div {
		w_full = true,
		px = "$space.1",
		ui.column {
			id = `live-item-{r.id}`,
			w_full = true,
			rounded = "$radius.md",
			bg = function(): string
				return if expanded:get() == r.id then "$hover" else "#00000000"
			end,
			hover = { bg = "$hover" },
			layout = "height",
			layout_duration = 180,
			main,
			ui.presence(function(): string?
				return if expanded:get() == r.id then "open" else nil
			end, function(_: string): Node
				return options_of(at, expanded)
			end, { w_full = true, enter = { opacity = { 0, 1 }, duration = 180 } }),
		},
	}
end

local function group(words: string): Node
	return ui.row {
		w_full = true,
		h = ui.raw(GROUP_H, "a group's label over its rows"),
		px = "$space.3",
		pb = ui.raw(3, "its words on its rows"),
		items = "end",
		ui.text { words, literal = true, text_size = "$font.size.xs", color = "$text.tertiary", wrap = false },
	}
end

-- What a row is built from. The rest are words it reads: a session's row republishes on every word it streams.
local function key_of(r: any): string
	local c, a = r.chat, r.item and r.item.ask
	return table.concat({
		r.id,
		r.kind,
		r.item and r.item.key or "",
		tostring(a and a.question and a.question.page or 0),
		tostring(answerable(r)),
		c.mark or c.agent or "",
		c.agent_icon or "",
		c.harness or "",
		if c.mark or c.agent_icon then "" else c.title or "",
	}, "\0")
end

local listed = ui.computed(function(): { any }
	local b, out = board:get(), {}
	for _, name in { "needs", "working", "done" } do
		if #b[name] > 0 then
			table.insert(out, { key = name, group = name })
			for _, r in b[name] do
				table.insert(out, { key = key_of(r), id = r.id, kind = r.kind, chat = r.chat, item = r.item })
			end
		end
	end
	return out
end)

local function footer(): Node
	local function stat(name: string, value: string): Node
		return ui.row {
			gap = "$space.1",
			shrink = 0,
			ui.text { name, literal = true, wrap = false, color = "$text.tertiary" },
			ui.text { value, literal = true, wrap = false, color = "$text.secondary", weight = "$font.weight.medium", tabular = true },
		}
	end
	return ui.row {
		id = "live-footer",
		w_full = true,
		px = "$space.3",
		pt = "$space.2",
		pb = ui.raw(10, "its words over the panel's foot"),
		gap = ui.raw(14, "a stat from the next"),
		items = "center",
		border = 1,
		border_sides = { 1, 0, 0, 0 },
		border_color = "$zeron.divider.subtle",
		text_size = "$font.size.xs",
		ui.presence(function(): string
			local shells = 0
			for _, c in sessions.now:get().chats or {} do
				shells += (c.tasks and c.tasks.shells) or 0
			end
			local parts: { string } = { tostring(shells) }
			for _, live in rail_usage.live_accounts() do
				table.insert(parts, `{live.provider.name}\0{math.floor(rail_usage.most_used(live.account) * 100 + 0.5)}%`)
			end
			return table.concat(parts, "\n")
		end, function(sig: string): Node
			local lines = string.split(sig, "\n")
			local items: { any } = { gap = ui.raw(14, "a stat from the next"), items = "center", grow = 1, min_w = 0, overflow = "hidden" }
			table.insert(items, stat(locale.s("shell.live.shells"), lines[1]))
			for i = 2, #lines do
				local name, value = table.unpack(string.split(lines[i], "\0"))
				table.insert(items, stat(name, value))
			end
			return ui.row(items)
		end, { grow = 1, min_w = 0 }),
		ui.text { ui.shortcut_text(keys.combo("shell.toggle_tray")), literal = true, shrink = 0, wrap = false, color = "$text.tertiary" },
	}
end

local Tray = ui.component(function(props: { close: () -> (), expanded: State<string?> }): Node
	local expanded = props.expanded
	local now = ui.use_state(os.time())
	local offset = ui.use_state(0)
	local content_h = ui.use_state(0)
	-- (A closed popover keeps what it showed until it opens again.)
	ui.effect(function()
		if M.open:get() then
			ui.every(1000, function()
				now:set(os.time())
			end)
		end
	end)
	local store = chat_store()
	if store and store.want_docs then
		local say = store.want_docs()
		ui.effect(function()
			local docs: { [string]: string } = {}
			if M.open:get() then
				local b = board:get()
				for _, list in { b.working, b.needs } do
					for _, r in list do
						if r.kind == "working" or r.kind == "failed" then
							docs[r.id] = r.id
						end
					end
				end
			end
			say(docs)
		end)
	end
	ui.effect(function()
		local e = expanded:get()
		if e then
			for _, r in board:get().needs do
				if r.id == e and answerable(r) then
					return
				end
			end
			expanded:set(nil)
		end
	end)
	local function list_h(): number
		return math.min(content_h:get(), MOST_LIST_H)
	end
	return ui.column {
		id = "live-tray",
		w_full = true,
		label = locale.s("shell.live.title"),
		ui.row {
			id = "live-head",
			w_full = true,
			h = ui.raw(HEAD_H, "the tray's head"),
			pl = "$space.3",
			pr = "$space.2",
			gap = "$space.2",
			items = "center",
			ui.text {
				function(): string
					return locale.s("shell.live.summary", { working = working_n:get(), needs = needs_n:get() })
				end,
				grow = 1,
				wrap = false,
				text_size = "$font.size.xs",
				color = "$text.tertiary",
				tabular = true,
			},
			ui.show(
				function(): boolean
					return #board:get().done > 0
				end,
				ui.button {
					id = "live-seen-all",
					label = ui.t("shell.live.seen_all"),
					h = ACTION_H,
					px = ui.raw(12, "an action's inset"),
					shrink = 0,
					items = "center",
					rounded = "$radius.full",
					bg = "$hover",
					color = "$text.secondary",
					hover = { color = "$text.primary" },
					cursor = "pointer",
					on_click = function()
						for _, r in board:peek().done do
							sessions.seen(r.id)
						end
					end,
					ui.text { ui.t("shell.live.seen_all"), text_size = "$font.size.xs", weight = "$font.weight.medium" },
				}
			),
		},
		ui.scroll {
			w_full = true,
			offset = offset,
			h = list_h,
			fade = function(): { number }
				local o = offset:get()
				local most = math.max(0, content_h:get() - MOST_LIST_H)
				return { math.min(o, EDGE_FADE), math.min(math.max(0, most - o), EDGE_FADE) }
			end,
			ui.column {
				w_full = true,
				shrink = 0,
				pb = ui.raw(6, "room under the last row"),
				on_resize = function(size: { w: number, h: number })
					if math.abs(size.h - content_h:peek()) >= 0.5 then
						content_h:set(size.h)
					end
				end,
				ui.each(listed, function(_item: any, _index: number, at: State<any>): Node
					local name = at:peek().group
					return if name then group(locale.s(`shell.live.group.{name}`)) else row(at, now, expanded, props.close)
				end, {
					w_full = true,
					key = function(r: any): string
						return r.key
					end,
				}),
			},
		},
		footer(),
	}
end)

local function toggle(): boolean
	if not M.shown() then
		return false
	end
	M.open:set(not M.open:peek())
	return true
end

ui.command {
	id = "shell.toggle_tray",
	title = keys.title(keys.get("shell.toggle_tray") :: any),
	menu = "View",
	key = keys.key("shell.toggle_tray") :: any,
	run = toggle,
}

M.Button = ui.component(function(): Node
	local hovered = ui.use_state(false)
	local expanded = ui.use_state(nil :: string?)
	local open = M.open
	ui.effect(function()
		if not M.shown() and open:peek() then
			open:set(false)
		end
	end)
	local function close()
		open:set(false)
	end
	local function needs(): boolean
		return needs_n:get() > 0
	end
	local trigger = ui.row {
		id = "live-pill",
		role = "button",
		label = label,
		tooltip = locale.s("shell.live.tooltip", { key = ui.shortcut_text(keys.combo("shell.toggle_tray")) }),
		-- (Under it, it would cover the open list's head.)
		tooltip_placement = { side = "left" },
		expanded = open,
		h = PILL_H,
		px = "$space.2",
		items = "center",
		rounded = "$radius.lg",
		cursor = "pointer",
		pointer_events = "auto",
		bg = function(): string
			if needs() or open:get() then
				return "$zeron.selected.flat.bg"
			end
			return if hovered:get() then "$hover" else "#00000000"
		end,
		color = function(): string
			if needs() then
				return ASK
			end
			return if open:get() or hovered:get() then "$text.primary" else "$text.secondary"
		end,
		on_hover = function(inside: boolean)
			hovered:set(inside)
		end,
		-- (One chat asking: straight to it. More, or the one showing: the list.)
		on_click = function()
			local asking = board:peek().needs
			if not open:peek() and #asking == 1 and asking[1].id ~= viewing() then
				open_thread(asking[1], close)
				return
			end
			open:set(not open:peek())
		end,
		ui.text { words, wrap = false, tabular = true, text_size = "$font.size.sm", weight = "$font.weight.medium" },
	}
	return ui.div {
		shrink = 0,
		ui.popover(Menu.panel {
			class = "live-tray",
			open = open,
			anchor = trigger,
			placement = { side = "bottom", align = "end", offset = 6 },
			w = WIDTH,
			on_key = function(e: any): boolean
				if e.key == "Escape" and expanded:peek() ~= nil then
					expanded:set(nil)
					return true
				end
				-- (Its own window has the keys while it's open, not the menu's command.)
				if Recorder.combo_of(e) == keys.combo("shell.toggle_tray") then
					close()
					return true
				end
				if M.jump and same_keys(Recorder.combo_of(e), keys.combo("shell.next_needs_you")) then
					close()
					M.jump()
					return true
				end
				return false
			end,
			build = function(): Node
				expanded:set(nil)
				return Tray { close = close, expanded = expanded }
			end,
		}),
	}
end)

return M
