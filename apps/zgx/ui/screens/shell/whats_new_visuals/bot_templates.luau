local K = require("@app/screens/shell/whats_new_visuals/kit")
local avatar = require("@app/screens/bots/avatar")
local bots = require("@app/screens/shell/whats_new_visuals/bot_chats")

local HOVER_AT, PRESS_AT, MAKE_AT, LEAVE_AT = 0.7, 1.5, 1.8, 2.5
local WIDTH, HEIGHT, PANEL_W, PAD = 356, 136, 124, 6
local ROW_H, CARD_H = 30, 80
local PICK = 2

local TEMPLATES: { { any } } = {
	{ "Reviewer", { frame = "shield", color = "blue" } },
	{ "Builder", { frame = "hexagon", color = "green" } },
	{ "Bug sweeper", { frame = "star", color = "red" } },
}
local PINNED: { { any } } = {
	{ "Writer", { frame = "sun", color = "yellow" } },
	{ "Triage", { frame = "cloud", color = "blue" } },
	{ "Notes", { frame = "heart", color = "violet" } },
}
local LOOSE, LOOSE_LINE = "Docs", "Fixed two typos"
local LOOSE_LOOK: avatar.Look = { frame = "round", color = "pink" }

local function card(clock: K.Clock, name: string, look: avatar.Look, picked: boolean): Node
	local function hovered(): number
		local t = clock.t()
		return K.ramp(t, HOVER_AT, 160, K.EASE_OUT) * (1 - K.ramp(t, LEAVE_AT, 240, K.EASE_IN))
	end
	local function pressed(): number
		local t = clock.t()
		return K.ramp(t, PRESS_AT, 120, K.EASE_OUT) * (1 - K.ramp(t, LEAVE_AT, 240, K.EASE_IN))
	end
	return ui.column {
		relative = true,
		grow = 1,
		basis = 0,
		min_w = 0,
		h = CARD_H,
		p = K.raw(5),
		rounded = K.r(8),
		bg = "$hover",
		border = 1,
		border_color = "$border",
		if picked then bots.wash("$zeron.whats_new.wash_08", hovered) else nil,
		bots.blob(look, 18),
		ui.text { name, mt = K.sp(4), text_size = K.raw(8.5), weight = "$font.weight.semibold", color = "$text.primary", truncate = true, min_w = 0 },
		K.text(7.5, "$text.tertiary", "by Zeron"),
		ui.div { grow = 1 },
		ui.row {
			relative = true,
			shrink = 0,
			h = 14,
			px = K.sp(6),
			items = "center",
			rounded = K.r(4),
			border = 1,
			border_color = "$border",
			scale = if picked
				then function(): number
					local t = clock.t()
					return 1 - 0.08 * K.ramp(t, PRESS_AT, 90, K.EASE_OUT) * (1 - K.ramp(t, PRESS_AT + 0.12, 160, K.EASE_OUT))
				end
				else nil,
			if picked then bots.wash("$zeron.whats_new.accent_16", pressed) else nil,
			K.text(8, "$text.primary", "Create"),
		},
	}
end

local function build(clock: K.Clock): Node
	local function made(): number
		return K.ramp(clock.t(), MAKE_AT, 300, K.EASE_OUT_QUINT)
	end
	local function popped(): number
		return K.ramp(clock.t(), MAKE_AT + 0.12, 420, K.EASE_BOUNCE)
	end
	local pinned: { [any]: any } = { shrink = 0, w_full = true, justify = "center", gap = K.sp(2) }
	for _, p in PINNED do
		table.insert(pinned, bots.tile { name = p[1], look = p[2] })
	end
	local cards: { [any]: any } = { shrink = 0, w_full = true, gap = K.sp(4) }
	for i, t in TEMPLATES do
		table.insert(cards, card(clock, t[1], t[2], i == PICK))
	end
	local new = TEMPLATES[PICK]
	return K.card {
		w = WIDTH,
		h = HEIGHT,
		shrink = 0,
		overflow = "hidden",
		ui.row {
			w_full = true,
			h_full = true,
			ui.column {
				w = PANEL_W,
				shrink = 0,
				h_full = true,
				p = K.sp(PAD),
				gap = K.sp(2),
				border_sides = { 0, 1, 0, 0 },
				border_color = "$zeron.divider.line",
				ui.row {
					shrink = 0,
					h = 16,
					px = K.sp(4),
					gap = K.sp(4),
					items = "center",
					ui.text { "Bots", text_size = K.raw(10.5), weight = "$font.weight.semibold", color = "$text.primary", wrap = false, grow = 1 },
					K.glyph("plus", 9, "$text.tertiary"),
					K.glyph("more-horizontal", 9, "$text.tertiary"),
				},
				ui.row(pinned),
				ui.row {
					shrink = 0,
					w_full = true,
					justify = "center",
					h = function(): number
						return ROW_H * made()
					end,
					ui.div {
						shrink = 0,
						opacity = popped,
						scale = function(): number
							return 0.5 + 0.5 * popped()
						end,
						bots.tile { name = new[1], look = new[2], lit = popped },
					},
				},
				bots.row(LOOSE, LOOSE_LOOK, LOOSE_LINE),
			},
			ui.column {
				grow = 1,
				min_w = 0,
				h_full = true,
				p = K.sp(8),
				gap = K.sp(6),
				ui.column {
					shrink = 0,
					gap = K.raw(1),
					ui.text { "Bot templates", text_size = K.raw(11), weight = "$font.weight.semibold", color = "$text.primary", wrap = false },
					ui.text { "Pick one and change anything after", text_size = K.raw(8.5), color = "$text.tertiary", truncate = true, min_w = 0 },
				},
				ui.row(cards),
			},
		},
	}
end

return { period = 6.4, rest = 4.2, build = build }
