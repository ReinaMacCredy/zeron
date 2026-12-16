local K = require("@app/screens/shell/whats_new_visuals/kit")

-- Pinned tabs as keys: the pointer rests on a key and its card shows the title,
-- the state and Unpin tab; then the key is pulled down past the bar, turns red
-- and reads Unpin, and let go it comes back as the first unpinned tab.
local HOVER_AT, LEAVE_AT, DRAG_AT, DROP_AT = 0.5, 1.9, 2.4, 3.4
local WIDTH, HEIGHT, BAR = 300, 100, 30
local KEY_W, KEY_H, TAB_W, TAB_H, GAP = 40, 26, 58, 18, 4
local NEW_X, RULE_X, KEY_X = 10, 28, 34
local TABS_X = KEY_X + 2 * KEY_W + 10

local function dot(ink: string): Node
	return ui.div { shrink = 0, w = 7, h = 7, rounded = "$radius.full", bg = ink }
end

local function build(clock: K.Clock): Node
	local function t(): number
		return clock.t()
	end
	local function card(): number
		return K.ramp(t(), HOVER_AT, 160, K.EASE_OUT) * (1 - K.ramp(t(), LEAVE_AT, 120, K.EASE_IN))
	end
	local function pull(): number
		return K.ramp(t(), DRAG_AT, 420, K.EASE_OUT)
	end
	local function torn(): boolean
		return t() >= DRAG_AT + 0.3 and t() < DROP_AT
	end
	local function dropped(): number
		return K.ramp(t(), DROP_AT, 260, K.EASE_OUT_QUINT)
	end

	local function key(word: string, ink: string, x: number, current: boolean, pulled: boolean?): Node
		return ui.column {
			absolute = true,
			left = x,
			top = (BAR - KEY_H) / 2,
			w = KEY_W,
			h = KEY_H,
			items = "center",
			justify = "center",
			gap = K.raw(2),
			opacity = if pulled then function(): number
				return 1 - dropped()
			end else nil,
			y = if pulled then function(): number
				return 18 * pull()
			end else nil,
			dot(ink),
			K.text(8.5, if pulled then function(): string
				return if torn() then "$zeron.tone.danger.ink" else "$text.primary"
			end else "$text.primary", if pulled then function(): string
				return if torn() then "Unpin" else word
			end else word),
			if current then ui.div { absolute = true, bottom = 0, left = (KEY_W - 20) / 2, w = 20, h = 2, rounded = "$radius.full", bg = "$text.primary" } else nil,
		}
	end

	local function tab(title: string, ink: string, slot: number, shown: (() -> number)?): Node
		return ui.row {
			absolute = true,
			top = (BAR - TAB_H) / 2,
			left = TABS_X,
			w = TAB_W,
			h = TAB_H,
			px = K.raw(5),
			gap = K.raw(4),
			items = "center",
			overflow = "hidden",
			rounded = K.raw(5),
			opacity = shown,
			x = function(): number
				return (TAB_W + GAP) * (slot + if shown then 0 else dropped())
			end,
			dot(ink),
			K.clip(9, "$text.primary", title),
		}
	end

	return K.card {
		w = WIDTH,
		h = HEIGHT,
		shrink = 0,
		relative = true,
		overflow = "hidden",
		ui.div { absolute = true, left = 4, right = 4, top = BAR, bottom = 4, rounded = K.raw(8), bg = "$background" },
		ui.column { absolute = true, left = 16, top = BAR + 14, gap = K.sp(6), K.bar(150), K.bar(110), K.bar(130) },
		ui.row { absolute = true, left = NEW_X, top = 0, h = BAR, items = "center", K.glyph("plus", 10, "$text.tertiary") },
		ui.div { absolute = true, left = RULE_X, top = (BAR - 10) / 2, w = 1, h = 10, bg = "$zeron.divider.strong" },
		key("Shop", "$accent", KEY_X, true),
		key("Login", "$warning", KEY_X + KEY_W, false, true),
		tab("Login form", "$warning", 0, dropped),
		tab("Usage page", "$text.tertiary", 0),
		tab("Docs", "$info", 1),
		ui.column(K.surface {
			absolute = true,
			left = KEY_X + KEY_W - 6,
			top = BAR + 2,
			w = 150,
			p = K.sp(6),
			gap = K.sp(4),
			bg = "$zeron.whats_new.panel",
			shadow = "$shadow.md",
			opacity = card,
			K.text(9.5, "$text.primary", "Login form fix"),
			ui.row { gap = K.raw(4), items = "center", K.spinner(clock, 9), K.text(9, "$text.secondary", "Working") },
			ui.row { gap = K.raw(4), items = "center", K.glyph("pin", 9, "$text.secondary"), K.text(9, "$text.primary", "Unpin tab") },
		}),
	}
end

return { period = 5.2, rest = 1.2, build = build }
