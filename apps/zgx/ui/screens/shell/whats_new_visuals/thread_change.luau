local K = require("@app/screens/shell/whats_new_visuals/kit")

-- A lead's Threads: a working one's menu opens, Take it over is picked, and the row goes down to Your threads.
local OPEN_AT, HOVER_AT, PICK_AT, MOVE_AT = 0.7, 1.5, 2.3, 2.45
local W, H, ROW, HEAD, WHY = 300, 166, 21, 16, 12
local MENU_W = 132

local function build(clock: K.Clock): Node
	local function t(): number
		return clock.t()
	end
	local function menu(): number
		return K.ramp(t(), OPEN_AT, 160, K.EASE_OUT) * (1 - K.ramp(t(), PICK_AT, 120, K.EASE_IN))
	end
	local function mine(): number
		return K.ramp(t(), MOVE_AT, 320, K.EASE_OUT_QUINT)
	end
	local function heading(words: string): Node
		return ui.row { h = HEAD, shrink = 0, items = "center", K.text(9, "$text.tertiary", words) }
	end
	local function row(title: string): Node
		return ui.row {
			w_full = true,
			h = ROW,
			shrink = 0,
			gap = K.raw(7),
			items = "center",
			K.spinner(clock, 11),
			K.clip(10.5, "$text.primary", title),
		}
	end
	local function moving(shown: () -> number, why: string?): Node
		return ui.column {
			shrink = 0,
			w_full = true,
			overflow = "hidden",
			h = function(): number
				return (ROW + if why then WHY else 0) * shown()
			end,
			opacity = shown,
			row("Fix the login form"),
			if why then ui.row { h = WHY, shrink = 0, pl = K.raw(18), items = "center", K.clip(9, "$text.secondary", why) } else nil,
		}
	end
	local function choice(icon: any, words: string, lit: boolean?): Node
		return ui.row {
			relative = true,
			w_full = true,
			h = 18,
			px = K.sp(6),
			gap = K.raw(6),
			items = "center",
			if lit then ui.div { absolute = true, left = 0, right = 0, top = 0, bottom = 0, rounded = K.r(4), bg = "$hover", opacity = function(): number
				return K.ramp(t(), HOVER_AT, 120, K.EASE_OUT)
			end } else nil,
			K.glyph(icon, 10, "$text.secondary"),
			K.clip(9.5, "$text.primary", words),
		}
	end
	return K.card {
		w = W,
		h = H,
		shrink = 0,
		relative = true,
		px = K.sp(14),
		py = K.sp(10),
		heading("Working"),
		moving(function(): number
			return 1 - mine()
		end),
		row("Write the release notes"),
		ui.div { shrink = 0, h = 8 },
		heading("Your threads"),
		moving(mine, "Taken over from the lead"),
		row("Why two retries?"),
		ui.column(K.surface {
			absolute = true,
			left = W - MENU_W - 14,
			top = 10 + HEAD + ROW - 2,
			w = MENU_W,
			p = K.raw(4),
			gap = K.raw(1),
			bg = "$zeron.menu.solid",
			shadow = "$shadow.md",
			opacity = menu,
			choice("chat-round-line", "Open thread"),
			choice("user-rounded", "Take it over", true),
			choice("stop", "Stop"),
		}),
	}
end

return { period = 4.8, rest = 3.8, build = build }
