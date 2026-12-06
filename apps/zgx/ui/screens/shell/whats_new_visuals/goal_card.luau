local K = require("@app/screens/shell/whats_new_visuals/kit")

local SEND_AT, FIRST_AT, OPEN_AT, SECOND_AT, HOVER_AT, PRESS_AT, FOLD_AT = 1.5, 2.3, 2.8, 3.9, 4.8, 5.2, 5.45
local WIDTH = 280
local TYPED = "/goal every test in the shop passes"

local function wash(ink: string, shown: () -> number): Node
	return ui.div { absolute = true, left = 0, right = 0, top = 0, bottom = 0, rounded = K.r(4), bg = ink, opacity = shown }
end

local function build(clock: K.Clock): Node
	local function set(): number
		local t = clock.t()
		return K.ramp(t, SEND_AT, 220, K.EASE_OUT) * (1 - K.ramp(t, FOLD_AT, 200, K.EASE_IN))
	end
	local function open(): number
		local t = clock.t()
		return K.ramp(t, OPEN_AT, 220, K.EASE_OUT) * (1 - K.ramp(t, FOLD_AT, 200, K.EASE_IN))
	end
	local function turns(): string
		local t = clock.t()
		return if t < FIRST_AT then "not checked" elseif t < SECOND_AT then "1 turn" else "2 turns"
	end
	local function check(): string
		return if clock.t() < SECOND_AT then "1 turn \u{b7} last check: 3 tests still fail" else "2 turns \u{b7} last check: 1 test still fails"
	end
	local function typing(): boolean
		return clock.t() < SEND_AT
	end
	local popover = K.card {
		w = WIDTH,
		shrink = 0,
		px = K.sp(10),
		pt = K.sp(6),
		pb = K.sp(8),
		gap = K.sp(2),
		bg = "$zeron.whats_new.raised",
		shadow = "$shadow.md",
		opacity = open,
		y = function(): number
			return (1 - open()) * 8
		end,
		ui.row {
			h = 18,
			items = "center",
			gap = K.raw(5),
			K.glyph("target", 11, "$text.secondary"),
			K.text(10.5, "$text.secondary", "Goal"),
			ui.div { grow = 1 },
			ui.row {
				relative = true,
				shrink = 0,
				h = 16,
				px = K.sp(4),
				items = "center",
				wash("$zeron.whats_new.wash_08", function(): number
					return K.ramp(clock.t(), HOVER_AT, 120, K.EASE_OUT)
				end),
				wash("$zeron.whats_new.selection", function(): number
					return K.ramp(clock.t(), PRESS_AT, 80, K.EASE_OUT)
				end),
				K.text(10, "$text.secondary", "Stop and clear"),
			},
		},
		ui.text {
			"Every test in the shop passes",
			text_size = K.raw(11.5),
			weight = "$font.weight.medium",
			color = "$text.primary",
			truncate = true,
			min_w = 0,
		},
		ui.text { check, text_size = K.raw(10), color = "$text.secondary", truncate = true, min_w = 0 },
	}
	local pill = ui.row {
		shrink = 0,
		h = 22,
		px = K.raw(9),
		items = "center",
		gap = K.raw(5),
		rounded = "$radius.full",
		border = 1,
		bg = "$zeron.whats_new.block",
		border_color = function(): string
			return if open() > 0 then "$text.secondary" else "$border.strong"
		end,
		opacity = set,
		K.glyph("target", 12, "$text.secondary"),
		K.text(11, "$text.secondary", "Goal"),
		K.text(11, "$text.tertiary", function(): string
			return "\u{b7} " .. turns()
		end),
	}
	return ui.column {
		w = WIDTH,
		shrink = 0,
		gap = K.sp(4),
		popover,
		ui.row { pill },
		K.card {
			h = 24,
			px = K.sp(8),
			justify = "center",
			ui.row {
				items = "center",
				gap = K.raw(1),
				K.text(11, function(): string
					return if typing() then "$text.primary" else "$text.tertiary"
				end, function(): string
					return if typing() then K.typed(TYPED, clock.t(), 0.25, 0.03) else "Message"
				end),
				ui.show(typing, K.caret(clock)),
			},
		},
	}
end

return { period = 6.6, rest = 3.4, build = build }
