local Icon = require("@ds/icon")
local P = require("@ds/pills")
local status = require("@ds/status")
local FadeText = require("@ds/fade_text")
local Menu = require("@ds/menu")
local locale = require("@ds/locale")
local sessions = require("@account/sessions")
local route = require("@app/screens/shell/route")
local boundary = require("@app/screens/shell/boundary")
local panel_state = require("@app/screens/panel/state")
local Terminal = require("@app/screens/panel/terminal")
local api = require("@app/screens/panel/terminal_api")
local Roster = require("@app/screens/chat/roster")

local M = {}

local CARD_W, LIST_MAX, HEAD_H, SEC_H, ROW_H = 420, 372, 30, 26, 48
local POLL_MS = 3000

export type Glance = { busy: boolean, exited: boolean, code: number?, line: string }
export type Entry = { chat: string, tab: panel_state.Tab }

local glances = ui.state("terminals_pill_glances", {} :: { [string]: Glance })
local started = ui.state("terminals_pill_started", {} :: { [string]: number })
local polled_at = 0

local chats = ui.computed(function(): { [string]: sessions.Chat }
	local out: { [string]: sessions.Chat } = {}
	for _, c in sessions.now:get().chats do
		out[c.id] = c
	end
	return out
end)

M.entries = ui.computed(function(): { Entry }
	local known = chats:get()
	local out: { Entry } = {}
	for key, s in panel_state.sessions:get() do
		local chat = string.match(key, "^chat:(.+)$")
		if chat and known[chat] then
			for _, t in s.tabs do
				if t.kind == "terminal" then
					table.insert(out, { chat = chat, tab = t })
				end
			end
		end
	end
	return out
end)

function M.status(e: Entry): (string, number?)
	local id = e.tab.id
	local g = glances:get()[id]
	if e.tab.run then
		local run = panel_state.runs:get()[id]
		if run and run.code ~= nil then
			return if run.code == 0 then "ok" else "failed", run.code
		end
		if run and not run.unknown and not (g and g.exited) then
			return "working", nil
		end
	end
	if g and g.exited then
		return if (g.code or 0) == 0 then "ok" else "failed", g.code
	end
	return if g and g.busy then "working" else "idle", nil
end

local function count(state: string): number
	local n = 0
	for _, e in M.entries:get() do
		if (M.status(e)) == state then
			n += 1
		end
	end
	return n
end

local function same(a: Glance?, b: Glance): boolean
	return a ~= nil and a.busy == b.busy and a.exited == b.exited and a.code == b.code and a.line == b.line
end

local function poll(list: { Entry })
	local now = os.time()
	if now - polled_at < POLL_MS / 1000 - 1 then
		return
	end
	polled_at = now
	local live: { [string]: boolean } = {}
	for _, e in list do
		local t = e.tab
		live[t.id] = true
		if t.run and t.terminal then
			Terminal.watch(t)
		end
		if t.terminal then
			local ok, call = pcall(api.glance, t.terminal, t.device, e.chat)
			if ok and call then
				call:after(function(r: any)
					local g: Glance = { busy = r.busy == true, exited = r.exited == true, code = r.code, line = r.line or "" }
					if not same(glances:peek()[t.id], g) then
						glances:set_key(t.id, g)
					end
				end, function()
					if glances:peek()[t.id] then
						glances:set_key(t.id, nil)
					end
				end)
			end
		end
	end
	for id in glances:peek() do
		if not live[id] then
			glances:set_key(id, nil)
		end
	end
end

local function line_of(e: Entry): string
	local g = glances:get()[e.tab.id]
	return if g then g.line else ""
end

local function meta(e: Entry, now: number): string
	local state, code = M.status(e)
	if state == "working" then
		local since = started:get()[e.tab.id]
		return if since then Roster.elapsed(now - since) else ""
	end
	if state == "failed" or (state == "ok" and code ~= nil) then
		return locale.s("chat.terminals.exit", { code = code or 0 })
	end
	return if state == "idle" then locale.s("chat.terminals.idle") else ""
end

