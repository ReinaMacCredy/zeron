local K = require("@app/screens/shell/whats_new_visuals/kit")

local DRAWER_AT, PICK_AT, CLOSE_AT, TAB_AT = 0.6, 1.8, 2.3, 3.6
local PHONE_W, PHONE_H, DRAWER_W = 112, 164, 84
local TAB_X = { 18, 46, 74 }

local function session(title: string, mark: Node, lit: () -> number): Node
	return ui.row {
		relative = true,
		shrink = 0,
		w_full = true,
		h = 16,
		px = K.sp(4),
		gap = K.raw(4),
		items = "center",
		ui.div { absolute = true, left = 0, right = 0, top = 0, bottom = 0, rounded = K.r(4), bg = "$zeron.whats_new.wash_10", opacity = lit },
		mark,
		K.clip(8.5, "$text.primary", title),
	}
end

local function build(clock: K.Clock): Node
	local function drawer(): number
		local t = clock.t()
		return K.ramp(t, DRAWER_AT, 320, K.EASE_OUT_QUINT) * (1 - K.ramp(t, CLOSE_AT, 260, K.EASE_IN_OUT))
	end
	local function picked(): number
		return K.ramp(clock.t(), PICK_AT, 120, K.EASE_OUT)
	end
	local function lens(): number
		return K.ramp(clock.t(), TAB_AT, 420, K.EASE_SNAP)
	end
	local function none(): number
		return 0
	end
	local home = ui.column {
		absolute = true,
		left = 8,
		right = 8,
		top = 10,
		gap = K.sp(6),
		ui.row { shrink = 0, h = 14, items = "center", gap = K.sp(6), K.glyph("chat-round-line", 10, "$text.secondary"), ui.div { grow = 1 } },
		ui.text { "New session", text_size = K.raw(11), weight = "$font.weight.semibold", color = "$text.primary", wrap = false, pt = K.sp(10) },
		K.bar(70),
		K.bar(50),
	}
	local composer = ui.row {
		absolute = true,
		left = 8,
		right = 8,
		bottom = 30,
		h = 22,
		px = K.sp(6),
		gap = K.raw(4),
		items = "center",
		rounded = "$radius.full",
		border = 1,
		border_color = "$border",
		bg = "$zeron.whats_new.raised",
		K.glyph("plus", 9, "$text.secondary"),
		K.clip(8.5, "$text.tertiary", "Ask anything"),
		ui.row { shrink = 0, w = 14, h = 14, rounded = "$radius.full", bg = "$accent", items = "center", justify = "center", K.glyph("arrow-up", 8, "$accent.text") },
	}
	local tabs = ui.div {
		absolute = true,
		left = 8,
		right = 8,
		bottom = 6,
		h = 20,
		ui.div {
			absolute = true,
			top = 1,
			w = 22,
			h = 18,
			rounded = "$radius.full",
			bg = "$zeron.whats_new.wash_10",
			border = 1,
			border_color = "$border",
			left = function(): number
				return K.lerp(TAB_X[1], TAB_X[2], lens()) - 11 - 8
			end,
		},
		ui.row { absolute = true, left = TAB_X[1] - 6 - 8, top = 4, K.glyph("home", 12, "$text.primary") },
		ui.row { absolute = true, left = TAB_X[2] - 6 - 8, top = 4, K.glyph("bot", 12, "$text.primary") },
		ui.row { absolute = true, left = TAB_X[3] - 6 - 8, top = 4, K.glyph("settings", 12, "$text.secondary") },
	}
	local scrim = ui.div {
		absolute = true,
		left = 0,
		right = 0,
		top = 0,
		bottom = 0,
		bg = "$zeron.whats_new.wash_10",
		opacity = drawer,
	}
	local sheet = ui.column {
		absolute = true,
		top = 0,
		bottom = 0,
		left = 0,
		w = DRAWER_W,
		pt = K.sp(10),
		px = K.sp(4),
		gap = K.raw(2),
		bg = "$zeron.whats_new.panel",
		border = 1,
		border_color = "$border",
		x = function(): number
			return -DRAWER_W * (1 - drawer())
		end,
		ui.row { shrink = 0, h = 14, px = K.sp(4), items = "center", K.text(8.5, "$text.tertiary", "Search") },
		session("Ship the shop", K.spinner(clock, 9), picked),
		session("Fix the login form", K.glyph("lucide-check", 9, "$zeron.whats_new.done"), none),
		session("Usage page", K.glyph("lucide-check", 9, "$zeron.whats_new.done"), none),
		session("Release notes", K.glyph("lucide-check", 9, "$zeron.whats_new.done"), none),
	}
	return ui.div {
		relative = true,
		shrink = 0,
		w = PHONE_W,
		h = PHONE_H,
		overflow = "hidden",
		rounded = K.raw(18),
		border = 1,
		border_color = "$border.strong",
		bg = "$zeron.whats_new.block",
		home,
		composer,
		tabs,
		scrim,
		sheet,
	}
end

return { period = 6.0, rest = 1.0, build = build }
