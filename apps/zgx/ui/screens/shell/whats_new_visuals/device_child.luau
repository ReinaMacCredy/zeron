local K = require("@app/screens/shell/whats_new_visuals/kit")

local ASK_AT, START_AT, FINISH_AT, BACK_AT, HOVER_AT = 0.2, 0.8, 3.0, 3.5, 4.6
local WIDTH = 340

local function chip(icon: string, label: Node): Node
	return ui.row {
		shrink = 0,
		h = 18,
		px = K.sp(6),
		items = "center",
		gap = K.raw(4),
		rounded = "$radius.full",
		border = 1,
		border_color = "$border.strong",
		K.glyph(icon :: any, 10, "$text.secondary"),
		label,
	}
end

local function build(clock: K.Clock): Node
	local function finished(): number
		return K.ramp(clock.t(), FINISH_AT, 200, K.EASE_OUT)
	end
	local function working(): number
		return 1 - finished()
	end
	local function back(): number
		return K.ramp(clock.t(), BACK_AT, 240, K.EASE_OUT_QUINT)
	end
	local function started(): number
		return K.ramp(clock.t(), START_AT, 240, K.EASE_OUT_QUINT)
	end
	local status = ui.overlay {
		shrink = 0,
		ui.row { opacity = working, items = "center", gap = K.raw(5), K.spinner(clock, 12), K.text(10.5, "$text.secondary", "Working") },
		ui.row { opacity = finished, items = "center", gap = K.raw(5), K.glyph("lucide-check", 12, "$zeron.whats_new.done"), K.text(10.5, "$text.secondary", "Finished") },
	}
	local row = ui.row {
		shrink = 0,
		h = 22,
		items = "center",
		gap = K.sp(6),
		K.text(11, "$text.primary", "Windows build"),
		chip("global", K.text(9.5, "$text.primary", "Gaming PC")),
		status,
	}
	local result = ui.row {
		shrink = 0,
		h = 24,
		items = "center",
		gap = K.sp(6),
		opacity = back,
		y = function(): number
			return (1 - back()) * 4
		end,
		chip("git-branch", K.mono(9.5, "$text.primary", "zeron/gaming-pc/main")),
		ui.div { grow = 1 },
		ui.row {
			relative = true,
			shrink = 0,
			h = 22,
			px = K.sp(8),
			items = "center",
			rounded = K.r(6),
			bg = "$zeron.whats_new.wash_08",
			ui.div {
				absolute = true,
				left = 0,
				right = 0,
				top = 0,
				bottom = 0,
				rounded = K.r(6),
				bg = "$zeron.whats_new.wash_08",
				opacity = function(): number
					return K.ramp(clock.t(), HOVER_AT, 140, K.EASE_OUT)
				end,
			},
			ui.text { "View diff", text_size = K.raw(10.5), weight = "$font.weight.semibold", color = "$text.primary", wrap = false },
		},
	}
	return ui.column {
		w = WIDTH,
		shrink = 0,
		gap = K.sp(8),
		ui.row {
			w_full = true,
			justify = "end",
			opacity = function(): number
				return K.ramp(clock.t(), ASK_AT, 220, K.EASE_OUT)
			end,
			ui.row {
				shrink = 0,
				h = 22,
				px = K.sp(8),
				items = "center",
				rounded = K.raw(10),
				bg = "$zeron.whats_new.wash_08",
				K.text(11, "$text.primary", "Build the shop for Windows on Gaming PC"),
			},
		},
		K.card {
			w = WIDTH,
			shrink = 0,
			px = K.sp(10),
			py = K.sp(8),
			gap = K.sp(4),
			opacity = started,
			y = function(): number
				return (1 - started()) * 6
			end,
			ui.row {
				h = 14,
				items = "center",
				gap = K.raw(4),
				K.text(10, "$text.secondary", "Delegated to a subagent"),
				K.text(10, "$text.tertiary", function(): string
					return if clock.t() < FINISH_AT then "\u{b7} 1 running" else ""
				end),
			},
			ui.row {
				shrink = 0,
				gap = K.sp(6),
				items = "start",
				ui.div {
					shrink = 0,
					w = 8,
					h = 12,
					ml = K.sp(4),
					border_sides = { 0, 0, 1, 1 },
					border_color = "$zeron.divider.strong",
				},
				ui.column { grow = 1, min_w = 0, gap = K.sp(2), row, result },
			},
		},
	}
end

return { period = 6.8, rest = 5.2, build = build }
