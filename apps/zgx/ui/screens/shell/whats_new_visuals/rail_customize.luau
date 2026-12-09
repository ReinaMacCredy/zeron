local K = require("@app/screens/shell/whats_new_visuals/kit")

local OPEN_AT, SHUFFLE_AT, DARK_AT, CLOSE_AT = 0.6, 1.9, 3.3, 5.2
local RAIL = 30
local ACCENTS = { "$accent", "$success", "$warning", "$danger" }

local function rail_button(icon: string, lit: () -> number): Node
	return ui.row {
		relative = true,
		shrink = 0,
		w = 20,
		h = 20,
		items = "center",
		justify = "center",
		ui.div { absolute = true, left = 0, right = 0, top = 0, bottom = 0, rounded = K.r(6), bg = "$zeron.whats_new.wash_10", opacity = lit },
		K.glyph(icon :: any, 12, "$text.secondary"),
	}
end

local function heading(copy: string): Node
	return ui.text { copy, text_size = K.raw(9), weight = "$font.weight.medium", color = "$text.tertiary", wrap = false }
end

local function button(copy: string): Node
	return ui.row {
		shrink = 0,
		h = 16,
		px = K.sp(6),
		items = "center",
		rounded = K.r(4),
		border = 1,
		border_color = "$border",
		K.text(9, "$text.primary", copy),
	}
end

local function build(clock: K.Clock): Node
	local function open(): number
		local t = clock.t()
		return K.ramp(t, OPEN_AT, 200, K.EASE_OUT) * (1 - K.ramp(t, CLOSE_AT, 200, K.EASE_IN))
	end
	local function shuffled(): number
		return K.ramp(clock.t(), SHUFFLE_AT, 360, K.EASE_IN_OUT)
	end
	local function dark(): number
		return K.ramp(clock.t(), DARK_AT, 220, K.EASE_OUT_QUINT)
	end
	local rail = ui.column {
		shrink = 0,
		w = RAIL,
		h = 150,
		py = K.sp(8),
		items = "center",
		gap = K.sp(6),
		rounded = K.raw(10),
		border = 1,
		border_color = "$border",
		bg = "$zeron.whats_new.panel",
		rail_button("chat-round-line", function(): number
			return 0
		end),
		rail_button("checklist", function(): number
			return 0
		end),
		ui.div { grow = 1 },
		rail_button("lucide-square-pen", open),
		ui.div { shrink = 0, w = 16, h = 16, rounded = "$radius.full", bg = "$zeron.whats_new.accent_16", border = 1, border_color = "$zeron.whats_new.accent_edge" },
	}
	local picture = ui.div {
		relative = true,
		shrink = 0,
		w_full = true,
		h = 30,
		overflow = "hidden",
		rounded = K.r(6),
		border = 1,
		border_color = "$border",
		bg = "$zeron.whats_new.accent_16",
		ui.div { absolute = true, left = 0, right = 0, top = 0, bottom = 0, bg = "$zeron.whats_new.split.fill", opacity = shuffled },
		ui.div {
			absolute = true,
			left = 10,
			bottom = 6,
			w = 46,
			h = 10,
			rounded = "$radius.full",
			bg = "$zeron.whats_new.accent_rule",
			x = function(): number
				return K.lerp(0, 90, shuffled())
			end,
		},
	}
	local scheme_w = 46
	local scheme = ui.div {
		relative = true,
		shrink = 0,
		w = 3 * scheme_w,
		h = 18,
		rounded = K.r(6),
		bg = "$zeron.whats_new.wash_06",
		ui.div {
			absolute = true,
			top = 2,
			w = scheme_w - 4,
			h = 14,
			rounded = K.r(4),
			bg = "$zeron.whats_new.raised",
			left = function(): number
				return K.lerp(2, 2 * scheme_w + 2, dark())
			end,
		},
		ui.row {
			absolute = true,
			left = 0,
			right = 0,
			top = 0,
			bottom = 0,
			ui.row { w = scheme_w, items = "center", justify = "center", K.text(9, "$text.primary", "System") },
			ui.row { w = scheme_w, items = "center", justify = "center", K.text(9, "$text.primary", "Light") },
			ui.row { w = scheme_w, items = "center", justify = "center", K.text(9, "$text.primary", "Dark") },
		},
	}
	local accents: { [any]: any } = { shrink = 0, gap = K.sp(6), items = "center" }
	for i, ink in ACCENTS do
		table.insert(
			accents,
			ui.div {
				shrink = 0,
				w = 12,
				h = 12,
				rounded = "$radius.full",
				bg = ink,
				border = if i == 1 then 2 else 0,
				border_color = "$text.primary",
			}
		)
	end
	local panel = K.card {
		shrink = 0,
		w = 190,
		p = K.raw(7),
		gap = K.raw(5),
		shadow = "$shadow.md",
		opacity = open,
		x = function(): number
			return -6 * (1 - open())
		end,
		heading("Background"),
		picture,
		ui.row { shrink = 0, gap = K.sp(4), button("Replace"), button("Shuffle"), button("Remove") },
		heading("Colors"),
		scheme,
		ui.row(accents),
		ui.row {
			shrink = 0,
			h = 16,
			gap = K.sp(4),
			items = "center",
			K.glyph("settings", 10, "$text.secondary"),
			K.text(9.5, "$text.primary", "All appearance settings"),
		},
	}
	return ui.row {
		shrink = 0,
		items = "end",
		gap = K.sp(8),
		rail,
		panel,
	}
end

return { period = 6.2, rest = 2.6, build = build }
