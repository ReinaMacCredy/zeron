local K = require("@app/screens/shell/whats_new_visuals/kit")

local WIDTH, HEIGHT, LIST_W, ROW_H, LIST_TOP = 330, 146, 112, 18, 14
local FADE_IN, FADE_OUT, GLIDE = 180, 120, 200
local SHARED = " \u{b7} also used by other Claude sessions in this folder or repository, including the terminal"

local NOTES = {
	{ at = -1, title = "Prices are stored in cents", file = "prices-in-cents.md", saved = "Saved 1 minute ago", body = "Prices are integers in cents. Convert only at the edge of the UI." },
	{ at = 1.5, title = "Tests use the fake payment server", file = "fake-payments.md", saved = "Saved 2 hours ago", body = "make test needs the fake payment server. make dev starts it on port 4010." },
	{ at = 3.3, title = "Do not edit files under dist/", file = "dist-is-built.md", saved = "Saved yesterday", body = "dist/ is built by make build. Change the sources instead." },
}

local function button(label: string): Node
	return ui.row { shrink = 0, h = 16, px = K.sp(6), items = "center", rounded = K.r(4), bg = "$zeron.whats_new.wash_10", K.text(9, "$text.primary", label) }
end

local function detail(clock: K.Clock, i: number): Node
	local n = NOTES[i]
	local after = NOTES[i + 1]
	return ui.column {
		absolute = true,
		left = 0,
		right = 0,
		top = 0,
		bottom = 0,
		gap = K.sp(4),
		opacity = function(): number
			local t = clock.t()
			local gone = if after then K.ramp(t, after.at, FADE_OUT, K.EASE_IN) else 0
			return K.ramp(t, n.at, FADE_IN, K.EASE_OUT) * (1 - gone)
		end,
		ui.text { n.title, text_size = K.raw(10.5), weight = "$font.weight.semibold", color = "$text.primary", truncate = true, min_w = 0 },
		ui.text { `~/.claude/projects/-shop/memory/{n.file}`, text_size = K.raw(8), font = "$font.mono", color = "$text.secondary", truncate = true, min_w = 0 },
		K.clip(8.5, "$text.secondary", n.saved .. SHARED),
		ui.row { shrink = 0, gap = K.sp(4), button("Edit"), button("Delete") },
		ui.column {
			grow = 1,
			min_h = 0,
			p = K.sp(6),
			rounded = K.r(6),
			border = 1,
			border_color = "$border",
			bg = "$zeron.whats_new.raised",
			ui.text { n.body, wrap = true, text_size = K.raw(9.5), color = "$text.primary" },
		},
	}
end

local function build(clock: K.Clock): Node
	local function picked(): number
		local t = clock.t()
		local from, to, at = 1, 1, -1
		for i, n in NOTES do
			if t >= n.at then
				from, to, at = to, i, n.at
			end
		end
		return K.lerp(from, to, K.ramp(t, at, GLIDE, K.EASE_OUT_QUINT))
	end
	local rows: { [any]: any } = {
		absolute = true,
		left = 0,
		right = 0,
		top = LIST_TOP,
		ui.div {
			absolute = true,
			left = 0,
			right = 0,
			h = ROW_H,
			rounded = K.r(4),
			bg = "$zeron.whats_new.wash_08",
			top = function(): number
				return (picked() - 1) * ROW_H
			end,
		},
	}
	for i, n in NOTES do
		table.insert(rows, ui.row {
			absolute = true,
			left = 0,
			right = 0,
			top = (i - 1) * ROW_H,
			h = ROW_H,
			px = K.sp(6),
			items = "center",
			K.clip(9.5, "$text.primary", n.title),
		})
	end
	local panes: { [any]: any } = { relative = true, grow = 1, min_w = 0, h_full = true, pl = K.sp(10) }
	for i in NOTES do
		table.insert(panes, detail(clock, i))
	end
	return K.card {
		w = WIDTH,
		h = HEIGHT,
		shrink = 0,
		p = K.sp(8),
		gap = K.sp(6),
		ui.row {
			shrink = 0,
			h = 16,
			items = "center",
			ui.text { "Memory", grow = 1, text_size = K.raw(11.5), weight = "$font.weight.semibold", color = "$text.primary", wrap = false },
			K.glyph("close", 9, "$text.tertiary"),
		},
		ui.row {
			grow = 1,
			min_h = 0,
			w_full = true,
			ui.column {
				relative = true,
				shrink = 0,
				w = LIST_W,
				h_full = true,
				pr = K.sp(6),
				border_sides = { 0, 1, 0, 0 },
				border_color = "$border",
				ui.text { "Saved by Claude", px = K.sp(6), text_size = K.raw(8.5), color = "$text.secondary", wrap = false },
				ui.div(rows),
			},
			ui.div(panes),
		},
	}
end

return { period = 5.2, rest = 2.6, build = build }
