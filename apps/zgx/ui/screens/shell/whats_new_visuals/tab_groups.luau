local K = require("@app/screens/shell/whats_new_visuals/kit")

-- A lead and the chats it delegated in one tab: the count opens the list, a row is picked, and the same tab shows it.
local OPEN_AT, HOVER_AT, PICK_AT = 0.7, 1.7, 2.5
local WIDTH, HEIGHT, BAR = 300, 158, 30
local TAB_W, TAB_H, ROW = 150, 20, 17
local LIST_X, LIST_W = 46, 168

local function build(clock: K.Clock): Node
	local function t(): number
		return clock.t()
	end
	local function list(): number
		return K.ramp(t(), OPEN_AT, 160, K.EASE_OUT) * (1 - K.ramp(t(), PICK_AT, 120, K.EASE_IN))
	end
	local function picked(): number
		return K.ramp(t(), PICK_AT, 200, K.EASE_OUT)
	end
	local function row(title: string, state: Node, lit: boolean?): Node
		return ui.row {
			relative = true,
			w_full = true,
			h = ROW,
			px = K.sp(6),
			gap = K.raw(5),
			items = "center",
			if lit then ui.div { absolute = true, left = 0, right = 0, top = 0, bottom = 0, rounded = K.r(4), bg = "$hover", opacity = function(): number
				return K.ramp(t(), HOVER_AT, 120, K.EASE_OUT)
			end } else nil,
			K.clip(9.5, "$text.primary", title),
			state,
		}
	end
	local function heading(words: string): Node
		return ui.row { h = 13, px = K.sp(6), items = "center", K.text(8.5, "$text.tertiary", words) }
	end
	local function title(words: string, shown: () -> number): Node
		return ui.row { absolute = true, left = 0, right = 0, top = 0, bottom = 0, items = "center", opacity = shown, K.clip(9.5, "$text.primary", words) }
	end
	return K.card {
		w = WIDTH,
		h = HEIGHT,
		shrink = 0,
		relative = true,
		overflow = "hidden",
		ui.div { absolute = true, left = 4, right = 4, top = BAR, bottom = 4, rounded = K.raw(8), bg = "$background" },
		ui.column { absolute = true, left = 16, top = BAR + 14, gap = K.sp(6), K.bar(150), K.bar(110), K.bar(130) },
		ui.row {
			absolute = true,
			left = 12,
			top = (BAR - TAB_H) / 2,
			w = TAB_W,
			h = TAB_H,
			px = K.raw(6),
			gap = K.raw(5),
			items = "center",
			rounded = K.raw(6),
			bg = "$background",
			ui.div { shrink = 0, w = 7, h = 7, rounded = "$radius.full", bg = "$accent" },
			ui.div {
				relative = true,
				grow = 1,
				min_w = 0,
				h_full = true,
				title("Ship the shop", function(): number
					return 1 - picked()
				end),
				title("Fix the login form", picked),
			},
			ui.row {
				shrink = 0,
				h = 15,
				px = K.raw(4),
				gap = K.raw(3),
				items = "center",
				rounded = K.r(4),
				bg = "$hover",
				K.spinner(clock, 9),
				K.text(9, "$text.primary", "12"),
				K.glyph("lucide-chevron-down", 8, "$text.secondary"),
			},
		},
		ui.row {
			absolute = true,
			left = 12 + TAB_W + 12,
			top = (BAR - TAB_H) / 2,
			w = 84,
			h = TAB_H,
			gap = K.raw(5),
			items = "center",
			ui.div { shrink = 0, w = 7, h = 7, rounded = "$radius.full", bg = "$info" },
			K.clip(9.5, "$text.secondary", "Usage page"),
		},
		ui.column(K.surface {
			absolute = true,
			left = LIST_X,
			top = BAR + 2,
			w = LIST_W,
			p = K.raw(4),
			gap = K.raw(1),
			bg = "$zeron.menu.solid",
			shadow = "$shadow.md",
			opacity = list,
			ui.row { h = 15, px = K.sp(6), gap = K.raw(4), items = "center", K.glyph("search", 9, "$text.tertiary"), K.text(9, "$text.tertiary", "Find a chat in this group") },
			row("Ship the shop", K.text(8.5, "$text.tertiary", "8m")),
			heading("Working"),
			row("Fix the login form", K.spinner(clock, 9), true),
			row("Write the release notes", K.spinner(clock, 9)),
			heading("Done 9"),
		}),
	}
end

return { period = 4.6, rest = 1.4, build = build }
