-- The chats that share a lead's tab: the count on it, and the list that count opens.

local ds = require("@ds")
local EditorMenu = require("@ds/editor_menu")
local Menu = require("@ds/menu")
local motion = require("@ds/motion")
local SessionRow = require("@ds/session_row")
local status = require("@ds/status")
local sessions = require("@account/sessions")
local delegates = require("@app/screens/shell/delegates")
local route = require("@app/screens/shell/route")
local frame = require("@app/screens/shell/frame")

local M = {}

-- How much wider the count makes a tab.
M.COUNT_W = 70

local W, ROWS, H = 300, 10, 24
local SECTION: { [string]: string } = {
	approval = "needs",
	input = "needs",
	failed = "needs",
	limited = "needs",
	working = "working",
	waiting = "working",
	connecting = "working",
	plan = "working",
}

type Line = { key: string, kind: string, id: string?, first: boolean? }
export type Host = { lead: () -> string?, chat: (id: string) -> any, mark: (id: string) -> Node }

function M.members(lead: string?): { string }
	return if lead then delegates.groups:get()[lead] or {} else {}
end

function M.pressing(lead: string?, chat: (id: string) -> any): string?
	local best: string? = nil
	for _, id in M.members(lead) do
		local c = chat(id)
		local kind = if c then c.status else nil
		if kind and SessionRow.URGENCY[kind] and (not best or SessionRow.URGENCY[kind] < SessionRow.URGENCY[best]) then
			best = kind
		end
	end
	return best
end

-- Idle or done, each of them.
function M.at_rest(lead: string, chat: (id: string) -> any): boolean
	for _, id in M.members(lead) do
		local c = chat(id)
		if c and c.status and c.status ~= "done" then
			return false
		end
	end
	return true
end

