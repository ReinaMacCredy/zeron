local K = require("@app/screens/shell/whats_new_visuals/kit")

-- A lead's Threads: three finish, the lead reads their reports, two put themselves away, and the one it kept says why.
local FINISH, READ_AT, AWAY_AT = { 0.7, 1.1, 1.5 }, 2.5, 3.2
local W, H, ROW, WHY = 300, 150, 22, 12

local ROWS = {
	{ title = "Fix the login form" },
	{ title = "Pick a layout for the cart", kept = "Kept for you: pick one of its two layouts" },
	{ title = "Write the release notes" },
}

local function build(clock: K.Clock): Node
	local function t(): number
		return clock.t()
	end
	local function away(): number
		return K.ramp(t(), AWAY_AT, 260, K.EASE_OUT_QUINT)
	end
	local function row(i: number): Node
		local item = ROWS[i]
		local function done(): number
			return K.ramp(t(), FINISH[i], 160, K.EASE_OUT)
		end
		local function gone(): number
			return if item.kept then 0 else away()
		end
		local function said(): number
			return if item.kept then away() else 0
		end
		return ui.column {
			shrink = 0,
			w_full = true,
			overflow = "hidden",
			h = function(): number
				return ROW * (1 - gone()) + WHY * said()
			end,
			opacity = function(): number
				return 1 - gone()
			end,
			ui.row {
				w_full = true,
				h = ROW,
				shrink = 0,
				gap = K.raw(7),
				items = "center",
				ui.overlay {
					shrink = 0,
					w = 12,
					h = 12,
					ui.div {
						opacity = function(): number
							return 1 - done()
						end,
						K.spinner(clock, 11),
					},
					ui.div { opacity = done, K.glyph("check-circle", 12, "$success") },
				},
				K.clip(10.5, "$text.primary", item.title),
			},
			if item.kept then ui.row { h = WHY, pl = K.raw(19), items = "center", opacity = said, K.clip(9, "$text.secondary", item.kept) } else nil,
		}
	end
	return K.card {
		w = W,
		h = H,
		shrink = 0,
		px = K.sp(14),
		py = K.sp(10),
		gap = K.sp(4),
		ui.row {
			h = 16,
			shrink = 0,
			gap = K.raw(6),
			items = "center",
			K.glyph("chat-round-line", 11, "$text.secondary"),
			K.text(10.5, "$text.secondary", "Threads"),
		},
		row(1),
		row(2),
		row(3),
		ui.div { grow = 1 },
		ui.div {
			relative = true,
			w_full = true,
			h = 14,
			ui.row {
				absolute = true,
				left = 0,
				top = 0,
				opacity = function(): number
					return K.ramp(t(), READ_AT, 160, K.EASE_OUT) * (1 - away())
				end,
				K.text(9.5, "$text.tertiary", "The lead is reading the reports"),
			},
			ui.row {
				absolute = true,
				left = 0,
				top = 0,
				opacity = away,
				K.text(9.5, "$text.tertiary", "Archived 2"),
			},
		},
	}
end

return { period = 5.4, rest = 4.4, build = build }
