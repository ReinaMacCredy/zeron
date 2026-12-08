local ds = require("@ds")
local Menu = require("@app/screens/bots/menu")
local locale = require("@ds/locale")
local motion = require("@ds/motion")
local sessions = require("@account/sessions")
local route = require("@app/screens/shell/route")
local store = require("@app/screens/bots/store")
local avatar = require("@app/screens/bots/avatar")
local SessionRow = require("@ds/session_row")
local status = require("@ds/status")

local M = {}

local HOVER_MS = 130
local MOVE = { duration = 460, ease = "cubicBezier(.45, 0, .1, 1)" }
local RING = "$border.subtle"

local function why_not(d: sessions.Device): string?
	if not (d.here or d.online == true) then
		return "offline"
	elseif d.work ~= true then
		return "old"
	elseif d.work_off == true then
		return "off"
	end
	return nil
end

local function homes(bot: store.Bot): { Menu.Entry }
	local home = store.home_of(bot)
	local out: { Menu.Entry } = {}
	for _, d in sessions.computers(sessions.devices:peek(), true) do
		local here = d.id == home
		local why = if here then nil else why_not(d)
		table.insert(out, {
			id = `bot-move-to-{d.id}`,
			label = d.name,
			icon = sessions.device_icon(d.platform),
			disabled = why ~= nil,
			value = if why
				then function(): string
					return locale.s(`chat.where.device.{why}`)
				end
				else nil,
			checked = function(): boolean
				return here
			end,
			on_select = if here or why
				then nil
				else function()
					store.move(bot, d)
				end,
		})
	end
	return out
end

function M.menu(bot: store.Bot): { Menu.Entry }
	local entries: { Menu.Entry } = {
		{
			label = ui.t(if bot.pinned then "bots.menu.unpin" else "bots.menu.pin"),
			icon = "pin",
			on_select = function()
				store.pin(bot.id, not bot.pinned)
			end,
		},
		{
			label = ui.t("bots.menu.edit"),
			icon = "pen",
			on_select = function()
				store.edit(bot)
			end,
		},
		{ separator = true },
		{
			label = ui.t(if bot.archived then "bots.menu.unarchive" else "bots.menu.archive"),
			icon = "archive-minimalistic",
			on_select = function()
				store.archive(bot.id, not bot.archived)
			end,
		},
		{
			label = ui.t("bots.menu.delete"),
			icon = "trash-bin-minimalistic",
			danger = true,
			confirm = ui.t("bots.menu.delete_confirm"),
			on_select = function()
				store.delete(bot.id)
			end,
		},
	}
	if #sessions.computers(sessions.devices:peek(), true) > 1 then
		local moving = store.moving:peek()[bot.id] ~= nil
		table.insert(entries, 3, {
			id = "bot-move",
			label = ui.t("bots.menu.move"),
			icon = "monitor",
			disabled = moving or nil,
			submenu = if moving
				then nil
				else {
					width = 290,
					entries = function(): { Menu.Entry }
						return homes(bot)
					end,
				},
		})
	end
	return entries
end

local function fill(bg: string, shown: any, radius: number, ring: boolean?): Node
	return ui.div {
		absolute = true,
		left = 0,
		right = 0,
		top = 0,
		bottom = 0,
		rounded = ui.raw(radius, "the mockup's row"),
		bg = bg,
		border = if ring then 1 else nil,
		border_color = if ring then RING else nil,
		opacity = ui.tween(shown, { duration = math.max(motion.ms(HOVER_MS), 1), ease = "outQuad" }),
		pointer_events = "none",
	}
end

local function Unread(props: { [any]: any }): Node
	props.w = ui.raw(8, "the mockup's unread dot")
	props.h = ui.raw(8, "the mockup's unread dot")
	props.rounded = "$radius.full"
	props.bg = "$info"
	props.shrink = 0
	return ui.div(props)
end

local function mark(bot: () -> store.Bot, id: string, size: number): Node
	return ui.div {
		layout_id = if motion.reduced_now() then nil else `bot-mark-{id}`,
		w = size,
		h = size,
		shrink = 0,
		avatar.Avatar {
			size = size,
			blinks = avatar.phase(bot().name),
			look = function(): avatar.Look
				return bot().avatar
			end,
		},
	}
end

local function lit(id: string): (any, any)
	local open = ui.computed(function(): boolean
		return store.unfolded:get() == id
	end)
	return open, ui.computed(function(): number
		return if open:get() then 1 else 0
	end)
