local K = require("@app/screens/shell/whats_new_visuals/kit")

local WIDTH, HEIGHT, LINE_H = 320, 150, 13
local CARET_AT, ERASE_AT, TYPE_AT, PRESS_AT, SAVED_AT = 0.4, 0.8, 1.3, 3.2, 3.35
local TABS = { "Status", "Config", "Stats", "Zeron" }

local function number(t: number): string
	if t < ERASE_AT then
		return "30"
	elseif t < ERASE_AT + 0.15 then
		return "3"
	elseif t < TYPE_AT then
		return ""
	elseif t < TYPE_AT + 0.15 then
		return "4"
	end
	return "45"
end

local function line(n: number, ...: Node): Node
	local props: { [any]: any } = { shrink = 0, h = LINE_H, items = "center", gap = 0, K.mono(9, "$text.tertiary", string.format("%2d  ", n)) }
	for _, part in { ... } do
		table.insert(props, part)
	end
	return ui.row(props)
end

local function code(copy: string | () -> string): Node
	return K.mono(9, "$text.secondary", copy)
end

local function value(copy: string | () -> string): Node
	return K.mono(9, "$accent", copy)
end

local function build(clock: K.Clock): Node
	local function dirty(): boolean
		local t = clock.t()
		return t >= ERASE_AT and t < SAVED_AT
	end
	local function saved(): boolean
		return clock.t() >= SAVED_AT
	end
	local tabs: { [any]: any } = { relative = true, shrink = 0, h = 20, gap = K.sp(10), items = "center", border_sides = { 0, 0, 1, 0 }, border_color = "$zeron.divider.line" }
	table.insert(tabs, K.text(9.5, "$text.tertiary", "Settings"))
	for _, name in TABS do
		table.insert(tabs, K.text(9.5, "$text.secondary", name))
	end
	table.insert(tabs, ui.row {
		relative = true,
		shrink = 0,
		h_full = true,
		gap = K.sp(4),
		items = "center",
		K.mono(9.5, "$text.primary", "settings.json"),
		ui.show(dirty, ui.div { shrink = 0, w = 5, h = 5, rounded = "$radius.full", bg = "$warning" }),
		ui.div { absolute = true, left = 0, right = 0, bottom = -1, h = 2, rounded = "$radius.full", bg = "$accent" },
	})
	local editor = ui.column {
		shrink = 0,
		w_full = true,
		py = K.sp(4),
		px = K.sp(6),
		rounded = K.r(6),
		border = 1,
		border_color = "$border",
		bg = "$zeron.whats_new.raised",
		line(1, code("{")),
		line(2, code('  "model": '), value('"opus"'), code(",")),
		line(
			3,
			code('  "cleanupPeriodDays": '),
			value(function(): string
				return number(clock.t())
			end),
			ui.show(function(): boolean
				local t = clock.t()
				return t >= CARET_AT and t < PRESS_AT
			end, ui.div { shrink = 0, w = 1, h = 10, bg = "$text.primary" }),
			code(",")
		),
		line(4, code('  "env": { "EXAMPLE_FLAG": '), value('"1"'), code(" }")),
		line(5, code("}")),
	}
	local save = ui.row {
		shrink = 0,
		h = 18,
		px = K.sp(10),
		items = "center",
		rounded = K.r(4),
		bg = function(): string
			return if dirty() then "$text.primary" else "$zeron.whats_new.wash_10"
		end,
		scale = function(): number
			local t = clock.t()
			return 1 - 0.08 * K.ramp(t, PRESS_AT, 90, K.EASE_OUT) * (1 - K.ramp(t, PRESS_AT + 0.12, 160, K.EASE_OUT))
		end,
		K.text(9.5, function(): string
			return if dirty() then "$background" else "$text.tertiary"
		end, "Save"),
	}
	return K.card {
		w = WIDTH,
		h = HEIGHT,
		shrink = 0,
		px = K.sp(10),
		pb = K.sp(8),
		gap = K.sp(6),
		ui.row(tabs),
		K.mono(10, "$text.primary", "~/.claude/settings.json"),
		editor,
		ui.row {
			shrink = 0,
			h = 18,
			items = "center",
			gap = K.sp(6),
			K.clip(9, "$text.secondary", function(): string
				return if saved() then "Saved. Some settings apply to new sessions only." elseif dirty() then "Unsaved changes" else ""
			end),
			ui.show(dirty, ui.row { shrink = 0, h = 18, px = K.sp(8), items = "center", rounded = K.r(4), bg = "$zeron.whats_new.wash_10", K.text(9.5, "$text.primary", "Discard") }),
			save,
		},
	}
end

return { period = 5.4, rest = 4.2, build = build }
