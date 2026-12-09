local K = require("@app/screens/shell/whats_new_visuals/kit")

local ON_AT, OPEN_AT, SYNC_AT = 0.6, 1.8, 2.9
local WIN_W, TAB_W, TAB_H, GAP = 150, 44, 16, 3

local function switch(on: () -> number): Node
	return ui.div {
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
end

local function tab(title: string, ink: string, x: number, shown: () -> number, lit: boolean?): Node
	return ui.row {
		absolute = true,
		top = 0,
		left = x,
		w = TAB_W,
		h = TAB_H,
		px = K.raw(5),
		gap = K.raw(4),
		items = "center",
		overflow = "hidden",
		rounded = K.raw(5),
		bg = if lit then "$zeron.whats_new.wash_10" else nil,
		opacity = shown,
		y = function(): number
			return 4 * (1 - shown())
		end,
		ui.div { shrink = 0, w = 6, h = 6, rounded = "$radius.full", bg = ink },
		K.clip(9, "$text.primary", title),
	}
end

local function window(icon: string, name: string, arrives: () -> number): Node
	local function one(): number
		return 1
	end
	return K.card {
		w = WIN_W,
		shrink = 0,
		p = K.sp(8),
		gap = K.sp(8),
		ui.row { shrink = 0, h = 14, items = "center", gap = K.raw(5), K.glyph(icon :: any, 11, "$text.secondary"), K.text(10.5, "$text.secondary", name) },
		ui.div {
			relative = true,
			shrink = 0,
			w_full = true,
			h = TAB_H,
			tab("Shop", "$accent", 0, one, true),
			tab("Usage", "$text.tertiary", TAB_W + GAP, one),
			tab("Login", "$warning", 2 * (TAB_W + GAP), arrives),
		},
		ui.column { shrink = 0, gap = K.sp(6), pt = K.sp(2), K.bar(110), K.bar(80) },
	}
end

local function build(clock: K.Clock): Node
	local function on(): number
		return K.ramp(clock.t(), ON_AT, 180, K.EASE_OUT)
	end
	local function opened(): number
		return K.ramp(clock.t(), OPEN_AT, 260, K.EASE_OUT)
	end
	local function synced(): number
		return K.ramp(clock.t(), SYNC_AT, 260, K.EASE_OUT)
	end
	return ui.column {
		shrink = 0,
		gap = K.sp(12),
		items = "center",
		K.card {
			shrink = 0,
			w = 2 * WIN_W + 16,
			h = 30,
			px = K.sp(10),
			justify = "center",
			ui.row {
				w_full = true,
				items = "center",
				gap = K.sp(8),
				K.text(10.5, "$text.primary", "Sync tabs across devices"),
				ui.div { grow = 1 },
				switch(on),
			},
		},
		ui.row {
			shrink = 0,
			gap = K.sp(16),
			window("laptop", "MacBook Pro", opened),
			window("monitor", "Gaming PC", synced),
		},
	}
end

return { period = 6.2, rest = 4.0, build = build }
