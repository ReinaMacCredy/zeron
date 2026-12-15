local K = require("@app/screens/shell/whats_new_visuals/kit")

local OFF_AT, ON_AT, HOVER_AT = 1.6, 3.4, 4.8
local WIDTH = 320

local function rule(): Node
	return ui.div { shrink = 0, w_full = true, h = 1, bg = "$zeron.divider.line" }
end

local function line(label: string, value: string): Node
	return ui.row {
		shrink = 0,
		h = 20,
		px = K.sp(10),
		items = "center",
		ui.div { shrink = 0, w = 70, K.text(10, "$text.secondary", label) },
		K.text(10, "$text.primary", value),
	}
end

local function build(clock: K.Clock): Node
	local function on(): number
		local t = clock.t()
		return 1 - K.ramp(t, OFF_AT, 180, K.EASE_OUT) * (1 - K.ramp(t, ON_AT, 180, K.EASE_OUT))
	end
	local switch = ui.div {
		relative = true,
		shrink = 0,
		w = 28,
		h = 16,
		rounded = "$radius.full",
		bg = "$zeron.switch.track",
		ui.div { absolute = true, left = 0, right = 0, top = 0, bottom = 0, rounded = "$radius.full", bg = "$zeron.switch.on", opacity = on },
		ui.div {
			absolute = true,
			top = 2,
			w = 12,
			h = 12,
			rounded = "$radius.full",
			bg = "$zeron.switch.knob",
			shadow = "$zeron.switch.knob_lift",
			left = function(): number
				return K.lerp(2, 14, on())
			end,
		},
	}
	return ui.column {
		w = WIDTH,
		shrink = 0,
		gap = K.sp(4),
		ui.row {
			shrink = 0,
			h = 18,
			items = "baseline",
			gap = K.sp(6),
			ui.text { "Gaming PC", text_size = K.raw(13), weight = "$font.weight.semibold", color = "$text.primary", wrap = false },
			K.text(9.5, "$text.tertiary", "Windows \u{b7} v0.3.27"),
		},
		K.card {
			w_full = true,
			shrink = 0,
			py = K.sp(2),
			line("Toolchains", "rustc 1.92.0, node 24.1.0, msvc 17.12"),
			rule(),
			line("Agents", "Claude Code, Codex"),
			rule(),
			ui.row {
				shrink = 0,
				h = 28,
				px = K.sp(10),
				gap = K.sp(8),
				items = "center",
				K.text(10.5, "$text.primary", "Accept work from your other devices"),
				ui.div { grow = 1 },
				switch,
			},
		},
		ui.text { "Projects on this device", text_size = K.raw(9.5), weight = "$font.weight.medium", color = "$text.tertiary", wrap = false, pt = K.sp(4) },
		K.card {
			w_full = true,
			shrink = 0,
			h = 28,
			px = K.sp(10),
			justify = "center",
			ui.row {
				w_full = true,
				items = "center",
				gap = K.sp(6),
				K.glyph("folder", 12, "$text.secondary"),
				K.text(10.5, "$text.primary", "shop"),
				ui.div { grow = 1 },
				K.text(9.5, "$text.tertiary", "2.1 GB"),
				ui.row {
					relative = true,
					shrink = 0,
					h = 20,
					px = K.sp(6),
					items = "center",
					ui.div {
						absolute = true,
						left = 0,
						right = 0,
						top = 0,
						bottom = 0,
						rounded = K.r(6),
						bg = "$zeron.whats_new.wash_08",
						opacity = function(): number
							local t = clock.t()
							return K.ramp(t, HOVER_AT, 140, K.EASE_OUT) * (1 - K.ramp(t, HOVER_AT + 0.9, 200, K.EASE_IN))
						end,
					},
					K.text(10, "$text.secondary", "Forget"),
				},
			},
		},
	}
end

return { period = 6.6, rest = 1.0, build = build }
