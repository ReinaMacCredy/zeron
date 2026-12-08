local K = require("@app/screens/shell/whats_new_visuals/kit")

local MENU_AT, PICK_AT, CLOSE_AT = 0.4, 1.1, 1.8
local TYPE_AT, SAVE_AT = 2.6, 4.1
local LINE = 'title = "My home"'

local function item(label: string, on: () -> boolean): Node
	return ui.row {
		h = 17,
		px = K.sp(6),
		items = "center",
		rounded = K.r(4),
		bg = function(): string
			return if on() then "$accent" else "#00000000"
		end,
		K.text(9.5, function(): string
			return if on() then "$accent.text" else "$text.primary"
		end, label),
	}
end

local function build(clock: K.Clock): Node
	local function menu(): number
		local t = clock.t()
		return K.ramp(t, MENU_AT, 160, K.EASE_OUT) * (1 - K.ramp(t, CLOSE_AT, 160, K.EASE_IN))
	end
	local function picked(): boolean
		return clock.t() >= PICK_AT
	end
	local function custom(): number
		return K.ramp(clock.t(), CLOSE_AT + 0.1, 260, K.EASE_OUT)
	end
	local function saved(): number
		return K.ramp(clock.t(), SAVE_AT, 300, K.EASE_OUT)
	end
	local dropdown = K.card {
		absolute = true,
		top = 18,
		left = 30,
		w = 150,
		p = K.raw(3),
		gap = K.raw(1),
		opacity = menu,
		shadow = "$shadow.md",
		item("Use Custom Interface…", picked),
		item("Use Zeron v3", function(): boolean
			return false
		end),
	}
	local chip = ui.row {
		absolute = true,
		top = 4,
		right = 8,
		h = 14,
		px = K.sp(5),
		gap = K.sp(3),
		items = "center",
		rounded = K.r(4),
		border = 1,
		border_color = "$zeron.whats_new.accent_edge",
		opacity = custom,
		K.glyph("folder", 9, "$accent"),
		K.text(8.5, "$text.secondary", "zeron-fork/ui"),
	}
	local heading = ui.overlay {
		h = 14,
		ui.div { opacity = function(): number
			return 1 - saved()
		end, K.bar(110) },
		ui.div { opacity = saved, K.text(11, "$text.primary", "My home") },
	}
	local window = ui.div {
		relative = true,
		shrink = 0,
		w = 210,
		h = 110,
		overflow = "visible",
		rounded = K.raw(10),
		border = 1,
		border_color = "$border",
		bg = "$zeron.whats_new.panel",
		ui.row {
			absolute = true,
			top = 4,
			left = 10,
			gap = K.sp(10),
			K.text(9.5, "$text.secondary", "File"),
			K.text(9.5, function(): string
				return if menu() > 0.05 then "$text.primary" else "$text.secondary"
			end, "View"),
		},
		chip,
		ui.column {
			absolute = true,
			top = 30,
			left = 12,
			right = 12,
			gap = K.sp(7),
			heading,
			K.bar(160),
			K.bar(120),
		},
		dropdown,
	}
	local editor = K.card {
		shrink = 0,
		w = 130,
		h = 110,
		p = K.raw(8),
		gap = K.sp(6),
		ui.row {
			items = "center",
			gap = K.sp(4),
			K.glyph("document", 9, "$text.secondary"),
			K.text(9, "$text.secondary", "home.luau"),
			ui.div { grow = 1 },
			ui.div { opacity = saved, K.text(8.5, "$accent", "Saved") },
		},
		K.bar(90),
		ui.row {
			items = "center",
			gap = K.sp(1),
			K.mono(8.5, "$text.primary", function(): string
				return K.typed(LINE, clock.t(), TYPE_AT, 0.07)
			end),
			ui.div { opacity = function(): number
				local t = clock.t()
				return if t >= TYPE_AT and t < SAVE_AT then 1 else 0
			end, K.caret(clock) },
		},
		K.bar(70),
	}
	return ui.row {
		shrink = 0,
		items = "center",
		gap = K.sp(12),
		window,
		editor,
	}
end

return { period = 6.4, rest = 2.4, build = build }
