local K = require("@app/screens/shell/whats_new_visuals/kit")

local WIDTH, PANE_H, STRIP = 280, 128, 22
local FIELD_W, FIELD_H = 150, 20
local EMAIL, PASSWORD, BUTTON = 44, 68, 94
local EMAIL_AT, PASSWORD_AT, CLICK_AT, DONE_AT = 0.4, 1.9, 3.1, 3.9
local GLIDE = 0.45

local MOVES = {
	{ at = EMAIL_AT, x = 14 + FIELD_W - 30, y = EMAIL + 12 },
	{ at = PASSWORD_AT, x = 14 + FIELD_W - 30, y = PASSWORD + 12 },
	{ at = CLICK_AT, x = 14 + 40, y = BUTTON + 12 },
}

local LABELS = { "Typing into \u{201c}Email\u{201d}", "Typing into \u{201c}Password\u{201d}", "Clicking \u{201c}Sign in\u{201d}" }

local function cursor(): string
	local fill = ui.theme.get("accent")
	local edge = ui.theme.get("accent.text")
	return `code:<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 18 18"><path d="M2 1.5 15.5 8 9.3 9.4 6.6 15.6Z" fill="{fill}" stroke="{edge}" stroke-width="1.3" stroke-linejoin="round"/></svg>`
end

local function field(top: number, copy: () -> string): Node
	return ui.row {
		absolute = true,
		left = 14,
		top = top,
		w = FIELD_W,
		h = FIELD_H,
		px = K.sp(6),
		items = "center",
		rounded = K.r(4),
		border = 1,
		border_color = "$border.strong",
		bg = "$zeron.whats_new.raised",
		K.text(10, "$text.primary", copy),
	}
end

local function build(clock: K.Clock): Node
	local function step(): number
		local t = clock.t()
		local n = 0
		for i, m in MOVES do
			if t >= m.at then
				n = i
			end
		end
		return n
	end
	local function pos(axis: string): number
		local t = clock.t()
		local x, y = 220, 40
		for _, m in MOVES do
			local k = K.ramp(t, m.at, GLIDE * 1000, K.EASE_OUT)
			x = K.lerp(x, m.x, k)
			y = K.lerp(y, m.y, k)
		end
		return if axis == "x" then x else y
	end
	local function held(): number
		return 1 - K.ramp(clock.t(), DONE_AT + 0.6, 200, K.EASE_IN)
	end
	local function ripple(): number
		return K.ramp(clock.t(), CLICK_AT + GLIDE, 700, K.EASE_OUT)
	end
	local function signed_in(): boolean
		return clock.t() >= DONE_AT
	end
	local email = field(EMAIL, function(): string
		return K.typed("ana@shop.test", clock.t(), EMAIL_AT + GLIDE, 0.06)
	end)
	local password = field(PASSWORD, function(): string
		return string.rep("\u{2022}", math.clamp(math.floor((clock.t() - PASSWORD_AT - GLIDE) / 0.07), 0, 10))
	end)
	local button = ui.row {
		absolute = true,
		left = 14,
		top = BUTTON,
		w = 80,
		h = FIELD_H,
		items = "center",
		justify = "center",
		rounded = K.r(4),
		bg = "$text.primary",
		K.text(10, "$background", "Sign in"),
	}
	local sweep = ui.div {
		absolute = true,
		bottom = 0,
		h = 2,
		w = 28,
		rounded = "$radius.full",
		bg = "$accent",
		left = function(): number
			return 8 + ((clock.t() / 1.3) % 1) * 40
		end,
		opacity = held,
	}
	local tab = ui.row {
		relative = true,
		h = STRIP - 4,
		w = 84,
		px = K.sp(8),
		items = "center",
		gap = K.sp(4),
		rounded = K.r(4),
		bg = "$zeron.whats_new.wash_08",
		K.clip(10, "$text.primary", "Sign in"),
		sweep,
	}
	local pane = K.card {
		relative = true,
		w = WIDTH,
		h = PANE_H,
		shrink = 0,
		overflow = "hidden",
		ui.row { h = STRIP, px = K.sp(4), items = "center", border_sides = { 0, 0, 1, 0 }, border_color = "$zeron.divider.line", tab },
		ui.text {
			function(): string
				return if signed_in() then "Welcome back, Ana" else "Sign in to Shop"
			end,
			absolute = true,
			left = 14,
			top = STRIP + 4,
			text_size = K.raw(11),
			weight = "$font.weight.semibold",
			color = "$text.primary",
			wrap = false,
		},
		ui.show(function(): boolean
			return not signed_in()
		end, ui.div { absolute = true, left = 0, top = 0, right = 0, bottom = 0, email, password, button }),
		ui.div {
			absolute = true,
			w = 28,
			h = 28,
			rounded = "$radius.full",
			border = 2,
			border_color = "$accent",
			left = MOVES[3].x - 14,
			top = MOVES[3].y - 14,
			scale = function(): number
				return 0.4 + 1.4 * ripple()
			end,
			opacity = function(): number
				local r = ripple()
				return if r > 0 and r < 1 then 1 - r else 0
			end,
		},
		ui.svg {
			absolute = true,
			w = 18,
			h = 18,
			src = cursor,
			left = function(): number
				return pos("x")
			end,
			top = function(): number
				return pos("y")
			end,
			opacity = held,
		},
		ui.row {
			absolute = true,
			h = 18,
			px = K.sp(6),
			items = "center",
			rounded = K.r(4),
			bg = "$accent",
			shadow = "$shadow.md",
			left = function(): number
				return pos("x") + 16
			end,
			top = function(): number
				return pos("y") + 18
			end,
			opacity = function(): number
				return if step() > 0 then held() else 0
			end,
			K.text(9.5, "$accent.text", function(): string
				return LABELS[math.max(step(), 1)]
			end),
		},
		ui.row {
			absolute = true,
			left = 0,
			right = 0,
			bottom = 6,
			justify = "center",
			opacity = held,
			ui.row {
				h = 20,
				px = K.sp(10),
				items = "center",
				rounded = "$radius.full",
				bg = "$danger",
				shadow = "$shadow.md",
				K.text(10, "$zeron.destructive.text", "Stop"),
			},
		},
	}
	local chat = K.card {
		w = WIDTH,
		h = 22,
		px = K.sp(8),
		shrink = 0,
		ui.row {
			h_full = true,
			items = "center",
			gap = K.sp(6),
			ui.show(function(): boolean
				return not signed_in()
			end, K.spinner(clock, 12)),
			ui.show(signed_in, K.glyph("check", 11, "$text.secondary")),
			K.text(10.5, "$text.primary", function(): string
				return `Browser \u{b7} {step()} {if step() == 1 then "step" else "steps"}`
			end),
			K.clip(10, "$text.tertiary", function(): string
				return if signed_in() then "" else LABELS[math.max(step(), 1)]
			end),
		},
	}
	return ui.column { w = WIDTH, shrink = 0, gap = K.sp(4), pane, chat }
end

return { period = 5.2, rest = 1.6, build = build }
