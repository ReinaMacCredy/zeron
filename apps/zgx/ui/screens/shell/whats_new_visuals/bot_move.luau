local K = require("@app/screens/shell/whats_new_visuals/kit")
local bot_chats = require("@app/screens/shell/whats_new_visuals/bot_chats")
local avatar = require("@app/screens/bots/avatar")

local OPEN_AT, CHOOSE_AT, MOVE_AT, LAND_AT, SAID_AT = 0.5, 1.1, 1.7, 2.6, 2.9
local CARD_W, CARD_H, GAP, PAD = 152, 104, 36, 8
local CHIP_TOP = PAD + 14 + 6 + 20 + 6
local MENU_W = 120

local RESEARCHER: avatar.Look = { frame = "flower", color = "violet" }

local function bot(): Node
	return ui.row {
		shrink = 0,
		h = 20,
		items = "center",
		gap = K.raw(5),
		bot_chats.blob(RESEARCHER, 16),
		K.text(10.5, "$text.primary", "Researcher"),
	}
end

local function device(icon: string, name: string, extra: Node?): Node
	return K.card {
		w = CARD_W,
		h = CARD_H,
		shrink = 0,
		p = K.sp(PAD),
		gap = K.sp(6),
		ui.row { shrink = 0, h = 14, items = "center", gap = K.raw(5), K.glyph(icon :: any, 11, "$text.secondary"), K.text(10.5, "$text.secondary", name) },
		bot(),
		extra,
	}
end

local function chip(icon: string, label: string, count: string): Node
	return ui.row {
		h = 18,
		px = K.sp(6),
		items = "center",
		gap = K.raw(4),
		rounded = K.r(6),
		border = 1,
		border_color = "$border",
		bg = "$zeron.whats_new.raised",
		K.glyph(icon :: any, 10, "$text.secondary"),
		K.text(9.5, "$text.primary", label),
		K.text(9.5, "$text.tertiary", count),
	}
end

local function option(name: string, mark: Node?, lit: (() -> number)?): Node
	return ui.row {
		relative = true,
		shrink = 0,
		h = 20,
		px = K.sp(6),
		gap = K.raw(5),
		items = "center",
		if lit then bot_chats.wash("$zeron.whats_new.selection", lit) else nil,
		K.text(10, "$text.primary", name),
		ui.div { grow = 1 },
		mark,
	}
end

local function build(clock: K.Clock): Node
	local function moved(delay: number): () -> number
		return function(): number
			return K.ramp(clock.t(), MOVE_AT + delay, 800, K.EASE_IN_OUT)
		end
	end
	local function landed(): number
		return K.ramp(clock.t(), LAND_AT, 240, K.EASE_OUT)
	end
	local function travelling(m: () -> number, top: number, node: Node): Node
		return ui.div {
			absolute = true,
			top = top,
			left = function(): number
				return K.lerp(PAD + 1, CARD_W + GAP + PAD + 1, m())
			end,
			node,
		}
	end
	local menu = K.card {
		absolute = true,
		left = CARD_W - 28,
		top = PAD + 14 + 6 + 18,
		w = MENU_W,
		p = K.sp(4),
		bg = "$zeron.whats_new.raised",
		shadow = "$shadow.md",
		opacity = function(): number
			local t = clock.t()
			return K.ramp(t, OPEN_AT, 180, K.EASE_OUT) * (1 - K.ramp(t, MOVE_AT - 0.2, 160, K.EASE_IN))
		end,
		y = function(): number
			return (1 - K.ramp(clock.t(), OPEN_AT, 180, K.EASE_OUT)) * -4
		end,
		ui.row { shrink = 0, h = 16, px = K.sp(6), items = "center", K.text(9, "$text.tertiary", "Move to device") },
		option("MacBook Pro", K.glyph("lucide-check", 10, "$text.secondary")),
		option("devbox", nil, function(): number
			return K.ramp(clock.t(), CHOOSE_AT, 140, K.EASE_OUT)
		end),
	}
	local kept = ui.text {
		"Memory and schedules are kept on devbox",
		text_size = K.raw(9),
		color = "$text.tertiary",
		wrap = true,
		min_w = 0,
		opacity = landed,
	}
	local said = ui.row {
		shrink = 0,
		w_full = true,
		gap = K.raw(6),
		items = "start",
		opacity = function(): number
			return K.ramp(clock.t(), SAID_AT, 260, K.EASE_OUT)
		end,
		K.glyph("check-circle", 12, "$zeron.whats_new.done"),
		ui.text {
			"Researcher now lives on devbox. Its memory and schedules moved there.",
			text_size = K.raw(10),
			color = "$text.secondary",
			wrap = true,
			grow = 1,
			min_w = 0,
		},
	}
	return ui.column {
		w = 2 * CARD_W + GAP,
		shrink = 0,
		gap = K.sp(10),
		ui.row {
			relative = true,
			shrink = 0,
			gap = K.raw(GAP),
			device("laptop", "MacBook Pro", kept),
			device("global", "devbox"),
			travelling(moved(0), CHIP_TOP, chip("document", "Memory", "2 notes")),
			travelling(moved(0.12), CHIP_TOP + 22, chip("clock-circle", "Schedules", "3")),
			menu,
		},
		said,
	}
end

return { period = 6.8, rest = 4.4, build = build }
