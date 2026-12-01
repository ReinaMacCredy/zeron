local Menu = require("@app/screens/bots/menu")
local panel = require("@app/screens/bots/panel")
local store = require("@app/screens/bots/store")
local avatar = require("@app/screens/bots/avatar")

local M = {}

function M.of(chat: string?): store.Bot?
	return store.of_chat(chat)
end

M.Header = ui.component(function(props: { bot: () -> store.Bot? }): Node
	local open = ui.use_state(false)
	local function bot(): store.Bot
		return props.bot() or ({ id = "", name = "", avatar = {}, pinned = false, archived = false, unread = false } :: any)
	end
	return ui.row {
		id = "bot-chat-head",
		w_full = true,
		h = ui.raw(48, "centred on the chat's toggles"),
		shrink = 0,
		px = ui.raw(112, "clear of the chat's toggles"),
		items = "center",
		justify = "center",
		Menu.Popup {
			open = open,
			label = ui.t("bots.menu.label"),
			items = function(): { Menu.Entry }
				local b = props.bot()
				return if b then panel.menu(b) else {}
			end,
			anchor = ui.button {
				id = "bot-chat-ident",
				label = function(): string
					return bot().name
				end,
				min_w = 0,
				gap = "$space.2",
				pl = ui.raw(4, "the mockup's name pill"),
				pr = ui.raw(12, "the mockup's name pill"),
				py = ui.raw(3, "the mockup's name pill"),
				items = "center",
				rounded = "$radius.full",
				bg = "$zeron.secondary.bg",
				hover = { bg = "$hover" },
				active = { bg = "$pressed" },
				cursor = "pointer",
				on_click = ui.toggle(open),
				avatar.Avatar {
					id = "bot-chat-avatar",
					size = 24,
					blinks = avatar.phase(bot().name),
					look = function(): avatar.Look
						return bot().avatar
					end,
				},
				ui.text {
					function(): string
						return bot().name
					end,
					id = "bot-chat-name",
					literal = true,
					truncate = true,
					text_size = "$font.size.md",
					weight = "$font.weight.semibold",
					color = "$text.primary",
				},
			},
		},
	}
end)

M.Persona = ui.component(function(props: { bot: () -> store.Bot? }): Node
	return ui.row {
		w_full = true,
		pb = ui.raw(16, "the mockup's persona pill"),
		ui.row {
			id = "bot-chat-persona",
			items = "center",
			gap = "$space.2",
			pl = ui.raw(5, "the mockup's persona pill"),
			pr = ui.raw(10, "the mockup's persona pill"),
			py = "$space.1",
			rounded = "$radius.full",
			border = 1,
			border_color = "$border.subtle",
			avatar.Avatar {
				look = function(): avatar.Look
					local b = props.bot()
					return if b then b.avatar else {}
				end,
				size = 16,
			},
			ui.text {
				ui.t("bots.chat.persona", {
					name = function(): string
						local b = props.bot()
						return if b then b.name else ""
					end,
				}),
				truncate = true,
				min_w = 0,
				text_size = "$font.size.sm",
				color = "$text.secondary",
			},
		},
	}
end)

return M
