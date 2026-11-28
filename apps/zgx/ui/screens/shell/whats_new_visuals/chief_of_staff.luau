local K = require("@app/screens/shell/whats_new_visuals/kit")

local ASK, TAKE_AT, OPEN_AT, MINE_AT, MENU_AT, PICK_AT, BACK_AT = "Take over my threads", 1.3, 3.2, 3.7, 5.6, 6.2, 6.5
local MINE = "Use the blue one"
local WIDTH, HEIGHT, BAR, PAD = 300, 96, 24, 6
local LEAD_W, TAB_W, TILE_W, TAB_H, GAP = 62, 50, 18, 16, 3
local TOP = (BAR - TAB_H) / 2
local WASH = "$zeron.whats_new.wash_10"
local lerp = K.lerp

local THREADS: { { string } } = {
	{ "Shop", "$accent" },
	{ "Login", "$warning" },
	{ "Usage", "$text.tertiary" },
	{ "Docs", "$accent" },
}

local function build(clock: K.Clock): Node
	local function held(): number
		local t = clock.t()
		return K.ramp(t, TAKE_AT, 420, K.EASE_OUT_QUINT) * (1 - K.ramp(t, BACK_AT, 360, K.EASE_OUT_QUINT))
	end
	local function opened(): number
		local t = clock.t()
		return K.ramp(t, OPEN_AT, 320, K.EASE_OUT_QUINT) * (1 - K.ramp(t, BACK_AT, 360, K.EASE_OUT_QUINT))
	end
	local function folded(i: number): number
		return if i == #THREADS then held() * (1 - opened()) else held()
	end
	local function width(i: number): number
		return lerp(TAB_W, TILE_W, folded(i))
	end
	local function left(i: number): number
		local x = LEAD_W + GAP
		for j = 1, i - 1 do
			x += width(j) + lerp(GAP, 0, math.min(folded(j), folded(j + 1)))
		end
		return x
	end
	local function tab(i: number): Node
		local title, ink = THREADS[i][1], THREADS[i][2]
		return ui.row {
			absolute = true,
			top = TOP,
			left = 0,
			x = function(): number
				return left(i)
			end,
			w = function(): number
				return width(i)
			end,
			h = TAB_H,
			px = K.raw(5.5),
			items = "center",
			overflow = "hidden",
			rounded = K.raw(5),
			if i == #THREADS then ui.div { absolute = true, left = 0, right = 0, top = 0, bottom = 0, rounded = K.raw(5), bg = WASH, opacity = opened } else nil,
			ui.div { shrink = 0, w = 7, h = 7, rounded = "$radius.full", bg = ink },
			ui.row {
				absolute = true,
				left = 17,
				top = 0,
				bottom = 0,
				items = "center",
				opacity = function(): number
					return 1 - folded(i)
				end,
				K.text(9.5, "$text.primary", title),
			},
		}
	end
	local function count(): string
		return if clock.t() >= MINE_AT and clock.t() < BACK_AT then "3" else "4"
	end
	local function draft(): string
		local t = clock.t()
		if t < TAKE_AT + 0.2 then
			return K.typed(ASK, t, 0.3, 0.04)
		elseif t >= MINE_AT and t < BACK_AT then
			return K.typed(MINE, t, MINE_AT, 0.05)
		end
		return ""
	end
	local function menu(): number
		local t = clock.t()
		return K.ramp(t, MENU_AT, 140, K.EASE_OUT) * (1 - K.ramp(t, BACK_AT - 0.1, 120, K.EASE_IN))
	end
	local function picked(): number
		return K.ramp(clock.t(), PICK_AT, 120, K.EASE_OUT)
	end
	local strip = {
		absolute = true,
		left = PAD,
		right = PAD,
		top = 0,
		h = BAR,
		ui.row {
			absolute = true,
			top = TOP,
			left = 0,
			w = LEAD_W,
			h = TAB_H,
			px = K.raw(5.5),
			gap = K.raw(4),
			items = "center",
			rounded = K.raw(5),
			ui.div {
				absolute = true,
				left = 0,
				right = 0,
				top = 0,
				bottom = 0,
				rounded = K.raw(5),
				bg = WASH,
				opacity = function(): number
					return 1 - opened()
				end,
			},
			K.glyph("zeron-logo", 9, "$text.primary"),
			K.text(9.5, "$text.primary", "Staff"),
		},
		ui.div {
			absolute = true,
			top = TOP,
			left = 0,
			x = function(): number
				return left(1)
			end,
			w = function(): number
				local last = #THREADS
				local mine = opened()
				local all = left(last) + width(last)
				local kept = left(last - 1) + width(last - 1)
				return lerp(all, kept, mine) - left(1)
			end,
			h = TAB_H,
			rounded = K.raw(5),
			border = 1,
			border_color = "$border.strong",
			opacity = held,
		},
	}
	for i in THREADS do
		table.insert(strip, tab(i))
	end
	table.insert(
		strip,
		ui.row {
			absolute = true,
			top = TOP,
			right = 0,
			h = TAB_H,
			px = K.raw(5),
			gap = K.raw(3),
			items = "center",
			opacity = held,
			K.glyph("zeron-logo", 9, "$text.secondary"),
			K.mono(9.5, "$text.secondary", count),
		}
	)
	return K.card {
		w = WIDTH,
		h = HEIGHT,
		shrink = 0,
		relative = true,
		overflow = "hidden",
		ui.div(strip),
		ui.column { absolute = true, left = PAD + 8, top = BAR + 8, gap = K.sp(6), K.bar(132), K.bar(96) },
		ui.row(K.surface {
			absolute = true,
			left = PAD,
			right = PAD,
			bottom = PAD,
			h = 24,
			px = K.sp(8),
			items = "center",
			bg = "$background",
			ui.show(function(): boolean
				return draft() == ""
			end, K.text(10, "$text.tertiary", "Message")),
			K.text(10, "$text.primary", draft),
		}),
		ui.row(K.surface {
			absolute = true,
			right = PAD,
			top = BAR - 2,
			h = 20,
			px = K.sp(6),
			gap = K.sp(4),
			items = "center",
			bg = "$zeron.whats_new.panel",
			shadow = "$shadow.md",
			opacity = menu,
			ui.div { absolute = true, left = 0, right = 0, top = 0, bottom = 0, rounded = K.raw(10), bg = WASH, opacity = picked },
			K.text(9.5, "$text.primary", "Hand back"),
		}),
	}
end

return { period = 8.0, rest = 2.6, build = build }