local function glyph(e: Entry, frame: any): Node
	return ui.presence(function(): string
		return (M.status(e))
	end, function(state: string): Node
		if state == "working" then
			return P.Dots { frame = frame }
		elseif state == "failed" then
			return ui.div { color = "$danger", Icon { name = "close", size = 11 } }
		elseif state == "ok" then
			return ui.div { color = "$success", Icon { name = "check", size = 11 } }
		end
		return ui.div { w = 7, h = 7, rounded = "$radius.full", border = 1.25, border_color = "$text.tertiary" }
	end, {
		w = 12,
		h = 12,
		shrink = 0,
		items = "center",
		justify = "center",
		enter = { opacity = { 0, 1 }, duration = 160 },
		exit = { opacity = 0, duration = 160 },
	})
end

function M.jump(chat: string, tab: string, here: string?)
	if chat ~= here then
		route.open_session(chat)
	end
	ui.after(0, function()
		local panel: any = boundary.load("@app/screens/panel")
		if panel and panel.show_tab then
			panel.show_tab(chat, tab)
		end
	end)
end

local function lines_of(list: { Entry }, here: string?): { any }
	local by: { [string]: { Entry } } = {}
	local order: { string } = {}
	for _, e in list do
		if not by[e.chat] then
			by[e.chat] = {}
			table.insert(order, e.chat)
		end
		table.insert(by[e.chat], e)
	end
	local known = chats:peek()
	table.sort(order, function(a: string, b: string): boolean
		if (a == here) ~= (b == here) then
			return a == here
		end
		local ua, ub = if known[a] then known[a].updated else 0, if known[b] then known[b].updated else 0
		if ua ~= ub then
			return ua > ub
		end
		return a < b
	end)
	local out: { any } = {}
	for _, chat in order do
		table.insert(out, { key = `chat:{chat}`, kind = "chat", chat = chat })
		for _, e in by[chat] do
			table.insert(out, { key = `tab:{e.tab.id}`, kind = "tab", entry = e })
		end
	end
	return out
end

local function heading(chat: string, here: string?): Node
	local c = chats:peek()[chat]
	return ui.row {
		h = SEC_H,
		px = "$space.2",
		pt = ui.raw(6, "the mockup's section"),
		gap = ui.raw(5, "the mockup's section"),
		items = "center",
		text_size = ui.raw(11, "background.rs shells heading"),
		color = "$text.secondary",
		FadeText { if c then c.title else "", literal = true, min_w = 0, shrink = 1, weight = "$font.weight.medium", color = "$text.primary" },
		if chat == here
			then ui.text { locale.t("chat.terminals.here"), shrink = 0, wrap = false, px = ui.raw(5, "the mockup's tag"), rounded = "$radius.sm", bg = "$zeron.tone.accent.wash", color = "$zeron.tone.accent.ink" }
			else nil,
		ui.show(function(): boolean
			return Terminal.where(chat) ~= nil
		end, ui.row {
			gap = ui.raw(4, "the mockup's section"),
			items = "center",
			shrink = 0,
			Icon { name = "git-branch", size = 12 },
			ui.text { function(): string
				return Terminal.where(chat) or ""
			end, literal = true, wrap = false },
		}),
	}
end

local function row(e: Entry, clock: any, on_open: (Entry) -> ()): Node
	return ui.column {
		class = "pills-terminal-row",
		h = ROW_H,
		justify = "center",
		gap = ui.raw(2, "the mockup's row"),
		px = "$space.2",
		rounded = "$zeron.composer.tray.row_radius",
		cursor = "pointer",
		hover = { bg = "$hover" },
		role = "button",
		label = function(): string
			local c = chats:get()[e.chat]
			return if c then `{Terminal.label(e.tab)}, {c.title}` else Terminal.label(e.tab)
		end,
		on_click = function()
			on_open(e)
		end,
		ui.row {
			gap = "$space.2",
			items = "center",
			glyph(e, clock.frame),
			FadeText {
				function(): string
					return Terminal.label(e.tab)
				end,
				literal = true,
				grow = 1,
				basis = 0,
				min_w = 0,
				text_size = ui.raw(12.5, "the mockup's row"),
				color = "$text.primary",
			},
			ui.text {
				function(): string
					return meta(e, clock.now:get())
				end,
				shrink = 0,
				tabular = true,
				wrap = false,
				text_size = ui.raw(11.5, "background.rs shell row"),
				color = function(): string
					return if (M.status(e)) == "failed" then "$danger" else "$text.secondary"
				end,
			},
		},
		FadeText {
			function(): string
				return line_of(e)
			end,
			literal = true,
			pl = ui.raw(20, "background.rs shell row"),
			font = "$font.mono",
			text_size = ui.raw(10.5, "background.rs shell row"),
			color = "$text.secondary",
		},
	}
