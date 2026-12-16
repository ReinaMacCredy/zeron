local K = require("@app/screens/shell/whats_new_visuals/kit")

-- A Codex chat consults the advisor: its row reads Consulting advisor with a
-- spinner, then Consulted advisor, and opens to the question and the answer.
local ASK_AT, ANSWER_AT, OPEN_AT = 0.4, 2.0, 2.6
local WIDTH = 320

local function build(clock: K.Clock): Node
	local function t(): number
		return clock.t()
	end
	local function asked(): number
		return K.ramp(t(), ASK_AT, 220, K.EASE_OUT)
	end
	local function answered(): number
		return K.ramp(t(), ANSWER_AT, 180, K.EASE_OUT)
	end
	local function opened(): number
		return K.ramp(t(), OPEN_AT, 320, K.EASE_OUT_QUINT)
	end

	return ui.column {
		w = WIDTH,
		shrink = 0,
		gap = K.sp(8),
		ui.row {
			gap = K.raw(4),
			items = "center",
			K.text(9.5, "$text.tertiary", "Codex"),
			K.text(9.5, "$text.tertiary", "\u{b7} Shop checkout"),
		},
		ui.column { gap = K.raw(4), K.bar(260), K.bar(200) },
		ui.row {
			shrink = 0,
			h = 18,
			items = "center",
			gap = K.raw(6),
			opacity = asked,
			K.glyph("chat-round-line", 12, "$text.secondary"),
			ui.overlay {
				shrink = 0,
				ui.row {
					items = "center",
					gap = K.raw(5),
					opacity = function(): number
						return 1 - answered()
					end,
					K.text(10.5, "$text.secondary", "Consulting advisor"),
					K.spinner(clock, 10),
				},
				ui.text { "Consulted advisor", text_size = K.raw(10.5), color = "$text.secondary", wrap = false, opacity = answered },
			},
		},
		ui.div {
			w = WIDTH,
			shrink = 0,
			overflow = "hidden",
			h = function(): number
				return 66 * opened()
			end,
			ui.column(K.surface {
				w = WIDTH,
				shrink = 0,
				p = K.sp(8),
				gap = K.sp(4),
				K.text(9, "$text.tertiary", "Question"),
				K.text(10, "$text.primary", "Is the cart total safe to cache per user?"),
				K.text(9, "$text.tertiary", "Answer"),
				ui.column { gap = K.raw(3), K.bar(280), K.bar(220) },
			}),
		},
	}
end

return { period = 5.4, rest = 3.6, build = build }
