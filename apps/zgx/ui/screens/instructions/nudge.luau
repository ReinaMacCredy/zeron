--!strict
local IconButton = require("@ds/icon_button").IconButton
local control = require("@ds/control")
local motion = require("@ds/motion")
local locale = require("@ds/locale")
local store = require("@app/screens/instructions/store")
local Dialog = require("@app/screens/instructions/dialog")

local M = {}

local OPEN_MS = 220
local CLOSE_MS = 160
local seen: { [string]: boolean } = {}

local function wanted(id: string?): boolean
	local c = store.chat(id)
	if not id or not c or not store.folder(c) or c.turn == nil or not (c.status == nil or c.status == "done") then
		return false
	end
	local s = store.of(id)
	if not s or s.mark ~= c.turn then
		return false
	end
	for _, name in store.FILES do
		local f = s.files[name]
		if not f or f.exists or f.unread then
			return false
		end
	end
	local key = store.project_key(id)
	return key ~= nil and not store.dismissed:get()[key]
end

local Line = ui.component(function(props: { chat: () -> string? }): Node
	local id = props.chat() or ""
	local room = ui.use_state(if seen[id] then 1 else 0)
	local inner = ui.ref()
	if not seen[id] then
		seen[id] = true
		local a: any = anime
		a.animate(room, motion.params({ value = 1, duration = OPEN_MS, ease = "out(3)" }))
	end
	return ui.div {
		w_full = true,
		overflow = "hidden",
		h = function(): number
			return (inner.height or 0) * room:get()
		end,
		opacity = function(): number
			return math.min(1, room:get() * 1.5)
		end,
		ui.row {
			ref = inner,
			id = "instructions-nudge",
			w_full = true,
			pt = "$space.2",
			gap = "$space.2",
			items = "center",
			ui.text { locale.t("instructions.nudge.ask"), min_w = 0, truncate = true, text_size = "$font.size.sm", color = "$text.secondary" },
			ui.button {
				id = "instructions-nudge-draft",
				label = locale.t("instructions.nudge.draft"),
				bg = "#00000000",
				p = 0,
				shrink = 0,
				cursor = "pointer",
				focus = control.ring,
				color = "$accent",
				hover = { color = "$text.primary" },
				on_click = function()
					Dialog.open(id, { draft = true })
				end,
				ui.text { locale.t("instructions.nudge.draft"), text_size = "$font.size.sm", underline = true },
			},
			IconButton {
				id = "instructions-nudge-dismiss",
				icon = "close",
				label = locale.t("common.dismiss"),
				size = "sm",
				tone = "quiet",
				tooltip = false,
				on_click = function()
					store.dismiss(id)
				end,
			},
		},
	}
end)

M.Nudge = ui.component(function(props: { chat: () -> string? }): Node
	ui.effect(function()
		local id = props.chat()
		local c = store.chat(id)
		if id and c and store.folder(c) then
			store.ensure(id, c.turn)
		end
	end)
	return ui.presence(function(): string?
		return if wanted(props.chat()) then props.chat() else nil
	end, function(): Node
		return Line { chat = props.chat }
	end, { w_full = true, exit = motion.transition({ opacity = 0, duration = CLOSE_MS, ease = "in(2)" }) })
end)

return M
