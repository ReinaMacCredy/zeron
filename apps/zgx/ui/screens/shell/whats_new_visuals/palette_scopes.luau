local K = require("@app/screens/shell/whats_new_visuals/kit")

-- Cmd K: Tab moves along the scopes; the chosen chip's wash crossfades to the
-- next, and the field's placeholder blurs up and out as the next one blurs in
-- from below.
local SCOPES = { "All", "Sessions", "Commands", "Files", "Settings" }
local HINTS = {
	"Search sessions, commands and files…",
	"Search sessions…",
	"Search commands…",
	"Search files…",
	"Search settings…",
}
local CHIP_W = { 30, 54, 62, 36, 54 }
local STEP, FIRST = 0.9, 0.6
local WIDTH = 330

local function build(clock: K.Clock): Node
	local function at(ix: number): number
		return FIRST + (ix - 2) * STEP
	end
	-- How far scope ix is chosen, 0 to 1: in as it is reached, out as the next is.
	local function chosen(ix: number, ms_in: number, ms_out: number): number
		local t = clock.t()
		local come = if ix == 1 then 1 else K.ramp(t, at(ix), ms_in, K.EASE_OUT)
		local go = if ix == #SCOPES then 0 else K.ramp(t, at(ix + 1), ms_out, K.EASE_OUT)
		return math.clamp(come - go, 0, 1)
	end
	local function hint_in(ix: number): number
		return if ix == 1 then 1 else K.ramp(clock.t(), at(ix), 180, K.EASE_OUT_QUINT)
	end
	local function hint_out(ix: number): number
		return if ix == #SCOPES then 0 else K.ramp(clock.t(), at(ix + 1), 120, K.EASE_OUT)
	end

	local hints: { Node } = {}
	for ix, copy in HINTS do
		table.insert(
			hints,
			ui.text {
				copy,
				absolute = true,
				left = 0,
				top = 0,
				text_size = K.raw(12),
				color = "$text.tertiary",
				wrap = false,
				opacity = function(): number
					return math.clamp(hint_in(ix) - hint_out(ix), 0, 1)
				end,
				y = function(): number
					return 6 * (1 - hint_in(ix)) - 6 * hint_out(ix)
				end,
				blur = function(): number
					return 6 * (1 - hint_in(ix)) + 6 * hint_out(ix)
				end,
			}
		)
	end

	local chips: { Node } = {}
	for ix, label in SCOPES do
		table.insert(
			chips,
			ui.row {
				relative = true,
				shrink = 0,
				w = CHIP_W[ix],
				h = 20,
				items = "center",
				justify = "center",
				ui.div {
					absolute = true,
					left = 0,
					right = 0,
					top = 0,
					bottom = 0,
					rounded = K.r(6),
					bg = "$zeron.whats_new.wash_10",
					opacity = function(): number
						return chosen(ix, 90, 90)
					end,
				},
				K.text(10, "$text.primary", label),
			}
		)
	end

	return ui.column(K.surface {
		w = WIDTH,
		shrink = 0,
		p = K.sp(10),
		gap = K.sp(8),
		bg = "$zeron.whats_new.panel",
		shadow = "$shadow.md",
		ui.row {
			h = 22,
			gap = K.sp(8),
			items = "center",
			K.glyph("search", 13, "$text.tertiary"),
			ui.div { relative = true, grow = 1, h = 16, overflow = "hidden", hints },
			K.key_chip("⌘K"),
		},
		ui.div { h = 1, bg = "$zeron.divider.subtle" },
		ui.row { gap = K.sp(4), items = "center", chips },
	})
end

return { period = FIRST + 4 * STEP + 1.4, rest = 0.2, build = build }
