local K = require("@app/screens/shell/whats_new_visuals/kit")

local FIRST_AT, SECOND_AT = 1.1, 3.0
local WIDTH, ROW_H, PAD = 250, 24, 4
local ASK = "$zeron.status.connecting"

local function dot(ink: string, opacity: (() -> number)?): Node
	return ui.div { shrink = 0, w = 7, h = 7, rounded = "$radius.full", bg = ink, opacity = opacity }
end

local function row(mark: Node, title: string, line: string?, line_ink: string?): Node
	return ui.row {
		shrink = 0,
		h = ROW_H,
		px = K.sp(8),
		items = "center",
		gap = K.raw(7),
		ui.row { shrink = 0, w = 12, h = 12, items = "center", justify = "center", mark },
		K.clip(11, "$text.primary", title),
		if line then K.text(9.5, line_ink or "$text.tertiary", line) else nil,
	}
end

local function build(clock: K.Clock): Node
	local function first(): number
		return K.ramp(clock.t(), FIRST_AT, 260, K.EASE_OUT_QUINT)
	end
	local function second(): number
		return K.ramp(clock.t(), SECOND_AT, 260, K.EASE_OUT_QUINT)
	end
	local function pressed(): number
		local t = clock.t()
		local a = K.ramp(t, FIRST_AT - 0.08, 80, K.EASE_OUT) * (1 - K.ramp(t, FIRST_AT + 0.1, 260, K.EASE_IN))
		local b = K.ramp(t, SECOND_AT - 0.08, 80, K.EASE_OUT) * (1 - K.ramp(t, SECOND_AT + 0.1, 260, K.EASE_IN))
		return math.max(a, b)
	end
	local function chip(label: string): Node
		return ui.row {
			relative = true,
			shrink = 0,
			h = 17,
			min_w = 17,
			px = K.sp(4),
			items = "center",
			justify = "center",
			rounded = K.r(4),
			border = 1,
			border_color = "$border",
			ui.div { absolute = true, left = 0, right = 0, top = 0, bottom = 0, rounded = K.r(4), bg = "$zeron.whats_new.selection", opacity = pressed },
			K.text(10, "$text.secondary", label),
		}
	end
	return ui.column {
		w = WIDTH,
		shrink = 0,
		gap = K.sp(8),
		items = "center",
		K.card {
			relative = true,
			w = WIDTH,
			shrink = 0,
			p = K.raw(PAD),
			ui.div {
				absolute = true,
				left = PAD,
				right = PAD,
				h = ROW_H,
				rounded = K.r(6),
				bg = "$zeron.whats_new.wash_10",
				top = function(): number
					return PAD + ROW_H * (first() + 2 * second())
				end,
			},
			row(K.glyph("lucide-check", 11, "$zeron.whats_new.done"), "Ship the shop"),
			row(dot(ASK), "Fix login redirect", "Question", ASK),
			row(K.spinner(clock, 11), "Search page", "Working"),
			row(
				dot("$danger", function(): number
					return 1 - K.ramp(clock.t(), SECOND_AT + 0.3, 300, K.EASE_OUT)
				end),
				"Checkout tests",
				"Failed",
				"$danger"
			),
		},
		ui.row { shrink = 0, items = "center", gap = K.sp(4), chip("\u{2318}"), chip("\u{21e7}"), chip("J"), ui.div { w = 4 }, K.text(10, "$text.tertiary", "Next session that needs you") },
	}
end

return { period = 5.2, rest = 1.6, build = build }