end

local function hint(bot: () -> store.Bot): string
	local slot = store.slot(bot().id)
	if not slot or slot > 9 then
		return bot().name
	end
	local key = ui.shortcut_text(`alt+shift+{slot}`)
	return `{bot().name}   {key}`
end

local Tile = ui.component(function(props: { bot: store.Bot }): Node
	local id = props.bot.id
	local last = props.bot
	local function bot(): store.Bot
		last = store.find(id) or last
		return last
	end
	local over = ui.use_state(false)
	local menu_open = ui.use_state(false)
	local open, on = lit(id)
	local wash = ui.computed(function(): number
		return if (over:get() or menu_open:get()) and not open:get() then 1 else 0
	end)
	local ref = ui.ref()
	return Menu.Context {
		items = function(): { Menu.Entry }
			return M.menu(bot())
		end,
		label = ui.t("bots.menu.label"),
		focus = ref,
		open = menu_open,
		ui.button {
			id = `bot-row-{id}`,
			ref = ref,
			class = "bot-tile",
			label = function(): string
				return bot().name
			end,
			tooltip = ds.Tooltip {
				function(): string
					return hint(bot)
				end,
			},
			relative = true,
			direction = "column",
			w = ui.raw(74, "the mockup's tile"),
			h = ui.raw(66, "the mockup's tile"),
			gap = ui.raw(5, "the mockup's tile"),
			items = "center",
			justify = "center",
			rounded = ui.raw(11, "the mockup's tile"),
			bg = "#00000000",
			hover = { bg = "#00000000" },
			active = { bg = "$pressed" },
			cursor = "pointer",
			on_hover = function(inside: boolean)
				over:set(inside)
			end,
			on_click = function()
				store.go(bot())
			end,
			fill("$zeron.selected.flat.bg", on, 11, true),
			fill("$hover", wash, 11),
			ui.div {
				relative = true,
				mark(bot, id, 34),
				ui.show(function(): boolean
					return store.unread_of(bot())
				end, Unread { id = `bot-unread-{id}`, absolute = true, right = -2, top = -2 }),
			},
			ui.text {
				function(): string
					return bot().name
				end,
				literal = true,
				truncate = true,
				align = "center",
				w = ui.raw(68, "the mockup's tile"),
				text_size = ui.raw(10.5, "the mockup's tile"),
				color = function(): string
					return if open:get() then "$text.primary" else "$text.secondary"
				end,
			},
		},
	}
end)

