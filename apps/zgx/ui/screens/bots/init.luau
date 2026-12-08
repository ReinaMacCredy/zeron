local ds = require("@ds")
local Menu = require("@app/screens/bots/menu")
local locale = require("@ds/locale")
local prefs = require("@app/screens/settings/prefs")
local Dock = require("@app/screens/chat/dock")
local chat_shared = require("@app/screens/chat/shared")
local route = require("@app/screens/shell/route")
local sessions = require("@account/sessions")
local store = require("@app/screens/bots/store")
local panel = require("@app/screens/bots/panel")
local editor = require("@app/screens/bots/editor")
local extras = require("@app/screens/bots/extras")
local avatar = require("@app/screens/bots/avatar")
local gallery = require("@app/screens/bots/gallery")
local library = require("@app/screens/bots/library")
local create = require("@app/screens/bots/create")

local M = {}

local GAP = 12
local LINE = 19.5

local Instructions = ui.component(function(props: { bot: () -> store.Bot }): Node
	local open = ui.use_state(false)
	local body = ui.ref()
	local long = ui.computed(function(): boolean
		return (body.height or 0) > 2 * LINE + 1
	end)
	local function words(): string
		return props.bot().instructions or ""
	end
	local function text(r: any?): Node
		return ui.text { words, ref = r, literal = true, w_full = true, wrap = true, line_height = ui.raw(LINE, "the mockup's instructions line"), text_size = "$font.size.md", color = "$text.secondary" }
	end
	return ui.show(
		function(): boolean
			return words() ~= ""
		end,
		ui.column {
			id = "bot-home-instructions",
			w_full = true,
			px = ui.raw(14, "the mockup's instructions card"),
			pt = ui.raw(11, "the mockup's instructions card"),
			pb = ui.raw(12, "the mockup's instructions card"),
			rounded = ui.raw(12, "the mockup's instructions card"),
			border = 1,
			border_color = "$border.subtle",
			ui.row {
				w_full = true,
				items = "center",
				pb = ui.raw(6, "the mockup's instructions card"),
				ui.text { ui.t("bots.instructions"), grow = 1, text_size = "$font.size.sm", color = "$text.tertiary" },
				ui.show(
					long,
					ui.button {
						id = "bot-home-instructions-toggle",
						label = function(): string
							return locale.s(if open:get() then "bots.home.less" else "bots.home.more")
						end,
						gap = "$space.1",
						items = "center",
						bg = "#00000000",
						hover = { color = "$text.primary" },
						cursor = "pointer",
						color = "$text.secondary",
						text_size = "$font.size.sm",
						on_click = ui.toggle(open),
						ui.text {
							function(): string
								return locale.s(if open:get() then "bots.home.less" else "bots.home.more")
							end,
						},
						ui.div {
							rotate = function(): number
								return if open:get() then 180 else 0
							end,
							ds.Icon { name = "alt-arrow-down", size = 12 },
						},
					}
				),
			},
			ui.presence(function(): string
				return if open:get() then "open" else "shut"
			end, function(key: string): Node
				if key == "open" then
					return ui.scroll { w_full = true, max_h = 220, text(body) }
				end
				return ui.div { w_full = true, max_h = ui.raw(2 * LINE, "two of the mockup's instructions lines"), overflow = "hidden", text(body) }
			end, { w_full = true }),
		}
	)
end)

local function ChatItem(c: sessions.Chat, i: number): Node
	return ui.button {
		id = `bot-home-chat-{c.id}`,
		class = "bot-home-chat",
		label = c.title,
		w_full = true,
		h = ui.raw(44, "the mockup's chat row"),
		pl = ui.raw(14, "the mockup's chat row"),
		pr = "$space.3",
		gap = "$space.3",
		items = "center",
		justify = "start",
		border_sides = { if i > 1 then 1 else 0, 0, 0, 0 },
		border_color = "$border.subtle",
		bg = "#00000000",
		hover = { bg = "$hover" },
		active = { bg = "$pressed" },
		cursor = "pointer",
		on_click = function()
			route.open_session(c.id)
		end,
		ui.text { c.title, literal = true, truncate = true, grow = 1, min_w = 0, text_size = "$font.size.md", color = "$text.primary" },
		ui.text { locale.ago_short(os.time() - c.updated), literal = true, shrink = 0, text_size = "$font.size.sm", color = "$text.tertiary" },
		ui.div { shrink = 0, color = "$text.tertiary", ds.Icon { name = "chevron-right", size = 14 } },
	}
end

