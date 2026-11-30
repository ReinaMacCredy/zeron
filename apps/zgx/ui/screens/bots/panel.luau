local ds = require("@ds")
local Menu = require("@app/screens/bots/menu")
local locale = require("@ds/locale")
local motion = require("@ds/motion")
local sessions = require("@account/sessions")
local route = require("@app/screens/shell/route")
local store = require("@app/screens/bots/store")
local avatar = require("@app/screens/bots/avatar")

local M = {}

local HOVER_MS = 110
local RECENT = 3

function M.menu(bot: store.Bot): { Menu.Entry }
	return {
		{
			label = ui.t("bots.menu.edit"),
			icon = "pen",
			on_select = function()
				store.edit(bot)
			end,
		},
		{
			label = ui.t(if bot.pinned then "bots.menu.unpin" else "bots.menu.pin"),
			icon = "pin",
			on_select = function()
				store.pin(bot.id, not bot.pinned)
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
end

function M.preview(bot: store.Bot): string
	return string.match(bot.instructions or "", "^%s*([^\n]*)") or ""
end

local function fill(bg: string, shown: any): Node
	return ui.div {
		absolute = true,
		left = 0,
		right = 0,
		top = 0,
		bottom = 0,
		rounded = ui.raw(10, "the mockup's row"),
		bg = bg,
		opacity = ui.tween(shown, { duration = math.max(motion.ms(HOVER_MS), 1), ease = "outQuad" }),
		pointer_events = "none",
	}
end

local MARK: { [string]: string } = { working = "$info", input = "$warning", approval = "$warning", failed = "$danger" }

function M.ChatRow(c: sessions.Chat): Node
	return ui.button {
		id = `bot-chat-{c.id}`,
		class = "bot-chat",
		label = c.title,
		w_full = true,
		h = ui.raw(29, "the mockup's chat row"),
		px = ui.raw(6, "the mockup's chat row"),
		gap = "$space.2",
		items = "center",
		justify = "start",
		rounded = ui.raw(8, "the mockup's chat row"),
		bg = function(): string
			local r = route.current:get()
			return if r.name == "session" and r.session == c.id then "$zeron.selected.flat.bg" else "#00000000"
		end,
		hover = { bg = "$hover" },
		active = { bg = "$pressed" },
		cursor = "pointer",
		on_click = function()
			route.open_session(c.id)
		end,
		ui.div {
			w = 12,
			h = 12,
			shrink = 0,
			items = "center",
			justify = "center",
			ui.div { w = 5, h = 5, rounded = "$radius.full", bg = MARK[c.status or ""] or "$text.tertiary" },
		},
		ui.text { c.title, literal = true, truncate = true, grow = 1, min_w = 0, text_size = ui.raw(12.5, "the mockup's chat row"), color = "$text.primary" },
		ui.text { locale.ago_short(os.time() - c.updated), literal = true, shrink = 0, text_size = "$font.size.xs", color = "$text.tertiary" },
	}
end

local Row = ui.component(function(props: { row: any }): Node
	local row = props.row
	local bot = row:peek() :: store.Bot
	local over = ui.use_state(false)
	local menu_open = ui.use_state(false)
	local open = ui.computed(function(): boolean
		return store.unfolded:get() == bot.id
	end)
	local on = ui.computed(function(): number
		return if open:get() then 1 else 0
	end)
	local wash = ui.computed(function(): number
		return if (over:get() or menu_open:get()) and not open:get() then 1 else 0
	end)
	local chats = ui.computed(function(): { sessions.Chat }
		return store.chats_of(row:get())
	end)
	local function name(): string
		return (row:get() :: store.Bot).name
	end
	local ref = ui.ref()
	return ui.column {
		w_full = true,
		Menu.Context {
			items = function(): { Menu.Entry }
				return M.menu(row:peek())
			end,
			label = ui.t("bots.menu.label"),
			focus = ref,
			open = menu_open,
			w_full = true,
			ui.button {
				id = `bot-row-{bot.id}`,
				ref = ref,
				class = "bot-row",
				label = name,
				relative = true,
				w_full = true,
				h = ui.raw(50, "the mockup's row"),
				px = ui.raw(8, "the mockup's row"),
				gap = ui.raw(10, "the mockup's row"),
				items = "center",
				justify = "start",
				rounded = ui.raw(10, "the mockup's row"),
				bg = "#00000000",
				hover = { bg = "#00000000" },
				active = { bg = "$pressed" },
				cursor = "pointer",
				on_hover = function(inside: boolean)
					over:set(inside)
				end,
				on_click = function()
					store.go(row:peek())
				end,
				fill("$zeron.selected.flat.bg", on),
				fill("$hover", wash),
				avatar.Avatar {
					size = 30,
					look = function(): avatar.Look
						return (row:get() :: store.Bot).avatar
					end,
				},
				ui.column {
					grow = 1,
					min_w = 0,
					gap = ui.raw(1, "the mockup's row"),
					ui.row {
						w_full = true,
						min_w = 0,
						gap = "$space.2",
						items = "center",
						ui.text { name, literal = true, truncate = true, min_w = 0, text_size = "$font.size.md", weight = "$font.weight.medium", color = "$text.primary" },
						ui.show(function(): boolean
							return (row:get() :: store.Bot).draft == true
						end, ui.text {
							ui.t("bots.draft"),
							id = `bot-draft-{bot.id}`,
							shrink = 0,
							px = ui.raw(6, "the mockup's tag"),
							py = ui.raw(2, "the mockup's tag"),
							rounded = ui.raw(5, "the mockup's tag"),
							bg = "$zeron.secondary.bg",
							text_size = ui.raw(10.5, "the mockup's tag"),
							weight = "$font.weight.medium",
							color = "$text.secondary",
						}),
					},
					ui.show(function(): boolean
						return M.preview(row:get()) ~= ""
					end, ui.text {
						function(): string
							return M.preview(row:get())
						end,
						literal = true,
						truncate = true,
						text_size = "$font.size.sm",
						color = "$text.secondary",
					}),
				},
				ui.show(function(): boolean
					return #chats:get() > 0
				end, ui.div {
					shrink = 0,
					color = "$text.tertiary",
					rotate = ui.tween(
						ui.computed(function(): number
							return if open:get() then 90 else 0
						end),
						{ duration = math.max(motion.ms(180), 1), ease = "outQuad" }
					),
					ds.Icon { name = "chevron-right", size = 14 },
				}),
			},
		},
		ui.show(function(): boolean
			return open:get() and #chats:get() > 0
		end, ui.column {
			id = `bot-chats-{bot.id}`,
			ml = ui.raw(22, "the mockup's chat list"),
			pl = ui.raw(12, "the mockup's chat list"),
			mt = ui.raw(2, "the mockup's chat list"),
			mb = ui.raw(6, "the mockup's chat list"),
			border_sides = { 0, 0, 0, 1 },
			border_color = "$border.subtle",
			ui.each(ui.computed(function(): { sessions.Chat }
				local out = {}
				for i, c in chats:get() do
					if i > RECENT then
						break
					end
					table.insert(out, c)
				end
				return out
			end), function(c: sessions.Chat): Node
				return M.ChatRow(c)
			end, {
				key = function(c: sessions.Chat): string
					return `{c.id}:{c.title}:{c.status or ""}:{c.updated}`
				end,
			}),
			ui.button {
				id = `bot-all-{bot.id}`,
				label = ui.t("bots.view_all"),
				h = ui.raw(26, "the mockup's View all"),
				pl = ui.raw(26, "the mockup's View all"),
				pr = "$space.2",
				gap = "$space.1",
				items = "center",
				justify = "start",
				rounded = ui.raw(8, "the mockup's View all"),
				bg = "#00000000",
				hover = { bg = "$hover" },
				cursor = "pointer",
				color = "$text.secondary",
				text_size = "$font.size.sm",
				on_click = function()
					store.go(row:peek())
				end,
				ui.text { ui.t("bots.view_all") },
				ds.Icon { name = "chevron-right", size = 12 },
			},
		}),
	}
end)

local function Header(): Node
	return ui.row {
		id = "bots-panel-head",
		w_full = true,
		h = ui.raw(44, "the mockup's panel head"),
		pl = ui.raw(14, "the mockup's panel head"),
		pr = ui.raw(10, "the mockup's panel head"),
		items = "center",
		shrink = 0,
		ui.text { ui.t("bots.title"), role = "heading", text_size = ui.raw(14, "the mockup's panel head"), weight = "$font.weight.semibold", color = "$text.primary" },
		ui.div { grow = 1 },
		ds.IconButton { id = "bots-add", icon = "plus", label = ui.t("bots.new"), size = "sm", tone = "quiet", on_click = store.new_draft },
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

M.Panel = ui.component(function(): Node
	local bots = ui.computed(store.active)
	local archived = ui.computed(store.archived)
	local archived_open = ui.use_state(false)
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
				px = ui.raw(10, "the mockup's panel inset"),
				pb = "$space.4",
				ui.each(bots, function(_b: store.Bot, _i: number, row: any): Node
					return Row { row = row }
				end, {
					key = function(b: store.Bot): string
						return b.id
					end,
				}),
				ui.show(function(): boolean
					return store.list:get().state == "ready" and #bots:get() == 0
				end, ui.text {
					id = "bots-panel-empty",
					ui.t("bots.panel.empty"),
					px = ui.raw(8, "the mockup's panel inset"),
					py = "$space.3",
					wrap = true,
					text_size = "$font.size.sm",
					color = "$text.tertiary",
				}),
				ui.show(function(): boolean
					return #archived:get() > 0
				end, ui.button {
					id = "bots-panel-archived",
					label = ui.t("ds.sidebar.archived"),
					h = 28,
					mt = "$space.2",
					px = "$space.2",
					gap = "$space.1",
					items = "center",
					justify = "start",
					rounded = "$radius.md",
					bg = "#00000000",
					hover = { bg = "$hover" },
					cursor = "pointer",
					color = "$text.tertiary",
					text_size = "$font.size.sm",
					on_click = ui.toggle(archived_open),
					ui.text { ui.t("ds.sidebar.archived") },
					ui.text {
						function(): string
							return tostring(#archived:get())
						end,
						literal = true,
					},
				}),
				ui.show(function(): boolean
					return archived_open:get() and #archived:get() > 0
				end, ui.column {
					id = "bots-panel-archived-list",
					w_full = true,
					ui.each(archived, function(_b: store.Bot, _i: number, row: any): Node
						return Row { row = row }
					end, {
						key = function(b: store.Bot): string
							return b.id
						end,
					}),
				}),
			},
		},
	}
end)

return M