local Row = ui.component(function(props: { bot: store.Bot }): Node
	local id = props.bot.id
	local last = props.bot
	local function bot(): store.Bot
		last = store.find(id) or last
		return last
	end
	local over = ui.use_state(false)
	local menu_open = ui.use_state(false)
	local more_open = ui.use_state(false)
	local open, on = lit(id)
	local held = ui.computed(function(): boolean
		return over:get() or menu_open:get() or more_open:get()
	end)
	local wash = ui.computed(function(): number
		return if held:get() and not open:get() then 1 else 0
	end)
	local latest = ui.computed(function(): { text: string?, working: boolean, at: number? }
		return store.latest(bot())
	end)
	local ref = ui.ref()
	return ui.div {
		relative = true,
		w_full = true,
		on_hover = function(inside: boolean)
			over:set(inside)
		end,
		Menu.Context {
			items = function(): { Menu.Entry }
				return M.menu(bot())
			end,
			label = ui.t("bots.menu.label"),
			focus = ref,
			open = menu_open,
			w_full = true,
			ui.button {
				id = `bot-row-{id}`,
				ref = ref,
				class = "bot-row",
				label = function(): string
					return bot().name
				end,
				relative = true,
				w_full = true,
				h = ui.raw(44, "the mockup's row"),
				px = ui.raw(8, "the mockup's row"),
				gap = ui.raw(9, "the mockup's row"),
				items = "center",
				justify = "start",
				rounded = ui.raw(9, "the mockup's row"),
				bg = "#00000000",
				hover = { bg = "#00000000" },
				active = { bg = "$pressed" },
				cursor = "pointer",
				on_click = function()
					store.go(bot())
				end,
				fill("$zeron.selected.flat.bg", on, 9, true),
				fill("$hover", wash, 9),
				mark(bot, id, 28),
				ui.column {
					grow = 1,
					min_w = 0,
					gap = ui.raw(1, "the mockup's row"),
					ui.row {
						w_full = true,
						min_w = 0,
						gap = "$space.2",
						items = "center",
						ui.text {
							function(): string
								return bot().name
							end,
							literal = true,
							truncate = true,
							grow = 1,
							min_w = 0,
							text_size = ui.raw(12.5, "the mockup's row"),
							weight = "$font.weight.semibold",
							color = "$text.primary",
						},
						ui.show(function(): boolean
							return bot().draft == true
						end, ui.text {
							ui.t("bots.draft"),
							id = `bot-draft-{id}`,
							shrink = 0,
							px = ui.raw(6, "the mockup's tag"),
							py = ui.raw(1, "the mockup's tag"),
							rounded = ui.raw(5, "the mockup's tag"),
							bg = "$zeron.secondary.bg",
							text_size = ui.raw(10, "the mockup's tag"),
							weight = "$font.weight.medium",
							color = "$text.secondary",
						}),
						ui.row {
							shrink = 0,
							min_w = ui.raw(16, "the mockup's row"),
							justify = "end",
							items = "center",
							opacity = function(): number
								return if held:get() then 0 else 1
							end,
							ui.show(function(): boolean
								return store.unread_of(bot())
							end, Unread { id = `bot-unread-{id}` }, ui.text {
								function(): string
									local at = latest:get().at
									return if at then locale.ago_short(os.time() - at) else ""
								end,
								literal = true,
								text_size = ui.raw(11, "the mockup's row"),
								color = "$text.tertiary",
							}),
						},
					},
					ui.text {
						function(): string
							local to = store.moving_to(bot())
							if to then
								return locale.s("bots.move.moving", { device = to.name })
							end
							local l = latest:get()
							return if l.working then locale.s("bots.working") else l.text or ""
						end,
						id = `bot-line-{id}`,
						literal = true,
						truncate = true,
						text_size = ui.raw(11.5, "the mockup's row"),
						color = function(): string
							return if latest:get().working or store.moving_to(bot()) then "$info" else "$text.tertiary"
						end,
					},
				},
			},
		},
		ui.div {
			absolute = true,
			right = ui.raw(6, "the mockup's row"),
			top = ui.raw(9, "the mockup's row"),
			opacity = function(): number
				return if held:get() then 1 else 0
			end,
			Menu.Popup {
				open = more_open,
				label = ui.t("bots.menu.label"),
				placement = { side = "right", align = "start", offset = 6 },
				items = function(): { Menu.Entry }
					return M.menu(bot())
				end,
				anchor = ds.IconButton {
					id = `bot-more-{id}`,
					icon = "more-horizontal",
					label = ui.t("bots.menu.label"),
					size = "sm",
					tone = "quiet",
					lit = more_open,
					on_click = ui.toggle(more_open),
				},
			},
		},
	}
end)

local MARK: { [string]: string } = { working = "$info", input = "$warning", approval = "$warning", failed = "$danger" }
local ROW_PX, MARK_SLOT, DOT = 8, 14, 5
local NEST = SessionRow.BEND + SessionRow.REACH + ROW_PX + MARK_SLOT / 2

local function trunk_at(depth: number): number
	return ROW_PX + MARK_SLOT / 2 + (depth - 1) * NEST
end

local function dot_lead(): number
	return ROW_PX + (MARK_SLOT - DOT) / 2
end

