local Menu = require("@app/screens/bots/menu")
local panel = require("@app/screens/bots/panel")
local store = require("@app/screens/bots/store")
local avatar = require("@app/screens/bots/avatar")
local editor = require("@app/screens/bots/editor")

local M = {}

function M.of(chat: string?): store.Bot?
	return store.of_chat(chat)
end

M.Header = ui.component(function(props: { bot: () -> store.Bot? }): Node
	local open = ui.use_state(false)
	local function bot(): store.Bot
		return props.bot() or ({ id = "", name = "", avatar = {}, pinned = false, archived = false, unread = false } :: any)
	end
	return editor.Head {
		id = "bot-chat-head",
		h = ui.raw(48, "centred on the chat's toggles"),
		pr = ui.raw(112, "clear of the chat's toggles"),
		left = Menu.Popup {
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
				ml = ui.raw(-6, "the blob stays on the page head's inset"),
				pl = ui.raw(6, "the blob stays on the page head's inset"),
				pr = "$space.2",
				py = ui.raw(2, "inside the head's height"),
				items = "center",
				rounded = "$radius.lg",
				bg = "#00000000",
				hover = { bg = "$hover" },
				active = { bg = "$pressed" },
				on_click = ui.toggle(open),
				editor.Ident { id = "bot-chat", bot = bot },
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
