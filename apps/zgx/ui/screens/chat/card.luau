--!strict
local Icon = require("@ds/icon")
local SidebarIcon = require("@ds/sidebar_icon")
local Tooltip = require("@ds/tooltip")
local control = require("@ds/control")
local glass = require("@ds/glass")
local locale = require("@ds/locale")
local motion = require("@ds/motion")
local sessions = require("@account/sessions")
local Actions = require("@app/screens/panel/actions")
local panel_state = require("@app/screens/panel/state")
local files = require("@app/screens/files/api")
local boundary = require("@app/screens/shell/boundary")
local fit = require("@app/screens/shell/fit")
local shell_view = require("@app/screens/shell/view")
local route = require("@app/screens/shell/route")
local BotMenu = require("@app/screens/bots/menu")
local AgentMark = require("@ds/agent_mark")
local P = require("@ds/pills")
local status = require("@ds/status")
local Pills = require("@app/screens/chat/pills")
local Roster = require("@app/screens/chat/roster")
local Shared = require("@app/screens/chat/shared")
local instructions = require("@app/screens/instructions/store")
local InstructionsDialog = require("@app/screens/instructions/dialog")
local memory = require("@app/screens/memory/store")
local MemoryDialog = require("@app/screens/memory/dialog")
local Goal = require("@app/screens/chat/goal")
local AgentLog = require("@ds/agent_log")
local Segmented = require("@ds/segmented")
local ActivityLog = require("@app/screens/chat/activity_log")

local M = {}

M.W = 272
-- Activity's width: affectUI's wide form, the time beside each row and the
-- task in the head. Where the chat can't give that much room it keeps M.W
-- and the log takes its narrow form.
local WIDE = 440
local GAP = 18
local ROOM = 760
local WIDE_ROOM = ROOM + WIDE - M.W
local OPEN_MS, CLOSE_MS, SHIFT_MS = 160, 100, 200
local EASE = "cubicBezier(.2, .8, .2, 1)"
local WHY = "the mockup's sidecar card"

M.open = ui.persist("chat_card_open", false)
M.room = ui.shared("chat.card.room", 0)
M.view = ui.persist("chat_card_view", "threads")

M.wide = ui.computed(function(): boolean
	return M.view:get() == "activity" and M.room:get() >= WIDE_ROOM
end)
M.width = ui.computed(function(): number
	return if M.wide:get() then WIDE else M.W
end)

M.shift = motion.tween(
	ui.computed(function(): number
		return if M.open:get() and route.session:get() ~= nil and M.room:get() >= ROOM then M.width:get() + GAP else 0
	end),
	{ duration = SHIFT_MS, ease = EASE }
)

local function chat_of(id: string?): sessions.Chat?
	for _, c in sessions.now:get().chats do
		if c.id == id then
			return c
		end
	end
	local child = if id then sessions.child(id) else nil
	return if Roster.is_thread(child) then child :: any else nil
end

local function device_of(id: string?): sessions.Device?
	for _, d in sessions.now:get().devices do
		if d.id == id then
			return d
		end
	end
	return nil
end

local function git_on(c: sessions.Chat?): boolean
	if not c then
		return false
	end
	for _, p in sessions.now:get().projects do
		if p.id == c.project then
			return p.git == true
		end
	end
	return false
end

local function panel(): any
	return (boundary.load("@app/screens/panel"))
end

type RowProps = {
	id: string,
	icon: string | () -> string,
	-- Its glyph's ink (another device's hue), where not the label's.
	ink: (() -> string?)?,
	label: () -> string,
	trail: Node?,
	menu: boolean?,
	muted: boolean?,
	on_click: (() -> ())?,
}

