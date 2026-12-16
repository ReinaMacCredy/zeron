local K = require("@app/screens/shell/whats_new_visuals/kit")

local JOIN_AT, MENU_AT, PIN_AT = 1.0, 2.8, 3.6
local W, ROW, HEAD, PINNED_TOP, GROUP_TOP = 250, 18, 20, 16, 42

local function row(title: string, mark: Node, indent: number): Node
	return ui.row {
		shrink = 0,
		w_full = true,
		h = ROW,
		pl = K.raw(indent),
		pr = K.sp(6),
		gap = K.raw(5),
		items = "center",
		mark,
		K.clip(10, "$text.primary", title),
	}
end

local function build(clock: K.Clock): Node
	local function joined(): number
		return K.ramp(clock.t(), JOIN_AT, 320, K.EASE_OUT_QUINT)
	end
	local function menu(): number
		local t = clock.t()
		return K.ramp(t, MENU_AT, 140, K.EASE_OUT) * (1 - K.ramp(t, PIN_AT - 0.1, 120, K.EASE_IN))
	end
	local function pinned(): number
		return K.ramp(clock.t(), PIN_AT, 420, K.EASE_OUT_QUINT)
	end
	local function group_h(): number
		return HEAD + ROW * (2 + joined())
	end
	local header = ui.row {
		shrink = 0,
		w_full = true,
		h = HEAD,
		px = K.sp(6),
		gap = K.raw(5),
		items = "center",
		K.glyph("lucide-list-tree", 11, "$text.secondary"),
		K.text(10, "$text.primary", "Ship the shop"),
		K.text(9, "$text.tertiary", function(): string
			return if joined() > 0.5 then "3" else "2"
		end),
		ui.div { grow = 1 },
		ui.div { opacity = pinned, K.glyph("pin", 10, "$text.tertiary") },
	}
	local new_child = ui.div {
		shrink = 0,
		w_full = true,
		overflow = "hidden",
		h = function(): number
			return ROW * joined()
		end,
		opacity = joined,
		row("Write the release notes", K.spinner(clock, 11), 18),
	}
	local group = ui.column {
		absolute = true,
		left = 0,
		right = 0,
		top = 0,
		y = function(): number
			return K.lerp(GROUP_TOP, PINNED_TOP, pinned())
		end,
		ui.div { absolute = true, left = 11, top = HEAD, w = 1, bottom = ROW / 2, bg = "$zeron.divider.strong" },
		header,
		row("Search results", K.glyph("lucide-check", 11, "$zeron.whats_new.done"), 18),
		row("Fix the login form", K.spinner(clock, 11), 18),
		new_child,
	}
	local usage = ui.div {
		absolute = true,
		left = 0,
		right = 0,
		top = 0,
		y = function(): number
			return K.lerp(PINNED_TOP, PINNED_TOP + group_h() + 4, pinned())
		end,
		row("Usage page", K.glyph("lucide-check", 11, "$zeron.whats_new.done"), 6),
	}
	local menu_card = K.card {
		absolute = true,
		top = GROUP_TOP + 2,
		right = -4,
		w = 96,
		p = K.raw(3),
		gap = K.raw(1),
		shadow = "$shadow.md",
		opacity = menu,
		ui.row { h = 16, px = K.sp(6), items = "center", rounded = K.r(4), bg = "$accent", K.text(9.5, "$accent.text", "Pin group") },
		ui.row { h = 16, px = K.sp(6), items = "center", K.text(9.5, "$text.primary", "Edit group") },
		ui.row { h = 16, px = K.sp(6), items = "center", K.text(9.5, "$text.primary", "Archive all") },
	}
	return K.card {
		relative = true,
		shrink = 0,
		w = W,
		h = 148,
		p = K.sp(8),
		ui.div {
			relative = true,
			w_full = true,
			h_full = true,
			ui.row { absolute = true, left = 6, top = 0, h = 14, items = "center", K.text(9, "$text.tertiary", "Pinned") },
			usage,
			group,
			menu_card,
		},
	}
end

return { period = 6.4, rest = 2.4, build = build }
