local K = require("@app/screens/shell/whats_new_visuals/kit")

-- Settings > Appearance > Borders: All, then Lines only takes the outlines
-- away and keeps the line between areas, then None takes that too; back on
-- All, Square corners turns on and the corners go square.
local LINES_AT, NONE_AT, ALL_AT, SQUARE_AT = 1.2, 2.4, 3.6, 4.4
local WIDTH, HEIGHT = 320, 112
local SEG = { "All", "Lines only", "None" }
local SEG_W = { 34, 62, 40 }

local function build(clock: K.Clock): Node
	local function t(): number
		return clock.t()
	end
	local function level(): number
		local now = t()
		return if now < LINES_AT or now >= ALL_AT then 1 elseif now < NONE_AT then 2 else 3
	end
	local function outline(): number
		return 1 - K.ramp(t(), LINES_AT, 200, K.EASE_OUT) + K.ramp(t(), ALL_AT, 200, K.EASE_OUT)
	end
	local function divider(): number
		return 1 - K.ramp(t(), NONE_AT, 200, K.EASE_OUT) + K.ramp(t(), ALL_AT, 200, K.EASE_OUT)
	end
	local function square(): number
		return K.ramp(t(), SQUARE_AT, 220, K.EASE_OUT)
	end

	-- A box drawn twice, round and square, its outline fading with the level.
	local function box(left: number, top: number, w: number, h: number, inner: Node?): Node
		local function shape(r: number, shown: () -> number): Node
			return ui.div {
				absolute = true,
				left = 0,
				top = 0,
				w = w,
				h = h,
				rounded = if r == 0 then 0 else K.r(r),
				bg = "$zeron.whats_new.panel",
				opacity = shown,
				ui.div {
					absolute = true,
					left = 0,
					right = 0,
					top = 0,
					bottom = 0,
					rounded = if r == 0 then 0 else K.r(r),
					border = 1,
					border_color = "$text.tertiary",
					opacity = function(): number
						return 0.5 * outline()
					end,
				},
			}
		end
		return ui.div {
			absolute = true,
			left = left,
			top = top,
			w = w,
			h = h,
			shape(8, function(): number
				return 1 - square()
			end),
			shape(0, square),
			inner,
		}
	end

	local function segment(): Node
		local items: { Node } = {}
		local x = 0
		for ix, label in SEG do
			local at = x
			table.insert(
				items,
				ui.div {
					absolute = true,
					left = at,
					top = 2,
					w = SEG_W[ix],
					h = 16,
					rounded = K.r(4),
					bg = "$zeron.whats_new.wash_10",
					opacity = function(): number
						return if level() == ix then 1 else 0
					end,
				}
			)
			table.insert(items, ui.row { absolute = true, left = at, top = 2, w = SEG_W[ix], h = 16, items = "center", justify = "center", K.text(9, "$text.primary", label) })
			x += SEG_W[ix]
		end
		return ui.div { relative = true, shrink = 0, w = x, h = 20, items }
	end

	local function switch(): Node
		return ui.div {
			shrink = 0,
			relative = true,
			w = 24,
			h = 14,
			rounded = "$radius.full",
			bg = function(): string
				return if square() > 0.5 then "$accent" else "$text.tertiary"
			end,
			ui.div {
				absolute = true,
				top = 2,
				left = function(): number
					return 2 + 10 * square()
				end,
				w = 10,
				h = 10,
				rounded = "$radius.full",
				bg = "#ffffff",
			},
		}
	end

	return K.card {
		w = WIDTH,
		h = HEIGHT,
		shrink = 0,
		relative = true,
		overflow = "hidden",
		ui.column {
			absolute = true,
			left = 12,
			top = 12,
			w = 150,
			gap = K.sp(8),
			ui.column { gap = K.raw(3), K.text(10.5, "$text.primary", "Borders"), segment() },
			ui.row { gap = K.sp(8), items = "center", K.text(10.5, "$text.primary", "Square corners"), switch() },
		},
		ui.div {
			absolute = true,
			left = 176,
			top = 0,
			bottom = 0,
			w = 1,
			bg = "$text.tertiary",
			opacity = function(): number
				return 0.4 * divider()
			end,
		},
		box(190, 14, 116, 40, ui.column { absolute = true, left = 10, top = 10, gap = K.raw(4), K.bar(80), K.bar(56) }),
		box(190, 62, 116, 22, ui.row { absolute = true, left = 10, top = 8, K.bar(64) }),
		box(278, 88, 28, 16, nil),
	}
end

return { period = 6.4, rest = 1.8, build = build }
