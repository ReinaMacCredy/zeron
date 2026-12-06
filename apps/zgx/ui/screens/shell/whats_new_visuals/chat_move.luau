local K = require("@app/screens/shell/whats_new_visuals/kit")

local CARD_W, CARD_H, GAP = 150, 96, 30
local PICK_AT, SEND_AT, LAND_AT = 1.0, 2.2, 3.0

local function device(icon: string, name: string, rows: { Node }): Node
	local body: { [any]: any } = { relative = true, grow = 1, min_h = 0, w_full = true }
	for _, row in rows do
		table.insert(body, row)
	end
	return K.card {
		w = CARD_W,
		h = CARD_H,
		shrink = 0,
		p = K.sp(8),
		gap = K.sp(6),
		ui.row { shrink = 0, h = 14, items = "center", gap = K.raw(5), K.glyph(icon :: any, 11, "$text.secondary"), K.text(10.5, "$text.secondary", name) },
		ui.div(body),
	}
end

local function chat(title: string, state: Node, under: Node, opacity: () -> number): Node
	return ui.column {
		absolute = true,
		left = 0,
		right = 0,
		top = 0,
		gap = K.sp(4),
		opacity = opacity,
		ui.row { h = 22, px = K.sp(6), items = "center", gap = K.raw(5), rounded = K.raw(6), bg = "$zeron.whats_new.wash_06", state, K.clip(10.5, "$text.primary", title) },
		ui.row { px = K.sp(6), items = "center", gap = K.raw(4), under },
	}
end

local function build(clock: K.Clock): Node
	local function landed(): number
		return K.ramp(clock.t(), LAND_AT, 240, K.EASE_OUT)
	end
	local function sent(): number
		return K.ramp(clock.t(), SEND_AT, 700, K.EASE_IN_OUT)
	end
	local here = chat(
		"Ship the shop",
		K.glyph("lucide-check", 11, "$zeron.whats_new.done"),
		ui.row {
			items = "center",
			gap = K.raw(4),
			K.glyph("git-branch", 10, "$text.tertiary"),
			K.mono(9.5, "$text.tertiary", "shop-search"),
			K.mono(9.5, "$text.secondary", "+3"),
		},
		function(): number
			return 1 - 0.45 * landed()
		end
	)
	local pick = ui.row {
		absolute = true,
		left = 0,
		right = 0,
		bottom = 0,
		h = 18,
		px = K.sp(6),
		items = "center",
		rounded = K.r(4),
		bg = "$zeron.whats_new.wash_10",
		opacity = function(): number
			return K.ramp(clock.t(), PICK_AT, 200, K.EASE_OUT) * (1 - landed())
		end,
		K.clip(9.5, "$text.primary", "Continue on devbox"),
	}
	local note = ui.row {
		absolute = true,
		left = 0,
		right = 0,
		bottom = 0,
		h = 18,
		px = K.sp(6),
		items = "center",
		opacity = landed,
		K.clip(9.5, "$text.secondary", "Continued on devbox"),
	}
	local there = chat(
		"Ship the shop (cont.)",
		K.spinner(clock, 11),
		ui.row {
			items = "center",
			gap = K.raw(4),
			K.glyph("worktree", 10, "$text.tertiary"),
			K.mono(9.5, "$text.tertiary", "shop-search"),
			K.mono(9.5, "$text.secondary", "+3"),
		},
		landed
	)
	local packet = ui.row {
		absolute = true,
		top = CARD_H / 2 - 9,
		h = 18,
		px = K.sp(6),
		items = "center",
		gap = K.raw(4),
		rounded = "$radius.full",
		border = 1,
		border_color = "$border",
		bg = "$zeron.whats_new.raised",
		left = function(): number
			return K.lerp(CARD_W - 54, CARD_W + GAP - 6, sent())
		end,
		opacity = function(): number
			return K.ramp(clock.t(), SEND_AT, 120, K.EASE_OUT) * (1 - landed())
		end,
		K.glyph("git-branch", 10, "$text.primary"),
		K.mono(9.5, "$text.primary", "+3"),
	}
	return ui.row {
		relative = true,
		shrink = 0,
		gap = K.raw(GAP),
		device("laptop", "MacBook Pro", { here, pick, note }),
		device("monitor", "devbox", { there }),
		packet,
	}
end

return { period = 6.4, rest = 3.6, build = build }
