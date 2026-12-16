local K = require("@app/screens/shell/whats_new_visuals/kit")

-- Appearance > Fonts > Font smoothing: the switch turns on and the sample text
-- under it goes from thin outlines to fuller strokes.
local ON_AT = 1.2
local WIDTH, HEIGHT = 300, 100
local TRACK_W, TRACK_H, KNOB = 26, 15, 11
local SAMPLE = "Ship the shop by Friday"

local function build(clock: K.Clock): Node
	local function on(): number
		return K.ramp(clock.t(), ON_AT, 220, K.EASE_OUT)
	end

	local function sample(weight: string, shown: () -> number): Node
		return ui.text {
			SAMPLE,
			absolute = true,
			left = 0,
			top = 0,
			text_size = K.raw(15),
			weight = weight,
			color = "$text.primary",
			wrap = false,
			opacity = shown,
		}
	end

	return K.card {
		w = WIDTH,
		h = HEIGHT,
		shrink = 0,
		relative = true,
		overflow = "hidden",
		ui.row {
			absolute = true,
			left = 16,
			right = 16,
			top = 14,
			items = "center",
			gap = K.sp(8),
			ui.column { grow = 1, gap = K.raw(2), K.text(10.5, "$text.primary", "Font smoothing"), K.text(8.5, "$text.tertiary", "Fuller, smoother text strokes") },
			ui.div {
				shrink = 0,
				relative = true,
				w = TRACK_W,
				h = TRACK_H,
				rounded = "$radius.full",
				bg = function(): string
					return if on() > 0.5 then "$accent" else "$border.strong"
				end,
				ui.div {
					absolute = true,
					top = (TRACK_H - KNOB) / 2,
					left = function(): number
						return 2 + (TRACK_W - KNOB - 4) * on()
					end,
					w = KNOB,
					h = KNOB,
					rounded = "$radius.full",
					bg = "#ffffff",
				},
			},
		},
		ui.div { absolute = true, left = 16, right = 16, top = 52, h = 1, bg = "$zeron.divider.subtle" },
		ui.div {
			absolute = true,
			left = 16,
			top = 64,
			w = WIDTH - 32,
			h = 22,
			sample("$font.weight.light", function(): number
				return 1 - on()
			end),
			sample("$font.weight.medium", on),
		},
	}
end

return { period = 3.6, rest = 1.2, build = build }