function M.ChatRow(first: sessions.Chat, need: boolean?, chats: any?): Node
	local c = first
	local function now(): sessions.Chat
		for _, x in (if chats then chats:get() else {}) :: { sessions.Chat } do
			if x.id == c.id then
				first = x
				break
			end
		end
		return first
	end
	local row = ui.button {
		id = `bot-{if need then "need" else "chat"}-{c.id}`,
		class = "bot-chat",
		label = function(): string
			return now().title
		end,
		w_full = true,
		h = ui.raw(28, "the mockup's chat row"),
		px = ui.raw(ROW_PX, "the mockup's chat row"),
		gap = "$space.2",
		items = "center",
		justify = "start",
		rounded = ui.raw(7, "the mockup's chat row"),
		bg = function(): string
			local r = route.current:get()
			return if not need and r.name == "session" and r.session == c.id then "$zeron.selected.flat.bg" else "#00000000"
		end,
		hover = { bg = "$hover" },
		active = { bg = "$pressed" },
		cursor = "pointer",
		on_click = function()
			route.open_session(c.id)
		end,
		ui.div {
			w = MARK_SLOT,
			h = MARK_SLOT,
			shrink = 0,
			items = "center",
			justify = "center",
			ui.switch(function(): string
				local s = now().status or ""
				return if MARK[s] then s else "quiet"
			end, {
				working = status.Loading { ink = MARK.working, size = 10 },
				input = status.Mark { mark = "ask", ink = MARK.input, size = 10 },
				approval = status.Mark { mark = "ask", ink = MARK.approval, size = 10 },
				failed = status.Mark { mark = "cross", ink = MARK.failed, size = 10 },
				quiet = ui.div { w = if need then 7 else DOT, h = if need then 7 else DOT, rounded = "$radius.full", bg = "$text.tertiary" },
			}),
		},
		ui.text {
			function(): string
				return now().title
			end,
			literal = true,
			truncate = true,
			grow = 1,
			min_w = 0,
			text_size = ui.raw(12, "the mockup's chat row"),
			color = if need then "$text.primary" else "$text.secondary",
		},
		ui.text {
			function(): string
				return locale.ago_short(os.time() - now().updated)
			end,
			literal = true,
			shrink = 0,
			text_size = ui.raw(11, "the mockup's chat row"),
			color = "$text.tertiary",
		},
	}
	local depth = if need then 0 else (first :: any).depth or 0
	if depth == 0 then
		return row
	end
	local function tree(): SessionRow.Tree
		local n = now() :: any
		return {
			trunk = function(): number
				return trunk_at(depth)
			end,
			last = function(): boolean
				return n.last == true
			end,
			through = function(): { number }
				local xs: { number } = {}
				for _, d in n.through or {} do
					table.insert(xs, trunk_at(d))
				end
				return xs
			end,
		}
	end
	local gutter = trunk_at(depth) + SessionRow.BEND + SessionRow.REACH
	return SessionRow.on_tree(ui.div { w_full = true, pl = ui.raw(gutter, "the tree's gutter"), row }, tree, dot_lead)
end

local function chat_key(c: sessions.Chat): string
	return c.id
end