local Home = ui.component(function(props: { bot: () -> store.Bot }): Node
	local bot = props.bot
	local more = ui.use_state(false)
	local top = ui.ref()
	ui.effect(function()
		local _ = top.height
		local _w = top.width
		local el = top:peek()
		if el and el.y then
			store.dock_at:set(el.y + (el.height or 0) + GAP)
		end
	end)
	local chats = ui.computed(function(): { sessions.Chat }
		return store.chats_of(bot())
	end)
	return ui.column {
		id = "bot-home",
		w_full = true,
		h_full = true,
		ui.row {
			id = "bot-page-head",
			w_full = true,
			h = ui.raw(44, "the mockup's page head"),
			shrink = 0,
			px = ui.raw(14, "the mockup's page head"),
			items = "center",
			justify = "end",
			ui.row {
				gap = "$space.1",
				items = "center",
				ds.IconButton {
					id = "bot-home-edit",
					icon = "pen",
					label = ui.t("bots.menu.edit"),
					tone = "quiet",
					on_click = function()
						store.edit(bot())
					end,
				},
				Menu.Popup {
					open = more,
					label = ui.t("bots.menu.label"),
					placement = { side = "bottom", align = "end", offset = 4 },
					items = function(): { Menu.Entry }
						return panel.menu(bot())
					end,
					anchor = ds.IconButton {
						id = "bot-home-more",
						icon = "more-horizontal",
						label = ui.t("bots.menu.label"),
						tone = "quiet",
						lit = more,
						on_click = ui.toggle(more),
					},
				},
			},
		},
		ui.column {
			w_full = true,
			grow = 1,
			min_h = 0,
			items = "center",
			px = Dock.SIDES,
			ui.column {
				w_full = true,
				h_full = true,
				max_w = function(): number
					return prefs.conversation_width:get()
				end,
				pt = ui.raw(4, "the mockup's column"),
				ui.column {
					ref = top,
					w_full = true,
					shrink = 0,
					items = "center",
					gap = ui.raw(10, "the mockup's hero"),
					avatar.Avatar {
						id = "bot-home-avatar",
						size = 56,
						blinks = avatar.phase(bot().name),
						look = function(): avatar.Look
							return bot().avatar
						end,
					},
					ui.text {
						function(): string
							return bot().name
						end,
						id = "bot-home-name",
						role = "heading",
						literal = true,
						truncate = true,
						max_w = 320,
						px = ui.raw(12, "the mockup's name pill"),
						py = ui.raw(4, "the mockup's name pill"),
						rounded = "$radius.full",
						bg = "$zeron.secondary.bg",
						text_size = "$font.size.md",
						weight = "$font.weight.semibold",
						color = "$text.primary",
					},
					ui.text {
						function(): string
							return store.identity(bot())
						end,
						id = "bot-home-identity",
						literal = true,
						truncate = true,
						text_size = "$font.size.sm",
						color = "$text.secondary",
					},
					ui.div { w_full = true, pt = ui.raw(6, "the mockup's hero"), Instructions { bot = bot } },
				},
				ui.div {
					w_full = true,
					shrink = 0,
					h = function(): number
						return GAP + chat_shared.dock_h:get()
					end,
				},
				ui.scroll {
					id = "bot-home-scroll",
					w_full = true,
					grow = 1,
					min_h = 0,
					ui.column {
						w_full = true,
						pb = "$space.6",
						extras.Where { bot = bot },
						extras.Cards { bot = bot },
						ui.row {
							id = "bot-home-chats-head",
							w_full = true,
							mt = ui.raw(22, "the mockup's chats head"),
							px = ui.raw(2, "the mockup's chats head"),
							pb = "$space.2",
							gap = ui.raw(6, "the mockup's chats head"),
							items = "center",
							ui.text { ui.t("bots.home.chats"), weight = "$font.weight.semibold", text_size = "$font.size.md", color = "$text.primary" },
							ui.text {
								function(): string
									return tostring(#chats:get())
								end,
								literal = true,
								text_size = "$font.size.md",
								color = "$text.tertiary",
							},
						},
						ui.show(function(): boolean
							return #chats:get() > 0
						end, ui.column {
							id = "bot-home-chats",
							w_full = true,
							rounded = ui.raw(12, "the mockup's chat list"),
							border = 1,
							border_color = "$border.subtle",
							overflow = "hidden",
							ui.each(chats, function(c: sessions.Chat, i: number): Node
								return ChatItem(c, i)
							end, {
								key = function(c: sessions.Chat): string
									return `{c.id}:{c.title}:{c.updated}`
								end,
							}),
						}),
						ui.show(function(): boolean
							return #chats:get() == 0
						end, ui.text {
							id = "bot-home-no-chats",
							ui.t("bots.home.no_chats"),
							px = ui.raw(2, "the mockup's chats head"),
							text_size = "$font.size.sm",
							color = "$text.tertiary",
						}),
					},
				},
			},
		},
	}
end)

local function Empty(): Node
	return ui.column {
		id = "bots-empty",
		w_full = true,
		h_full = true,
		ds.EmptyState {
			icon = "bot",
			title = ui.t("bots.empty.title") :: any,
			body = ui.t("bots.empty.body") :: any,
			action = {
				label = ui.t("bots.new") :: any,
				icon = "plus",
				on_click = function()
					store.new(nil)
				end,
			},
			fill = true,
		},
	}
end

M.Page = ui.component(function(): Node
	return ui.div {
		w_full = true,
		h_full = true,
		relative = true,
		M.Views(),
		create.Dialog {},
	}
end)

function M.Views(): Node
	return ui.presence(function(): string
		local view = store.view:get()
		if view ~= "home" then
			return view
		end
		local b = store.shown:get()
		if not b then
			return "empty"
		end
		return `{if store.editing:get() then "edit" else "home"}:{b.id}`
	end, function(key: string): Node
		if key == "all" then
			return gallery.Page {}
		elseif key == "templates" then
			return library.Page {}
		end
		local kind, id = string.match(key, "^(%a+):(.+)$")
		if kind == "template" then
			return library.Template { id = id }
		end
		if not id then
			return Empty()
		end
		local last: store.Bot? = store.find(id)
		local function bot(): store.Bot
			last = store.find(id) or last
			return last :: store.Bot
		end
		if kind == "edit" then
			return editor.Editor { bot = bot }
		end
		return Home { bot = bot }
	end, { w_full = true, h_full = true })
end

return M
