local K = require("@app/screens/shell/whats_new_visuals/kit")

local LEAD_AT, FRAME_AT, STAT_AT, BARS_AT, SLIDER_AT, DRAG_AT, DRAG_MS, AFTER_AT = 0.2, 1.0, 1.3, 1.7, 2.6, 3.5, 1300, 5.1
local WIDTH, INNER, BARS_H, BAR_W, THUMB = 330, 308, 36, 30, 12
local BARS, STEP = 6, 5
local FROM, TO = 3, 8
local TOP = (1 + TO / 100) ^ (BARS * STEP)

local LEAD = "The longer you save, the more the rate matters:"
local AFTER = "Drag the rate to try your own."

local function build(clock: K.Clock): Node
	local function t(): number
		return clock.t()
	end
	local function dragged(): number
		return K.ramp(t(), DRAG_AT, DRAG_MS, K.EASE_IN_OUT)
	end
	local function rate(): number
		return math.floor(K.lerp(FROM, TO, dragged()) * 10 + 0.5) / 10
	end
	local function total(years: number): number
		return (1 + rate() / 100) ^ years
	end
	local function fades(at: number): () -> number
		return function(): number
			return K.ramp(t(), at, 240, K.EASE_OUT)
		end
	end
	local function written(copy: string, at: number): Node
		return ui.row {
			h = 16,
			shrink = 0,
			items = "center",
			K.text(11, "$text.primary", function(): string
				return K.typed(copy, t(), at, 0.016)
			end),
		}
	end
	local function bar(n: number): Node
		return ui.div {
			shrink = 0,
			w = BAR_W,
			rounded = K.r(4),
			bg = "$accent",
			h = function(): number
				return BARS_H * total(n * STEP) / TOP * K.ramp(t(), BARS_AT + 0.12 * (n - 1), 320, K.EASE_OUT_QUINT)
			end,
		}
	end
	local function along(): number
		return (INNER - 22 - THUMB) * K.lerp(0.25, 0.8, dragged())
	end

	return ui.column {
		w = WIDTH,
		shrink = 0,
		gap = K.sp(4),
		written(LEAD, LEAD_AT),
		ui.column(K.surface {
			w = WIDTH,
			h = 112,
			shrink = 0,
			p = K.sp(10),
			gap = K.sp(6),
			opacity = fades(FRAME_AT),
			ui.row {
				shrink = 0,
				items = "end",
				gap = K.sp(6),
				opacity = fades(STAT_AT),
				ui.text {
					function(): string
						return string.format("$%.1fk", total(BARS * STEP))
					end,
					text_size = K.raw(16),
					weight = "$font.weight.semibold",
					color = "$text.primary",
					tabular = true,
					wrap = false,
					shrink = 0,
				},
				K.text(10, "$text.tertiary", "from $1k after 30 years"),
			},
			ui.row { h = BARS_H, w_full = true, shrink = 0, items = "end", justify = "between", bar(1), bar(2), bar(3), bar(4), bar(5), bar(6) },
			ui.row {
				w_full = true,
				h = 16,
				shrink = 0,
				items = "center",
				gap = K.sp(8),
				opacity = fades(SLIDER_AT),
				ui.div {
					relative = true,
					grow = 1,
					h = THUMB,
					ui.div { absolute = true, left = 0, right = 0, top = 4, h = 4, rounded = "$radius.full", bg = "$zeron.whats_new.wash_10" },
					ui.div {
						absolute = true,
						left = 0,
						top = 4,
						h = 4,
						rounded = "$radius.full",
						bg = "$accent",
						w = function(): number
							return along() * 0.86 + THUMB / 2
						end,
					},
					ui.div {
						absolute = true,
						left = 0,
						top = 0,
						w = THUMB,
						h = THUMB,
						rounded = "$radius.full",
						bg = "$text.primary",
						x = function(): number
							return along() * 0.86
						end,
					},
				},
				K.mono(10, "$text.secondary", function(): string
					return string.format("%.1f%%", rate())
				end),
			},
		}),
		written(AFTER, AFTER_AT),
	}
end

return { period = 7.2, rest = 6, build = build }