local Section = ui.component(function(props: { id: string, title: any, chats: any, rows: any?, need: boolean?, empty: any? }): Node
	local shut = ui.use_state(false)
	local rows = props.rows or props.chats
	return ui.column {
		id = props.id,
		w_full = true,
		ui.button {
			id = `{props.id}-head`,
			label = props.title,
			w_full = true,
			h = ui.raw(28, "the mockup's section head"),
			px = ui.raw(8, "the mockup's section head"),
			gap = ui.raw(6, "the mockup's section head"),
			items = "center",
			justify = "start",
			rounded = ui.raw(7, "the mockup's section head"),
			bg = "#00000000",
			hover = { bg = "$hover" },
			cursor = "pointer",
			on_click = ui.toggle(shut),
			ui.text { props.title, text_size = ui.raw(11.5, "the mockup's section head"), weight = "$font.weight.semibold", color = "$text.secondary" },
			ui.text {
				function(): string
					return tostring(#props.chats:get())
				end,
				literal = true,
				text_size = ui.raw(11.5, "the mockup's section head"),
				color = "$text.tertiary",
			},
			ui.div { grow = 1 },
			ui.div {
				shrink = 0,
				color = "$text.tertiary",
				rotate = ui.tween(
					ui.computed(function(): number
						return if shut:get() then -90 else 0
					end),
					{ duration = math.max(motion.ms(200), 1), ease = "outQuad" }
				),
				ds.Icon { name = "alt-arrow-down", size = 12 },
			},
		},
		ui.show(function(): boolean
			return not shut:get()
		end, ui.column {
			id = `{props.id}-list`,
			w_full = true,
			ui.each(rows, function(c: sessions.Chat): Node
				return M.ChatRow(c, props.need, rows)
			end, {
				key = chat_key,
				enter = motion.transition { opacity = { 0, 1 }, y = { 6, 0 }, duration = 320, ease = "outCubic" },
			}),
			ui.show(function(): boolean
				return props.empty ~= nil and #props.chats:get() == 0
			end, ui.text {
				props.empty or "",
				id = `{props.id}-none`,
				px = ui.raw(8, "the mockup's section head"),
				py = "$space.1",
				text_size = ui.raw(12, "the mockup's chat row"),
				color = "$text.tertiary",
			}),
		}),
	}
end)

local function Sections(id: string): Node
	local function bot(): store.Bot?
		return store.find(id)
	end
	local chats = ui.computed(function(): { sessions.Chat }
		local b = bot()
		return if b then store.chats_of(b) else {}
	end)
	local needs = ui.computed(function(): { sessions.Chat }
		local b = bot()
		return if b then store.needs_of(b) else {}
	end)
	local rows = ui.computed(function(): { any }
		local b = bot()
		return if b then store.tree_of(b) else {}
	end)
	return ui.column {
		id = `bot-chats-{id}`,
		w_full = true,
		ui.div { w_full = true, h = 1, mt = "$space.2", mb = "$space.1", bg = "$border.subtle" },
		ui.show(function(): boolean
			return #needs:get() > 0
		end, Section { id = "bot-needs", title = ui.t("bots.needs"), chats = needs, need = true }),
		Section { id = "bot-chats", title = ui.t("bots.home.chats"), chats = chats, rows = rows, empty = ui.t("bots.no_chats") },
	}
end

local function Header(): Node
	local more = ui.state("bots_head_more", false)
	return ui.row {
		id = "bots-panel-head",
		w_full = true,
		h = ui.raw(40, "the mockup's panel head"),
		pl = ui.raw(14, "the mockup's panel head"),
		pr = ui.raw(8, "the mockup's panel head"),
		items = "center",
		shrink = 0,
		ui.text { ui.t("bots.title"), role = "heading", text_size = ui.raw(13, "the mockup's panel head"), weight = "$font.weight.semibold", color = "$text.primary" },
		ui.div { grow = 1 },
		ds.IconButton {
			id = "bots-add",
			icon = "plus",
			label = ui.t("bots.new"),
			size = "sm",
			tone = "quiet",
			on_click = function()
				store.new(nil)
			end,
		},
		Menu.Popup {
			open = more,
			label = ui.t("bots.title"),
			placement = { side = "bottom", align = "end", offset = 4 },
			items = function(): { Menu.Entry }
				return {
					{
						id = "bots-view-all",
						label = ui.t("bots.all.open"),
						icon = "widget",
						on_select = function()
							store.show("all")
						end,
					},
					{
						id = "bots-templates",
						label = ui.t("bots.templates.title"),
						icon = "book",
						on_select = function()
							store.show("templates")
						end,
					},
				}
			end,
			anchor = ds.IconButton {
				id = "bots-more",
				icon = "more-horizontal",
				label = ui.t("bots.more"),
				size = "sm",
				tone = "quiet",
				lit = more,
				on_click = ui.toggle(more),
			},
		},
	}
end

for i = 1, 9 do
	ui.command {
		id = `bots.open_{i}`,
		title = ui.t("bots.open_n", { i = i }):get(),
		menu = "Go",
		key = `alt+shift+{i}`,
		run = function()
			local bot = store.active()[i]
			if bot then
				store.go(bot)
			end
		end,
	}
end

local function by_id(b: store.Bot): string
	return b.id
end

M.Panel = ui.component(function(): Node
	local pinned = ui.computed(store.pinned)
	local loose = ui.computed(store.loose)
	avatar.blink()
	return ui.column {
		id = "bots-panel",
		w_full = true,
		h_full = true,
		Header(),
		ui.scroll {
			id = "bots-panel-scroll",
			w_full = true,
			grow = 1,
			min_h = 0,
			ui.column {
				w_full = true,
				px = ui.raw(6, "the mockup's panel inset"),
				pb = "$space.4",
				ui.show(
					function(): boolean
						return #pinned:get() > 0
					end,
					ui.row {
						id = "bots-grid",
						w_full = true,
						flex_wrap = true,
						justify = "center",
						gap = ui.raw(4, "the mockup's grid"),
						pb = ui.raw(4, "the mockup's grid"),
						ui.each(pinned, function(b: store.Bot): Node
							return Tile { bot = b }
						end, { key = by_id, animate = MOVE }),
					}
				),
				ui.each(loose, function(b: store.Bot): Node
					return Row { bot = b }
				end, { key = by_id, animate = MOVE }),
				ui.show(function(): boolean
					return store.list:get().state == "ready" and #pinned:get() + #loose:get() == 0
				end, ui.text {
					id = "bots-panel-empty",
					ui.t("bots.panel.empty"),
					px = ui.raw(8, "the mockup's panel inset"),
					py = "$space.3",
					wrap = true,
					text_size = "$font.size.sm",
					color = "$text.tertiary",
				}),
				ui.presence(function(): string?
					return store.unfolded:get()
				end, function(id: string): Node
					return Sections(id)
				end, { w_full = true }),
			},
		},
	}
end)

return M