local function row(props: RowProps): Node
	local act = props.on_click
	return ui.row {
		id = props.id,
		w_full = true,
		h = ui.raw(34, WHY),
		px = ui.raw(10, WHY),
		gap = ui.raw(11, WHY),
		items = "center",
		rounded = "$zeron.corner.9",
		role = if act then "button" else nil,
		label = props.label,
		focusable = act ~= nil,
		cursor = if act then "pointer" else "default",
		hover = if act then { bg = "$hover" } else nil,
		focus = if act then control.ring else nil,
		on_click = act,
		on_key = function(e: any): boolean?
			if act and (e.key == "Enter" or e.key == " ") and not (e.cmd or e.ctrl or e.alt) then
				act()
				return true
			end
			return nil
		end,
		ui.row {
			shrink = 0,
			color = function(): string
				local ink = if props.ink then props.ink() else nil
				return ink or (if props.muted then "$text.secondary" else "$text.primary")
			end,
			ui.presence(function(): string
				local icon = props.icon
				return if type(icon) == "function" then icon() else icon
			end, function(name: string): Node
				return Icon { name = name :: any, size = ui.raw(17, WHY) }
			end),
		},
		ui.text {
			props.label,
			literal = true,
			truncate = true,
			grow = 1,
			min_w = 0,
			text_size = ui.raw(13.5, WHY),
			color = if props.muted then "$text.secondary" else "$text.primary",
		},
		props.trail,
		if props.menu
			then ui.row { shrink = 0, color = "$text.secondary", Icon { name = "lucide-chevron-down", size = 14 } }
			else nil,
	}
end

local SHOWN = 6
local ROW, HEAD, RULE = 34, 28, 13
local BODY_MAX, FOLD_MS = 272, 200
local DOT = { working = "$info", completed = "$success", failed = "$danger", stopped = "$text.tertiary" }

local function short(r: any, now: number): string
	local said = Roster.state_text(r, now)
	return if r.asking then said else (string.match(said, "^%S+")) or ""
end

local ThreadRow = ui.component(function(props: { run: any, clock: any }): Node
	local r = props.run
	local hot = ui.use_state(false)
	return ui.row {
		class = "chat-card-thread",
		w_full = true,
		h = ui.raw(34, WHY),
		px = ui.raw(10, WHY),
		gap = ui.raw(11, WHY),
		items = "center",
		rounded = "$zeron.corner.9",
		role = "button",
		label = r.title,
		focusable = true,
		cursor = "pointer",
		hover = { bg = "$hover" },
		focus = control.ring,
		on_hover = function(inside: boolean)
			hot:set(inside)
		end,
		on_click = function()
			Pills.open_run(r)
		end,
		ui.div {
			relative = true,
			w = ui.raw(17, WHY),
			h = ui.raw(17, WHY),
			shrink = 0,
			items = "center",
			justify = "center",
			AgentMark { label = r.mark or "agent", mark = r.mark, icon = r.icon, size = 15, bare = true },
			ui.div {
				absolute = true,
				right = -5,
				bottom = -5,
				w = 12,
				h = 12,
				items = "center",
				justify = "center",
				rounded = "$radius.full",
				bg = "$surface.overlay",
				if r.asking then status.Mark { mark = "ask", ink = "$warning", size = 9 }
					elseif r.state == "working" then status.Loading { ink = DOT.working, size = 9 }
					elseif r.state == "completed" then status.Mark { mark = "tick", ink = DOT.completed, size = 9 }
					elseif r.state == "failed" then status.Mark { mark = "cross", ink = DOT.failed, size = 9 }
					else ui.div { w = 6, h = 6, rounded = "$radius.full", bg = "$text.tertiary" },
			},
		},
		ui.text { r.title, literal = true, truncate = true, grow = 1, min_w = 0, text_size = ui.raw(13.5, WHY), color = "$text.primary" },
		ui.div {
			relative = true,
			shrink = 0,
			items = "center",
			ui.text {
				function(): string
					return short(r, props.clock.now:get())
				end,
				wrap = false,
				tabular = true,
				text_size = ui.raw(11.5, WHY),
				color = if r.asking then "$warning" else "$text.tertiary",
				opacity = function(): number
					return if r.stoppable and hot:get() then 0 else 1
				end,
			},
			ui.show(function(): boolean
				return hot:get()
			end, ui.row {
				absolute = true,
				right = -4,
				items = "center",
				if r.stoppable
					then P.Stop { label = locale.s("ds.composer_dock.stop_named", { name = r.title }), on_click = function()
						Pills.stop_run(r)
					end }
					else nil,
			}),
		},
		ui.show(function(): boolean
			return hot:get() and not r.stoppable
		end, ui.row { shrink = 0, color = "$text.secondary", Icon { name = "arrow-right", size = 12 } }),
	}
end)

