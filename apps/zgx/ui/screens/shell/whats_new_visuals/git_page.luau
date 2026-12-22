local K = require("@app/screens/shell/whats_new_visuals/kit")

-- The Git page: a branch's menu merges it into main, which asks first, and the
-- merge takes its place at the top of the graph.
local MENU_AT, LIT_AT, ASK_AT, PRESS_AT, MERGE_AT = 0.7, 1.4, 2.0, 3.1, 3.4
local WIDTH, HEAD, ROW, TEXT_L = 340, 28, 22, 42
local R = 3.2
local MAIN, BRANCH = "$zeron.whats_new.done", "$accent"

type Commit = { lane: number, subject: string, chip: string?, date: string }
local COMMITS: { Commit } = {
	{ lane = 0, subject = "Checkout keeps the coupon", chip = "main", date = "11:20" },
	{ lane = 1, subject = "An expired card says when", chip = "gift-cards", date = "10:47" },
	{ lane = 1, subject = "Gift cards apply at checkout", date = "10:05" },
	{ lane = 0, subject = "Search finds the old name", date = "09:31" },
}

local function lx(lane: number): number
	return 14 + lane * 12
end

local function build(clock: K.Clock): Node
	local function t(): number
		return clock.t()
	end
	local function merged(): number
		return K.ramp(t(), MERGE_AT, 320, K.EASE_OUT_QUINT)
	end
	local function shown(from: number, to: number): () -> number
		return function(): number
			return K.ramp(t(), from, 160, K.EASE_OUT) * (1 - K.ramp(t(), to, 120, K.EASE_OUT))
		end
	end

	local function chip(name: string, color: string, opacity: (() -> number)?): Node
		return ui.row {
			shrink = 0,
			h = 14,
			px = K.sp(4),
			gap = K.raw(3),
			items = "center",
			rounded = K.r(4),
			bg = "$zeron.whats_new.wash_08",
			opacity = opacity,
			K.glyph("git-branch", 8, color),
			K.text(8.5, color, name),
		}
	end
	local function row(c: Commit, y: () -> number, opacity: (() -> number)?, chip_opacity: (() -> number)?): Node
		return ui.row {
			absolute = true,
			left = TEXT_L,
			right = 10,
			top = 0,
			h = ROW,
			y = y,
			opacity = opacity,
			items = "center",
			gap = K.sp(6),
			K.clip(10, if c.lane == 0 and c.date == "" then "$text.secondary" else "$text.primary", c.subject),
			if c.chip then chip(c.chip, if c.lane == 0 then MAIN else BRANCH, chip_opacity) else nil,
			K.text(9, "$text.tertiary", c.date),
		}
	end

	local rows: { Node } = {}
	for i, c in COMMITS do
		table.insert(rows, row(c, function(): number
			return (i - 1 + merged()) * ROW
		end, nil, if i == 1
			then function(): number
				return 1 - merged()
			end
			else nil))
	end
	table.insert(rows, row({ lane = 0, subject = "Merge gift-cards into main", chip = "main", date = "now" }, function(): number
		return (merged() - 1) * ROW
	end, merged))

	local graph = ui.canvas {
		absolute = true,
		left = 0,
		top = 0,
		w = TEXT_L,
		h = ROW * 5,
		draw = function(c)
			local p = merged()
			local function cy(i: number): number
				return (i - 1 + p) * ROW + ROW / 2
			end
			local a, b = lx(0), lx(1)
			c:stroke(ui.path():move(b, cy(2)):line(b, cy(3)):cubic(b, cy(3) + 14, a, cy(4) - 14, a, cy(4)), BRANCH, 1.4, { cap = "round" })
			c:stroke(ui.path():move(a, cy(1)):line(a, cy(4)), MAIN, 1.4, { cap = "round" })
			if p > 0 then
				local drawn = K.ramp(t(), MERGE_AT + 0.15, 320, K.EASE_OUT)
				c:stroke(ui.path():move(a, cy(1)):line(a, cy(0)), MAIN, 1.4, { cap = "round", draw = p })
				c:stroke(ui.path():move(b, cy(2)):line(b, cy(1)):cubic(b, cy(1) - 12, a, cy(0) + 12, a, cy(0)), BRANCH, 1.4, { cap = "round", draw = drawn })
				c:circle(a, cy(0), R * p, MAIN)
			end
			for i, commit in COMMITS do
				c:circle(lx(commit.lane), cy(i), R, if commit.lane == 0 then MAIN else BRANCH)
			end
		end,
	}

	local function item(icon: any, words: string, lit: boolean?): Node
		return ui.row {
			relative = true,
			w_full = true,
			h = 18,
			px = K.sp(6),
			gap = K.raw(5),
			items = "center",
			if lit
				then ui.div {
					absolute = true,
					left = 0,
					right = 0,
					top = 0,
					bottom = 0,
					rounded = K.r(4),
					bg = "$zeron.whats_new.wash_10",
					opacity = function(): number
						return K.ramp(t(), LIT_AT, 140, K.EASE_OUT)
					end,
				}
				else nil,
			K.glyph(icon, 9, "$text.secondary"),
			K.text(9.5, "$text.primary", words),
		}
	end
	local asked = shown(ASK_AT, MERGE_AT)
	-- (The dialog is glass, so what floats in it is too: the list steps back under the question.)
	local function behind(): number
		return 1 - 0.8 * asked()
	end

	return ui.div {
		relative = true,
		w = WIDTH,
		h = HEAD + ROW * 5 + 6,
		shrink = 0,
		ui.column(K.surface {
			w = WIDTH,
			h = HEAD + ROW * 5 + 6,
			overflow = "hidden",
			ui.row {
				h = HEAD,
				shrink = 0,
				px = K.sp(10),
				gap = K.sp(6),
				items = "center",
				K.text(10, "$text.primary", "Graph"),
				K.glyph("git-branch", 9, "$text.tertiary"),
				K.text(9.5, "$text.tertiary", "Every branch"),
			},
			ui.div { relative = true, w_full = true, h = ROW * 5, shrink = 0, overflow = "hidden", opacity = behind, graph, table.unpack(rows) },
		}),
		ui.column(K.surface {
			absolute = true,
			left = 182,
			top = HEAD + ROW * 2,
			w = 132,
			p = K.sp(4),
			bg = "$zeron.whats_new.panel",
			shadow = "$shadow.md",
			opacity = shown(MENU_AT, ASK_AT),
			item("check", "Switch to gift-cards"),
			item("git-merge", "Merge into main\u{2026}", true),
			item("trash-bin-minimalistic", "Delete branch\u{2026}"),
		}),
		ui.column(K.surface {
			absolute = true,
			left = 70,
			top = HEAD + 14,
			w = 200,
			p = K.sp(10),
			gap = K.sp(6),
			bg = "$zeron.whats_new.panel",
			shadow = "$shadow.md",
			opacity = asked,
			scale = function(): number
				return 0.97 + 0.03 * K.ramp(t(), ASK_AT, 160, K.EASE_OUT)
			end,
			K.text(10.5, "$text.primary", "Merge gift-cards into main?"),
			K.text(9, "$text.tertiary", "If files conflict, the merge is undone."),
			ui.row {
				w_full = true,
				justify = "end",
				items = "center",
				gap = K.sp(8),
				K.text(9.5, "$text.secondary", "Cancel"),
				ui.row {
					h = 18,
					px = K.sp(8),
					items = "center",
					rounded = K.r(6),
					bg = "$accent",
					scale = function(): number
						return 1 - 0.05 * K.ramp(t(), PRESS_AT, 90, K.EASE_OUT) * (1 - K.ramp(t(), PRESS_AT + 0.12, 90, K.EASE_OUT))
					end,
					K.text(9.5, "$accent.text", "Merge"),
				},
			},
		}),
	}
end

return { period = 6, rest = 4.6, build = build }
