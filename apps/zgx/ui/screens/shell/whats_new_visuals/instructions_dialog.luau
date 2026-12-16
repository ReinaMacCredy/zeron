local K = require("@app/screens/shell/whats_new_visuals/kit")

local WIDTH, HEIGHT, ROW_H = 300, 146, 16
local FIRST_AT, TYPE_AT, SWITCH_AT, CLAUDE_AT = 0.3, 1.3, 2.9, 3.5
local PER_CHAR = 0.035
local AGENTS_LINES = { "Run `make test` before you commit.", "Prices are integers in cents." }
local AGENTS_TYPED = "Do not edit files under `dist/`."
local CLAUDE_TYPED = "Ask before you change the schema."
local AGENTS_W, CLAUDE_X, CLAUDE_W = 72, 80, 132

local function row(copy: string | () -> string, ink: string, shown: () -> number): Node
	return ui.row {
		shrink = 0,
		h = ROW_H,
		px = K.sp(8),
		gap = K.sp(6),
		items = "center",
		border_sides = { 0, 0, 1, 0 },
		border_color = "$zeron.divider.line",
		opacity = shown,
		ui.div { shrink = 0, w = 3, h = 3, rounded = "$radius.full", bg = "$text.tertiary" },
		K.clip(9.5, ink, copy),
	}
end

local function typing(clock: K.Clock, copy: string, start: number): Node
	local function typed(): string
		return K.typed(copy, clock.t(), start, PER_CHAR)
	end
	return ui.row {
		shrink = 0,
		h = ROW_H,
		px = K.sp(8),
		gap = K.sp(6),
		items = "center",
		ui.show(function(): boolean
			return clock.t() >= start
		end, ui.div { shrink = 0, w = 3, h = 3, rounded = "$radius.full", bg = "$text.tertiary" }),
		ui.text {
			function(): string
				return if clock.t() < start then "Add a line" else typed()
			end,
			text_size = K.raw(9.5),
			color = function(): string
				return if clock.t() < start then "$text.tertiary" else "$text.primary"
			end,
			wrap = false,
			shrink = 0,
		},
		ui.show(function(): boolean
			local t = clock.t()
			return t >= start and t < start + #copy * PER_CHAR + 0.6
		end, ui.div { shrink = 0, w = 1, h = 11, bg = "$text.primary" }),
	}
end

local function box(props: { [any]: any }): Node
	props.absolute = true
	props.left = 0
	props.right = 0
	props.top = 0
	props.rounded = K.r(6)
	props.border = 1
	props.border_color = "$border"
	props.bg = "$zeron.whats_new.raised"
	props.overflow = "hidden"
	return ui.column(props)
end

local function tab(name: string, w: number, badge: string?, dirty: () -> boolean, on: () -> boolean): Node
	return ui.row {
		shrink = 0,
		w = w,
		h = 18,
		px = K.sp(4),
		gap = K.sp(4),
		items = "center",
		K.mono(10, function(): string
			return if on() then "$text.primary" else "$text.secondary"
		end, name),
		if badge then K.text(8.5, "$text.tertiary", badge) else nil,
		ui.show(dirty, ui.div { shrink = 0, w = 5, h = 5, rounded = "$radius.full", bg = "$warning" }),
	}
end

local function build(clock: K.Clock): Node
	local function switched(): number
		return K.ramp(clock.t(), SWITCH_AT, 260, K.EASE_OUT_QUINT)
	end
	local function on_claude(): boolean
		return switched() >= 0.5
	end
	local function line_in(i: number): () -> number
		return function(): number
			return K.ramp(clock.t(), FIRST_AT + (i - 1) * 0.4, 220, K.EASE_OUT)
		end
	end
	local function agents_dirty(): boolean
		return clock.t() >= TYPE_AT
	end
	local function claude_dirty(): boolean
		return clock.t() >= CLAUDE_AT
	end
	local agents = box {
		opacity = function(): number
			return 1 - switched()
		end,
		row(AGENTS_LINES[1], "$text.primary", line_in(1)),
		row(AGENTS_LINES[2], "$text.primary", line_in(2)),
		typing(clock, AGENTS_TYPED, TYPE_AT),
	}
	local claude = box {
		opacity = switched,
		ui.row {
			shrink = 0,
			h = ROW_H,
			px = K.sp(8),
			gap = K.sp(4),
			items = "center",
			border_sides = { 0, 0, 1, 0 },
			border_color = "$zeron.divider.line",
			K.glyph("document", 10, "$text.secondary"),
			K.text(9.5, "$text.secondary", "Includes"),
			K.text(9.5, "$text.primary", "AGENTS.md"),
			ui.div { grow = 1 },
			K.clip(8, "$text.tertiary", "Claude reads AGENTS.md through this line"),
		},
		typing(clock, CLAUDE_TYPED, CLAUDE_AT),
	}
	return K.card {
		w = WIDTH,
		h = HEIGHT,
		shrink = 0,
		p = K.sp(8),
		gap = K.sp(4),
		ui.row {
			shrink = 0,
			h = 18,
			items = "center",
			gap = K.sp(6),
			ui.text { "Instructions for shop", grow = 1, min_w = 0, truncate = true, text_size = K.raw(11.5), weight = "$font.weight.semibold", color = "$text.primary" },
			ui.row {
				shrink = 0,
				h = 16,
				p = K.raw(1.5),
				rounded = K.r(4),
				bg = "$zeron.whats_new.wash_08",
				opacity = function(): number
					return 1 - switched()
				end,
				ui.row { h_full = true, px = K.sp(6), items = "center", rounded = K.raw(3), bg = "$zeron.whats_new.raised", K.text(8.5, "$text.primary", "Lines") },
				ui.row { h_full = true, px = K.sp(6), items = "center", K.text(8.5, "$text.secondary", "Source") },
			},
			K.glyph("close", 9, "$text.tertiary"),
		},
		ui.row {
			relative = true,
			shrink = 0,
			h = 20,
			gap = K.sp(8),
			items = "center",
			border_sides = { 0, 0, 1, 0 },
			border_color = "$zeron.divider.line",
			tab("AGENTS.md", AGENTS_W, nil, agents_dirty, function(): boolean
				return not on_claude()
			end),
			tab("CLAUDE.md", CLAUDE_W, "Not created", claude_dirty, on_claude),
			ui.div {
				absolute = true,
				bottom = -1,
				h = 2,
				rounded = "$radius.full",
				bg = "$accent",
				left = function(): number
					return K.lerp(0, CLAUDE_X, switched())
				end,
				w = function(): number
					return K.lerp(AGENTS_W, CLAUDE_W, switched())
				end,
			},
		},
		ui.div { relative = true, w_full = true, h = ROW_H * 3 + 2, mt = K.sp(2), agents, claude },
		ui.row {
			shrink = 0,
			h = 18,
			mt = K.sp(2),
			items = "center",
			gap = K.sp(6),
			K.clip(9, "$text.secondary", function(): string
				return if on_claude() then "CLAUDE.md Created when you save" else "AGENTS.md in ~/shop"
			end),
			ui.row {
				shrink = 0,
				h = 18,
				px = K.sp(10),
				items = "center",
				rounded = K.r(4),
				bg = function(): string
					return if agents_dirty() then "$text.primary" else "$zeron.whats_new.wash_10"
				end,
				K.text(9.5, function(): string
					return if agents_dirty() then "$background" else "$text.tertiary"
				end, "Save"),
			},
		},
	}
end

return { period = 6.2, rest = 5.0, build = build }