local function heading(text: () -> string): Node
	return ui.row {
		w_full = true,
		h = ui.raw(28, WHY),
		px = ui.raw(10, WHY),
		items = "center",
		ui.text { text, wrap = false, text_size = ui.raw(11, WHY), color = "$text.tertiary" },
	}
end

local function divider(): Node
	return ui.div { h = 1, mx = ui.raw(4, WHY), my = ui.raw(6, WHY), bg = "$zeron.divider.line" }
end

local Threads = ui.component(function(props: { session: () -> string? }): Node
	local runs = ui.computed(function(): { any }
		local out: { any } = {}
		for _, r in Pills.window_runs().listed do
			if r.depth == 0 then
				table.insert(out, r)
			end
		end
		table.sort(out, function(a: any, b: any): boolean
			return (a.started or 0) > (b.started or 0)
		end)
		return out
	end)
	local opener = ui.computed(function(): string?
		local id = props.session()
		local c = if id then sessions.child(id) else nil
		return if c and Roster.is_thread(c) then c.created_by else nil
	end)
	local clock = P.clock(function(): boolean
		return Roster.working(runs:get()) > 0
	end)
	local more = ui.use_state(false)
	local previous_open = ui.use_state(false)
	local function split(): ({ any }, { any }, { any })
		local live, done, side = {}, {}, {}
		for _, r in runs:get() do
			if r.child == "side_chat" then
				table.insert(side, r)
			elseif r.state == "working" then
				table.insert(live, r)
			else
				table.insert(done, r)
			end
		end
		return live, done, side
	end
	local function rows(list: { any }, from: number?, to: number?): Node
		local out: { Node } = {}
		for i = from or 1, math.min(to or #list, #list) do
			table.insert(out, ThreadRow { run = list[i], clock = clock })
		end
		return ui.column { w_full = true, table.unpack(out) }
	end
	local sig = ui.computed(function(): string
		local parts = { opener:get() or "" }
		for _, r in runs:get() do
			table.insert(parts, `{r.id}:{r.state}:{r.asking == true}:{r.stoppable == true}:{r.title}:{r.mark or ""}`)
		end
		return table.concat(parts, "\n")
	end)
	return ui.presence(function(): string
		return sig:get()
	end, function(): Node
		local live, done, side = split()
		local owner = opener:peek()
		if not owner and #live + #done + #side == 0 then
			return ui.row {
				id = "chat-card-threads-none",
				w_full = true,
				h = ui.raw(34, WHY),
				px = ui.raw(10, WHY),
				items = "center",
				ui.text { locale.t("chat.card.no_threads"), wrap = false, text_size = ui.raw(12.5, WHY), color = "$text.tertiary" },
			}
		end
		local p = if owner then Shared.chat_of(owner) else nil
		local body_h = motion.tween(
			ui.computed(function(): number
				local open_more = more:get() or #live <= SHOWN
				local h = (if open_more then #live else SHOWN + 1) * ROW
				if #done > 0 then
					h += ROW + (if previous_open:get() then #done * ROW else 0)
				end
				if #side > 0 then
					h += RULE + HEAD + #side * ROW
				end
				return math.min(h, BODY_MAX)
			end),
			{ duration = FOLD_MS, ease = EASE }
		)
		return ui.column {
			id = "chat-card-threads",
			w_full = true,
			if owner
				then row {
					id = "chat-card-opener",
					icon = "lucide-corner-down-right",
					label = function(): string
						return if p then p.title else locale.s("chat.lane_tab.this_chat")
					end,
					trail = ui.text { locale.t("chat.card.opened_by"), wrap = false, text_size = ui.raw(11.5, WHY), color = "$text.tertiary" },
					on_click = function()
						route.open_session(owner)
					end,
				}
				else nil,
			ui.scroll {
				id = "chat-card-threads-list",
				w_full = true,
				h = body_h,
				ui.column {
					w_full = true,
					rows(live, 1, SHOWN),
					if #live > SHOWN
						then ui.show(function(): boolean
							return more:get()
						end, function(): Node
							return rows(live, SHOWN + 1)
						end)
						else nil,
					if #live > SHOWN
						then ui.show(function(): boolean
							return not more:get()
						end, function(): Node
							return row {
								id = "chat-card-threads-more",
								icon = "lucide-chevron-down",
								muted = true,
								label = function(): string
									return locale.s("chat.card.show_more", { n = #live - SHOWN })
								end,
								on_click = function()
									more:set(true)
								end,
							}
						end)
						else nil,
					if #done > 0
						then row {
							id = "chat-card-previous",
							icon = "lucide-bot",
							muted = true,
							label = function(): string
								return locale.s("chat.card.previous")
							end,
							trail = ui.row {
								shrink = 0,
								gap = "$space.2",
								items = "center",
								color = "$text.secondary",
								ui.show(function(): boolean
									return not previous_open:get()
								end, function(): Node
									return ui.text { tostring(#done), wrap = false, text_size = ui.raw(11.5, WHY), color = "$text.tertiary" }
								end),
								ui.div {
									rotate = motion.tween(ui.computed(function(): number
										return if previous_open:get() then 0 else -90
									end), { duration = FOLD_MS, ease = EASE }),
									Icon { name = "lucide-chevron-down", size = 14 },
								},
							},
							on_click = function()
								previous_open:set(not previous_open:peek())
							end,
						}
						else nil,
					if #done > 0
						then ui.show(function(): boolean
							return previous_open:get()
						end, function(): Node
							return rows(done)
						end)
						else nil,
					if #side > 0 then divider() else nil,
					if #side > 0 then heading(function(): string
						return locale.s("chat.card.side_chats")
					end) else nil,
					if #side > 0 then rows(side) else nil,
				},
			},
		}
	end, { w_full = true })
end)

-- Threads or Activity under the card's rows, one switch over both. Activity
-- is what this chat and the agents it started did (screens/chat/activity_log).
local Section = ui.component(function(props: { session: () -> string? }): Node
	local activity = function(): boolean
		return M.view:get() == "activity"
	end
	local items, pick, ready = ActivityLog.use(props.session, activity)
	local running = ui.computed(function(): number
		local n = 0
		for _, r in Pills.window_runs().listed do
			if r.depth == 0 and r.state == "working" and r.child ~= "side_chat" then
				n += 1
			end
		end
		return n
	end)
	local task = function(): string
		local c = chat_of(props.session())
		return if c then c.title or "" else ""
	end
	return ui.column {
		id = "chat-card-section",
		w_full = true,
		divider(),
		ui.row {
			id = "chat-card-section-head",
			w_full = true,
			px = ui.raw(10, WHY),
			pt = ui.raw(2, WHY),
			pb = ui.raw(2, WHY),
			gap = ui.raw(8, WHY),
			items = "center",
			Segmented {
				id = "chat-card-view",
				label = locale.t("chat.card.view"),
				value = M.view,
				options = {
					{ value = "threads", label = locale.t("chat.card.threads"), id = "chat-card-view-threads" },
					{ value = "activity", label = locale.t("chat.card.activity"), id = "chat-card-view-activity" },
				},
			},
			ui.show(function(): boolean
				return M.wide:get() and task() ~= ""
			end, function(): Node
				return ui.text { task, literal = true, truncate = true, grow = 1, min_w = 0, text_size = "$font.size.md", color = "$text.tertiary" }
			end),
			ui.div { grow = 1 },
			ui.switch(M.view, {
				activity = AgentLog.Sum { items = items },
				threads = ui.show(function(): boolean
					return running:get() > 0
				end, ui.text {
					function(): string
						return locale.s("chat.card.running", { n = running:get() })
					end,
					wrap = false,
					tabular = true,
					text_size = ui.raw(12, WHY),
					color = "$text.tertiary",
				}),
			}),
		},
		-- Keyed by chat in Activity once its rows are loaded, so another
		-- chat's log mounts at rest instead of drawing every row in.
		ui.presence(function(): string
			local view = M.view:get()
			return if view == "activity" and ready() then `activity:{props.session() or ""}` else view
		end, function(view: string): Node
			if string.sub(view, 1, 8) == "activity" then
				return AgentLog.Log {
					items = items,
					wide = function(): boolean
						return M.wide:get()
					end,
					max_h = BODY_MAX + 128,
					open = function(ref: string)
						route.open_session(ref)
					end,
					pick = pick,
				}
			end
			return Threads { session = props.session }
		end, { w_full = true, enter = { opacity = { 0, 1 }, duration = 140 }, exit = { opacity = 0, duration = 90 }, mode = "wait" }),
	}
end)

M.Card = ui.component(function(props: { session: () -> string? }): Node
	local function chat(): sessions.Chat?
		return chat_of(props.session())
	end
	local function target(): any?
		local c = chat()
		local root = if c then c.work_path or c.cwd else nil
		return if c and root then { chat = c.id, device = c.device, root = root } else nil
	end
	local function local_folder(): boolean
		local c = chat()
		local d = if c then device_of(c.device) else nil
		return target() ~= nil and d ~= nil and d.here == true
	end
	local function open_changes()
		local sid = props.session()
		local p = panel()
		if sid and p and p.open_plugin_tab then
			p.open_plugin_tab({ id = sid }, {
				plugin = "git",
				kind = "git-changes",
				title = locale.s("chat.card.changes"),
				icon = "file-diff",
				data = { session = sid },
			})
			shell_view.set_files(true)
		end
	end

	local bound = Actions.bind(props.session, function(title: string, run: { [string]: any })
		local sid = props.session()
		if sid then
			panel_state.open(`chat:{sid}`, "terminal", { title = title, run = run })
			shell_view.set_files(true)
		end
	end)
	local function instructions_value(): any
		local c = chat()
		return if c and instructions.folder(c) then instructions.row_value(c.id) else nil
	end
	ui.effect(function()
		local c = chat()
		if c and instructions.folder(c) then
			instructions.ensure(c.id, c.turn)
		end
	end)
	local function memory_value(): string?
		local c = chat()
		return if memory.claude(c) and c then memory.row_value(c.id) else nil
	end
	ui.effect(function()
		local c = chat()
		if memory.claude(c) and c then
			memory.ensure(c.id, c.turn)
		end
	end)
	local actions_open = ui.use_state(false)
	local function action_items(): { BotMenu.Entry }
		local out: { BotMenu.Entry } = {}
		for _, a in bound.list:get() do
			table.insert(out, {
				id = `chat-card-action-{a.id}`,
				label = if a.setup then locale.s("panel.home.setup_suffix", { name = a.name }) else a.name,
				icon = Actions.icon(a.icon),
				disabled = not bound.can_run(),
				on_select = function()
					bound.run(a)
				end,
			})
		end
		for _, d in bound.imports:get() do
			table.insert(out, {
				id = `chat-card-import-{d.name}`,
				label = d.name,
				icon = Actions.icon(d.icon),
				value = function(): string
					return locale.s("panel.home.import")
				end,
				on_select = function()
					bound.edit { name = d.name, command = d.command, icon = d.icon, setup = d.setup }
				end,
			})
		end
		if #out > 0 then
			table.insert(out, { separator = true })
		end
		table.insert(out, {
			id = "chat-card-add-action",
			label = locale.s("panel.home.add_action"),
			icon = "plus",
			on_select = function()
				bound.edit(nil)
			end,
		})
		return out
	end

	local slot_session = ui.use_state(nil :: any)
	ui.effect(function()
		local c = chat()
		local now = if c and (c.live_branch or c.branch or "") ~= "" then c.id else nil
		local was = slot_session:peek()
		if (if was then was.session else nil) ~= now then
			slot_session:set(if now then { session = now } else nil)
		end
	end)

	return ui.column(glass.style({
		id = "chat-card",
		w = motion.tween(M.width, { duration = SHIFT_MS, ease = EASE }),
		p = ui.raw(6, WHY),
		rounded = "$zeron.corner.16",
		origin = { 1, 0 },
		pointer_events = "auto",
		Goal.Section { chat = props.session, rule = divider },
		row {
			id = "chat-card-device",
			icon = function(): string
				local c = chat()
				local d = if c then device_of(c.device) else nil
				return if d then sessions.device_icon(d.platform) else "laptop"
			end,
			ink = function(): string?
				local c = chat()
				local look = if c then sessions.device_look(c.device) else nil
				return if look then look.ink else nil
			end,
			label = function(): string
				local c = chat()
				local d = if c then device_of(c.device) else nil
				local look = if c then sessions.device_look(c.device) else nil
				if look and look.offline then
					return `{look.name} {locale.s("ds.device.offline")}`
				end
				return if d then d.name else locale.s("sidecar.local")
			end,
			trail = ui.show(
				local_folder,
				ui.row {
					id = "chat-card-folder",
					role = "button",
					label = locale.t("chat.card.reveal", { platform = locale.platform() }),
					tooltip = Tooltip { locale.t("chat.card.reveal", { platform = locale.platform() }) },
					focusable = true,
					cursor = "pointer",
					shrink = 0,
					w = 24,
					h = 24,
					items = "center",
					justify = "center",
					rounded = "$radius.md",
					color = "$text.secondary",
					hover = { bg = "$hover", color = "$text.primary" },
					focus = control.ring,
					on_click = function()
						local t = target()
						if t then
							files.reveal(t, ""):after(function() end, function() end)
						end
					end,
					Icon { name = "folder", size = 15 },
				}
			),
		},
		ui.show(
			local_folder,
			row {
				id = "chat-card-open-in",
				icon = "lucide-box",
				label = function(): string
					return locale.s("chat.card.open_in", { app = locale.s("chat.card.finder", { platform = locale.platform() }) })
				end,
				on_click = function()
					local t = target()
					if t then
						files.open_external(t, ""):after(function() end, function() end)
					end
				end,
			}
		),
		ui.show(
			function(): boolean
				return bound.place() ~= nil
			end,
			BotMenu.Popup {
				open = actions_open,
				label = locale.t("sidecar.actions"),
				width = M.W - 12,
				placement = { side = "bottom", align = "start", offset = 4 },
				items = action_items,
				anchor = row {
					id = "chat-card-actions",
					icon = "lucide-wrench",
					label = function(): string
						return locale.s("sidecar.actions")
					end,
					menu = true,
					on_click = function()
						actions_open:set(not actions_open:peek())
					end,
				},
			}
		),
		ui.show(
			function(): boolean
				local c = chat()
				return c ~= nil and instructions.folder(c) ~= nil
			end,
			row {
				id = "chat-card-instructions",
				icon = "document",
				label = function(): string
					return locale.s("instructions.row.label")
				end,
				trail = ui.text {
					function(): string
						local v = instructions_value()
						return if v then v.text or "" else ""
					end,
					id = "chat-card-instructions-value",
					literal = true,
					shrink = 0,
					wrap = false,
					text_size = "$font.size.sm",
					color = function(): string
						local v = instructions_value()
						return if v and v.color then v.color else "$text.tertiary"
					end,
				},
				on_click = function()
					local sid = props.session()
					if sid then
						InstructionsDialog.open(sid)
					end
				end,
			}
		),
		ui.show(
			function(): boolean
				return memory_value() ~= nil
			end,
			row {
				id = "chat-card-memory",
				icon = "duo-book",
				label = function(): string
					return locale.s("memory.row.label")
				end,
				trail = ui.text {
					function(): string
						return memory_value() or ""
					end,
					id = "chat-card-memory-value",
					literal = true,
					shrink = 0,
					wrap = false,
					text_size = "$font.size.sm",
					color = "$text.tertiary",
				},
				on_click = function()
					local sid = props.session()
					if sid then
						MemoryDialog.open(sid)
					end
				end,
			}
		),
		ui.show(
			function(): boolean
				return git_on(chat())
			end,
			ui.column {
				w_full = true,
				ui.div { h = 1, mx = ui.raw(4, WHY), my = ui.raw(6, WHY), bg = "$zeron.divider.line" },
				row {
					id = "chat-card-branch",
					icon = "git-branch",
					label = function(): string
						local c = chat()
						local b = if c then c.live_branch or c.branch else nil
						return if b and b ~= "" then b else locale.s("sidecar.no_branch")
					end,
				},
				row {
					id = "chat-card-commit",
					icon = "pull-request",
					label = function(): string
						return locale.s("chat.card.commit")
					end,
					on_click = open_changes,
				},
				row {
					id = "chat-card-changes",
					icon = "file-diff",
					muted = true,
					label = function(): string
						return locale.s("chat.card.changes")
					end,
					on_click = open_changes,
					trail = ui.row {
						id = "chat-card-changes-slot",
						shrink = 0,
						items = "center",
						provide = { panel_branch = slot_session },
						ui.slot("zeron.panel.branch", { direction = "row", items = "center" }),
					},
				},
			}
		),
		Section { session = props.session },
		bound.dialogs,
	}, "popup"))
end)

local function toggle(id: string, label: string, on: () -> boolean, glyph: Node, on_click: () -> ()): Node
	return ui.row {
		id = id,
		role = "button",
		label = locale.t(label),
		tooltip = Tooltip { locale.t(label) },
		selected = on,
		focusable = true,
		cursor = "pointer",
		w = ui.raw(28, WHY),
		h = ui.raw(26, WHY),
		items = "center",
		justify = "center",
		rounded = "$zeron.corner.7",
		bg = function(): string
			return if on() then "$zeron.secondary.bg" else "#00000000"
		end,
		color = function(): string
			return if on() then "$text.primary" else "$text.secondary"
		end,
		hover = { bg = "$hover", color = "$text.primary" },
		focus = control.ring,
		on_click = on_click,
		on_key = function(e: any): boolean?
			if (e.key == "Enter" or e.key == " ") and not (e.cmd or e.ctrl or e.alt) then
				on_click()
				return true
			end
			return nil
		end,
		glyph,
	}
end

M.Corner = ui.component(function(props: { session: () -> string? }): Node
	local reduced = motion.reduced_now()
	local close_ms = math.max(motion.ms(CLOSE_MS), 1)
	local held = ui.use_state(M.open:peek())
	ui.effect(function()
		local drawn = if M.open:get() then props.session() else nil
		if Goal.card_chat:peek() ~= drawn then
			Goal.card_chat:set(drawn)
		end
	end)
	ui.on_cleanup(function()
		Goal.card_chat:set(nil)
	end)
	local at = ui.computed(function(): number
		return if M.open:get() then 1 else 0
	end)
	ui.effect(function()
		if M.open:get() then
			held:set(true)
		else
			ui.after(close_ms, function()
				if not M.open:peek() then
					held:set(false)
				end
			end)
		end
	end)
	return ui.div {
		id = "chat-corner",
		absolute = true,
		z = 1,
		right = ui.raw(10, WHY),
		top = ui.raw(8, WHY),
		pointer_events = "none",
		ui.show(
			function(): boolean
				return props.session() ~= nil
			end,
			ui.column {
				items = "end",
				gap = ui.raw(10, WHY),
				pointer_events = "none",
				ui.row {
					id = "chat-toggles",
					role = "toolbar",
					label = locale.t("chat.card.toggles"),
					p = ui.raw(2, WHY),
					gap = ui.raw(2, WHY),
					rounded = "$zeron.corner.9",
					border = 1,
					border_color = "$border",
					bg = "$zeron.outlined",
					pointer_events = "auto",
					toggle("chat-toggle-card", "chat.card.toggle_card", function(): boolean
						return M.open:get()
					end, Icon { name = "card-lines" :: any, size = 16 }, function()
						M.open:set(not M.open:peek())
					end),
					toggle("chat-toggle-terminal", "chat.card.toggle_terminal", function(): boolean
						local p = panel()
						return p ~= nil and p.terminal_shown ~= nil and p.terminal_shown()
					end, Icon { name = "dock-bottom" :: any, size = 16 }, function()
						local p = panel()
						if p and p.toggle_terminal then
							p.toggle_terminal()
						end
					end),
					toggle(
						"chat-toggle-panel",
						"chat.card.toggle_panel",
						function(): boolean
							return shell_view.files:get() == true
						end,
						SidebarIcon {
							open = shell_view.files :: any,
							side = "right",
							size = 16,
							ink = (function(): string
								return if shell_view.files:get() == true then "$text.primary" else "$text.secondary"
							end) :: any,
						},
						fit.toggle_panel
					),
				},
				ui.div {
					origin = { 1, 0 },
					opacity = ui.tween(at, { duration = close_ms, ease = "outQuad" }),
					scale = ui.tween(at, { from = if reduced then 1 else 0.96, to = 1, duration = close_ms, ease = "outQuad" }),
					ui.presence(function(): string
						return if held:get() then "open" else "shut"
					end, function(which: string): Node
						if which == "shut" then
							return ui.div {}
						end
						return M.Card { session = props.session }
					end, {
						enter = if reduced
							then { opacity = { 0, 1 }, duration = 120 }
							else { opacity = { 0, 1 }, scale = { 0.96, 1 }, y = { -4, 0 }, duration = OPEN_MS, ease = EASE },
					}),
				},
			}
		),
	}
end)

return M
