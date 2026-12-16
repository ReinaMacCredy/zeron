local K = require("@app/screens/shell/whats_new_visuals/kit")

-- Compare: the prompt goes to three agents, the card under it follows each
-- column from Working to Done, the pointer rests on one's Keep, and the card
-- folds to the answer kept.
local SENT_AT, DONE = 0.3, { 1.9, 2.6, 3.2 }
local HOVER_AT, KEEP_AT = 3.9, 4.5
local WIDTH, COL_W = 340, 102

local AGENTS = {
	{ name = "Claude Code", model = "Opus", files = "+3 files" },
	{ name = "Codex", model = "GPT", files = "+2 files" },
	{ name = "Cursor", model = "Auto", files = "+4 files" },
}

local function build(clock: K.Clock): Node
	local function t(): number
		return clock.t()
	end
	local function sent(): number
		return K.ramp(t(), SENT_AT, 240, K.EASE_OUT_QUINT)
	end
	local function kept(): number
		return K.ramp(t(), KEEP_AT, 260, K.EASE_OUT_QUINT)
	end

	local function column(ix: number): Node
		local a = AGENTS[ix]
		local function done(): number
			return K.ramp(t(), DONE[ix], 180, K.EASE_OUT)
		end
		local keep_wash = if ix == 2
			then function(): number
				return K.ramp(t(), HOVER_AT, 140, K.EASE_OUT)
			end
			else function(): number
				return 0
			end
		return ui.column(K.surface {
			w = COL_W,
			h = 78,
			shrink = 0,
			p = K.sp(6),
			gap = K.sp(4),
			bg = "$zeron.whats_new.panel",
			ui.row { gap = K.raw(4), items = "center", K.clip(9.5, "$text.primary", a.name), K.text(8.5, "$text.tertiary", a.model) },
			ui.overlay {
				shrink = 0,
				h = 12,
				ui.row {
					opacity = function(): number
						return 1 - done()
					end,
					items = "center",
					gap = K.raw(4),
					K.spinner(clock, 9),
					K.text(8.5, "$text.secondary", "Working"),
				},
				ui.row {
					opacity = done,
					items = "center",
					gap = K.raw(4),
					K.glyph("lucide-check", 9, "$zeron.whats_new.done"),
					K.text(8.5, "$text.secondary", "Done"),
				},
			},
			ui.column {
				gap = K.raw(3),
				opacity = function(): number
					return 0.35 + 0.65 * done()
				end,
				K.bar(COL_W - 24),
				K.bar(COL_W - 44),
			},
			ui.row {
				items = "center",
				gap = K.raw(4),
				opacity = done,
				K.text(8.5, "$text.tertiary", a.files),
				ui.div { grow = 1 },
				ui.row {
					relative = true,
					shrink = 0,
					h = 14,
					px = K.sp(4),
					items = "center",
					rounded = K.r(4),
					ui.div { absolute = true, left = 0, right = 0, top = 0, bottom = 0, rounded = K.r(4), bg = "$zeron.whats_new.wash_10", opacity = keep_wash },
					K.text(8.5, "$text.primary", "Keep"),
				},
			},
		})
	end

	return ui.column {
		w = WIDTH,
		shrink = 0,
		gap = K.sp(8),
		ui.row {
			w_full = true,
			justify = "end",
			ui.row {
				shrink = 0,
				h = 22,
				px = K.sp(8),
				items = "center",
				rounded = K.raw(10),
				bg = "$zeron.whats_new.wash_08",
				K.text(11, "$text.primary", "Add a dark mode to the shop"),
			},
		},
		ui.overlay {
			w = WIDTH,
			h = 112,
			shrink = 0,
			ui.column(K.surface {
				w = WIDTH,
				shrink = 0,
				p = K.sp(8),
				gap = K.sp(6),
				opacity = function(): number
					return sent() * (1 - kept())
				end,
				y = function(): number
					return (1 - sent()) * 6
				end,
				ui.row {
					gap = K.raw(4),
					items = "center",
					K.text(10, "$text.primary", "Compare"),
					K.text(10, "$text.tertiary", function(): string
						return if t() < DONE[3] then "\u{b7} 3 working" else "\u{b7} Done \u{b7} keep one"
					end),
				},
				ui.row { gap = K.sp(6), column(1), column(2), column(3) },
			}),
			ui.row(K.surface {
				w = WIDTH,
				h = 30,
				shrink = 0,
				px = K.sp(8),
				items = "center",
				gap = K.sp(6),
				opacity = kept,
				K.glyph("lucide-check", 11, "$zeron.whats_new.done"),
				K.text(10, "$text.primary", "Kept Codex's answer"),
				K.text(9.5, "$text.tertiary", "\u{b7} 2 not kept"),
				ui.div { grow = 1 },
				K.text(9.5, "$text.secondary", "Open"),
				K.text(9.5, "$text.secondary", "Undo"),
			}),
		},
	}
end

return { period = 6.6, rest = 3.6, build = build }