local function List(host: Host, open: State<boolean>): Node
	local query = ui.use_state("")
	local hi = ui.use_state(nil :: string?)
	local unfolded = ui.use_state(false)
	local offset = ui.use_state(0)
	local function title(id: string): string
		local c = host.chat(id)
		return if c and c.title then c.title else ""
	end
	local sections = ui.computed(function(): { [string]: { string } }
		local out: { [string]: { string } } = { lead = {}, needs = {}, working = {}, done = {} }
		local q = string.lower(query:get())
		local lead = host.lead()
		local stands: { [string]: number } = {}
		for i, id in M.members(lead) do
			local c = host.chat(id)
			if c and (q == "" or string.find(string.lower(title(id)), q, 1, true)) then
				stands[id] = i
				table.insert(out[if id == lead then "lead" else SECTION[c.status or ""] or "done"], id)
			end
		end
		table.sort(out.needs, function(a: string, b: string): boolean
			local x, y = SessionRow.URGENCY[host.chat(a).status], SessionRow.URGENCY[host.chat(b).status]
			return if x ~= y then x < y else stands[a] < stands[b]
		end)
		table.sort(out.done, function(a: string, b: string): boolean
			local x, y = host.chat(a).updated or 0, host.chat(b).updated or 0
			return if x ~= y then x > y else stands[a] < stands[b]
		end)
		return out
	end)
	local function unread(): { string }
		local out: { string } = {}
		for _, id in M.members(host.lead()) do
			local c = host.chat(id)
			if c and c.status == "done" then
				table.insert(out, id)
			end
		end
		return out
	end
	local lines = ui.computed(function(): { Line }
		local by = sections:get()
		local out: { Line } = {}
		local function rows(ids: { string })
			for _, id in ids do
				table.insert(out, { key = id, kind = "chat", id = id })
			end
		end
		rows(by.lead)
		for _, part in { "needs", "working" } do
			if #by[part] > 0 then
				table.insert(out, { key = `::{part}`, kind = part, first = #out == 0 })
				rows(by[part])
			end
		end
		if #by.done > 0 then
			table.insert(out, { key = "::done", kind = "done", first = #out == 0 })
			if unfolded:get() or query:get() ~= "" then
				rows(by.done)
			end
		end
		if #out == 0 then
			table.insert(out, { key = "::none", kind = "none" })
		end
		return out
	end)
	local function shape(): { string }
		local out: { string } = {}
		for _, line in lines:get() do
			table.insert(out, if line.kind == "chat" or line.kind == "none" then "row" else "heading")
		end
		return out
	end
	local row_h = (ui.theme.get("zeron.menu.row") :: number?) or 28
	local field: any = nil
	local function refocus()
		if field then
			field:focus()
		end
	end
	local function go(id: string)
		open:set(false)
		route.open_session(id)
	end
	local function picks(): { string }
		local out: { string } = {}
		for _, line in lines:peek() do
			if line.id then
				table.insert(out, line.id)
			end
		end
		return out
	end
	local function step(by: number)
		local list = picks()
		if #list == 0 then
			return
		end
		local at = table.find(list, hi:peek() or "")
		local id = list[if at then math.clamp(at + by, 1, #list) elseif by > 0 then 1 else #list]
		hi:set(id)
		for i, line in lines:peek() do
			if line.id == id then
				Menu.reveal(offset, shape(), i, ROWS, row_h)
			end
		end
	end
	ui.effect(function()
		local q = query:get()
		hi:set(if q ~= "" then picks()[1] else nil)
		offset:set(0)
	end)
	local function row(id: string): Node
		local function c(): any
			return host.chat(id) or {}
		end
		return Menu.Row {
			id = `tab-group-{id}`,
			role = "option",
			selected = function(): boolean
				local s = route.session:get()
				return s ~= nil and s.id == id
			end,
			bg = function(): string
				local s = route.session:get()
				return if s and s.id == id then "$zeron.popup.selected" else "#00000000"
			end,
			lit = function(): boolean
				return hi:get() == id
			end,
			-- (Moved over it, not the list scrolling it under a pointer at rest.)
			on_pointer_move = function()
				if hi:peek() ~= id then
					hi:set(id)
				end
			end,
			lead = host.mark(id),
			label = function(): string
				return title(id)
			end,
			trail = {
				ui.presence(function(): string
					return c().status or ""
				end, function(kind: string): Node
					return if kind == "" then ui.div {} else SessionRow.state(kind :: any)
				end, { shrink = 0 }),
				ui.text {
					function(): string
						local now = c()
						local at = if SECTION[now.status or ""] == "working" then now.started or now.updated else now.updated
						return if at then status.ago(status.since(at)) else ""
					end,
					shrink = 0,
					tabular = true,
					text_size = "$font.size.sm",
					color = "$text.tertiary",
				},
			},
			on_click = function()
				go(id)
			end,
		}
	end
	local function line_of(key: string): Node
		local part = string.match(key, "^::(.+)$")
		if not part then
			return row(key)
		elseif part == "none" then
			return ui.row {
				h = "$zeron.menu.row",
				px = "$space.2",
				items = "center",
				ui.text { ui.t("shell.tabs.group.none"), text_size = "$font.size.sm", color = "$text.tertiary" },
			}
		elseif part ~= "done" then
			return Menu.Heading { ui.t(`shell.tabs.group.{part}`) }
		end
		local function whole(): boolean
			return unfolded:get() or query:get() ~= ""
		end
		return ui.row {
			w_full = true,
			h = "$zeron.menu.heading",
			shrink = 0,
			items = "center",
			ui.row {
				id = "tab-group-done",
				role = "button",
				label = ui.t("shell.tabs.group.done", { n = function(): number
					return #sections:get().done
				end }),
				expanded = whole,
				grow = 1,
				h_full = true,
				px = "$space.2",
				gap = "$space.1",
				items = "center",
				rounded = "$radius.sm",
				cursor = "pointer",
				color = "$text.tertiary",
				hover = { color = "$text.primary" },
				on_click = function()
					unfolded:set(not unfolded:peek())
					refocus()
				end,
				ui.text { ui.t("shell.tabs.group.done", { n = function(): number
					return #sections:get().done
				end }), tabular = true, text_size = "$font.size.xs", weight = "$font.weight.medium" },
				ui.div {
					rotate = motion.tween(ui.computed(function(): number
						return if whole() then 0 else -90
					end), { duration = 200, ease = "out(3)" }),
					ds.Icon { name = "lucide-chevron-down", size = 12 },
				},
			},
			ui.show(function(): boolean
				return query:get() == "" and #unread() > 0
			end, ui.button {
				id = "tab-group-read",
				label = ui.t("ds.sidebar.group_read"),
				h = 20,
				px = "$space.2",
				py = 0,
				border = 0,
				rounded = "$radius.sm",
				bg = "#00000000",
				hover = { bg = "$hover" },
				cursor = "pointer",
				color = "$text.secondary",
				on_click = function()
					for _, id in unread() do
						sessions.seen(id)
					end
					refocus()
				end,
				ui.text { ui.t("ds.sidebar.group_read"), text_size = "$font.size.xs" },
			}),
		}
	end
	return ui.column {
		id = "tab-group-list",
		w_full = true,
		gap = 0,
		ui.row {
			h = 36,
			px = "$space.3",
			gap = "$space.2",
			items = "center",
			color = "$text.tertiary",
			ds.Icon { name = "search", size = 14 },
			ui.input(EditorMenu.on({
				value = query,
				label = ui.t("shell.tabs.group.find"),
				placeholder = ui.t("shell.tabs.group.find"),
				grow = 1,
				h = 24,
				px = 0,
				border = 0,
				bg = "#00000000",
				focus = { border = 0, outline = 0 },
				text_size = "$font.size.md",
				color = "$text.primary",
				on_key = function(e: any): boolean
					if e.key == "ArrowDown" then
						step(1)
						return true
					elseif e.key == "ArrowUp" then
						step(-1)
						return true
					elseif e.key == "Enter" then
						local id = hi:peek() or picks()[1]
						if id then
							go(id)
						end
						return true
					end
					return false
				end,
				on_mount = function(el: any)
					field = el
					ui.after(0, refocus)
				end,
			})),
		},
		Menu.Rule(),
		Menu.List {
			role = "listbox",
			label = ui.t("shell.tabs.group.heading"),
			offset = offset,
			h = function(): number
				local kinds = shape()
				-- (A heading that leads is counted short of its full height, which these keep.)
				local lead = if kinds[1] == "heading" then (ui.theme.get("space.1") :: number?) or 4 else 0
				return Menu.list_height(kinds, ROWS, row_h) + lead
			end,
			lines = ui.each(lines, function(line: Line): Node
				return line_of(line.key)
			end, {
				key = function(line: Line): string
					return line.key
				end,
				direction = "column",
				gap = "$zeron.list.gap",
			}),
		},
	}
end

local open = ui.state("shell_tab_group_open", false)
local at = ui.state("shell_tab_group_at", { key = "", x = 0, w = 0 })
local shut = { key = "", at = -math.huge }
local PRESS_MS = 250

-- The list of tab `key`'s group, under `el`. (A press on what opened it has shut it already: that one isn't an opening.)
function M.show(key: string, el: any)
	if open:peek() or (shut.key == key and ui.now() - shut.at < PRESS_MS) then
		open:set(false)
		return
	end
	local r = if el then ui.window_rect(el) else nil
	if r then
		at:set({ key = key, x = r.x, w = r.width or r.w or 0 })
		open:set(true)
	end
end
function M.showing(key: string): boolean
	return open:get() and at:get().key == key
end

-- The one list, hung in the bar (`bar`, its height): inside a tab it would be part of the strip's layout.
function M.Popover(host: (key: () -> string) -> Host, bar: number): Node
	Menu.hold_while(open)
	local here = host(function(): string
		return at:get().key
	end)
	return ui.popover(Menu.panel {
		open = function(): boolean
			return open:get()
		end,
		on_close = function()
			open:set(false)
			shut = { key = at:peek().key, at = ui.now() }
		end,
		anchor = ui.div {
			id = "tab-group-anchor",
			absolute = true,
			pointer_events = "none",
			top = 0,
			h = bar,
			left = function(): number
				return at:get().x
			end,
			w = function(): number
				return at:get().w
			end,
		},
		label = ui.t("shell.tabs.group.heading"),
		placement = { side = "bottom", align = "center", offset = 4 },
		w = W,
		ui.show(function(): boolean
			return open:get()
		end, function(): Node
			return List(here, open)
		end),
	})
end

function M.Count(key: string, host: Host): Node
	local hovered = ui.use_state(false)
	local el = ui.ref()
	return ui.row {
		id = `session-tab-{key}-group`,
		ref = el,
		role = "button",
		label = function(): string
			return ui.t("shell.tabs.group.count", { n = #M.members(host.lead()) }):get()
		end,
		expanded = function(): boolean
			return M.showing(key)
		end,
		shrink = 0,
		h = H,
		px = ui.raw(6, "a count in a tab"),
		gap = "$space.1",
		items = "center",
		rounded = "$radius.sm",
		cursor = "pointer",
		color = "$text.primary",
		bg = function(): string
			return frame.row_token(if hovered:get() or M.showing(key) then "selected" else "hover")
		end,
		on_hover = function(inside: boolean)
			hovered:set(inside)
		end,
		on_click = function()
			M.show(key, el:peek())
		end,
		ui.presence(function(): string
			return M.pressing(host.lead(), host.chat) or ""
		end, function(kind: string): Node
			return if kind == "" then ui.div {} else SessionRow.state(kind :: any)
		end, { id = `session-tab-{key}-group-state`, shrink = 0 }),
		ui.text {
			function(): string
				return tostring(#M.members(host.lead()))
			end,
			literal = true,
			tabular = true,
			text_size = ui.raw(12, "Zeron's tab title, at any text size"),
		},
		ui.div {
			rotate = motion.tween(ui.computed(function(): number
				return if M.showing(key) then 180 else 0
			end), { duration = 200, ease = "out(3)" }),
			ds.Icon { name = "lucide-chevron-down", size = 12 },
		},
	}
end

return M