end

local Card = ui.component(function(props: { here: () -> string?, clock: any, on_open: (Entry) -> () }): Node
	local lines = ui.computed(function(): { any }
		return lines_of(M.entries:get(), props.here())
	end)
	local function height(l: any): number
		return if l.kind == "chat" then SEC_H else ROW_H
	end
	local function total(): number
		local h = 0
		for _, l in lines:get() do
			h += height(l)
		end
		return h
	end
	return ui.column {
		id = "pills-terminals-card",
		w_full = true,
		p = ui.raw(4, "the shells menu's inset"),
		ui.row {
			h = HEAD_H,
			px = "$space.2",
			items = "center",
			text_size = ui.raw(11, "background.rs shells heading"),
			color = "$text.secondary",
			ui.text { locale.t("chat.terminals.title"), grow = 1, wrap = false, weight = "$font.weight.semibold", color = "$text.primary" },
			ui.text { function(): string
				local n = 0
				for _, l in lines:get() do
					if l.kind == "chat" then
						n += 1
					end
				end
				return locale.s("chat.terminals.summary", { n = count("working"), chats = n })
			end, wrap = false },
		},
		ui.div {
			w_full = true,
			h = function(): number
				return math.min(total(), LIST_MAX)
			end,
			ui.list {
				w_full = true,
				h_full = true,
				data = lines,
				key = function(l: any): string
					return l.key
				end,
				heights = function(): { number }
					local out: { number } = {}
					for i, l in lines:get() do
						out[i] = height(l)
					end
					return out
				end,
				overscroll = "contain",
				role = "list",
				row = function(l: any): Node
					if l.kind == "chat" then
						return heading(l.chat, props.here())
					end
					return row(l.entry, props.clock, props.on_open)
				end,
			},
		},
	}
end)

function M.shown(): boolean
	return #M.entries:get() > 0
end

function M.Pill(props: { open: any, width: () -> number, here: () -> string? }): Node
	local running = ui.computed(function(): number
		return count("working")
	end)
	local failed = ui.computed(function(): number
		return count("failed")
	end)
	local clock = P.clock(function(): boolean
		return running:get() > 0
	end)
	ui.effect(function()
		if #M.entries:get() > 0 then
			poll(M.entries:peek())
			ui.every(POLL_MS, function()
				poll(M.entries:peek())
			end)
		end
	end)
	ui.effect(function()
		local was = started:peek()
		local now: { [string]: number } = {}
		local moved = false
		for _, e in M.entries:get() do
			if (M.status(e)) == "working" then
				now[e.tab.id] = was[e.tab.id] or os.time()
				moved = moved or was[e.tab.id] == nil
			end
		end
		for id in was do
			moved = moved or now[id] == nil
		end
		if moved then
			started:set(now)
		end
	end)
	ui.effect(function()
		if #M.entries:get() == 0 and props.open:peek() then
			props.open:set(false)
		end
	end)
	local function words(): string
		local n = running:get()
		return if n > 0 then locale.s("chat.terminals.running", { n = n }) else locale.s("chat.terminals.count", { n = #M.entries:get() })
	end
	local pill = P.Pill {
		id = "pills-terminals",
		class = "pills-pill",
		label = words,
		active = function(): boolean
			return props.open:get()
		end,
		expanded = function(): boolean
			return props.open:get()
		end,
		on_click = function()
			props.open:set(not props.open:peek())
		end,
		ui.div { shrink = 0, Icon { name = "terminal", size = 14 } },
		ui.show(function(): boolean
			return running:get() > 0
		end, P.Dots { frame = clock.frame }),
		ui.text { words, id = "pills-terminals-words", wrap = false },
		ui.show(function(): boolean
			return failed:get() > 0
		end, ui.div { id = "pills-terminals-failed", shrink = 0, status.Mark { mark = "cross", ink = "$danger", size = 10 } }),
	}
	local function open(e: Entry)
		props.open:set(false)
		M.jump(e.chat, e.tab.id, props.here())
	end
	return ui.popover(Menu.panel {
		class = "pills-terminals-panel",
		open = props.open,
		anchor = pill,
		w = function(): number
			return math.min(CARD_W, props.width())
		end,
		placement = { side = "top", align = "start", offset = 8 },
		build = function(): Node
			return P.while_open(props.open, function(): Node
				return Card { here = props.here, clock = clock, on_open = open }
			end)
		end,
	})
end

return M
