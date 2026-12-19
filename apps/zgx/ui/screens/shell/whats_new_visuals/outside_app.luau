local K = require("@app/screens/shell/whats_new_visuals/kit")

-- An app in a terminal joins with `zeron mcp --client`, and the thread it
-- starts comes into the sidebar, working and then done.
local COMMAND = 'zeron mcp --client "Claude Code"'
local TYPE_AT, JOIN_AT, THREAD_AT, DONE_AT = 0.3, 1.6, 2.2, 4.0
local TERMINAL_W, SIDEBAR_W = 236, 132

local function build(clock: K.Clock): Node
	local function t(): number
		return clock.t()
	end
	local function joined(): number
		return K.ramp(t(), JOIN_AT, 200, K.EASE_OUT)
	end
	local function came(): number
		return K.ramp(t(), THREAD_AT, 320, K.EASE_OUT_QUINT)
	end
	local function done(): number
		return K.ramp(t(), DONE_AT, 200, K.EASE_OUT)
	end

	local function chat(title: string): Node
		return ui.row { h = 20, shrink = 0, items = "center", px = K.sp(4), K.text(10, "$text.secondary", title) }
	end

	return ui.row {
		shrink = 0,
		gap = K.sp(8),
		items = "start",
		ui.column(K.surface {
			w = TERMINAL_W,
			h = 104,
			shrink = 0,
			p = K.sp(8),
			gap = K.sp(8),
			ui.row { gap = K.raw(5), items = "center", K.glyph("terminal", 12, "$text.secondary"), K.text(10, "$text.secondary", "Terminal") },
			ui.row {
				h = 14,
				shrink = 0,
				items = "center",
				K.mono(9.5, "$text.primary", function(): string
					return K.typed(COMMAND, t(), TYPE_AT, 0.034)
				end),
				ui.div {
					opacity = function(): number
						return 1 - joined()
					end,
					K.caret(clock),
				},
			},
			ui.column {
				gap = K.raw(4),
				opacity = joined,
				K.text(9.5, "$text.tertiary", "Connected to Zeron"),
				ui.div { opacity = came, K.text(9.5, "$text.secondary", "create_thread \u{b7} Fix the cart total") },
			},
		}),
		ui.column(K.surface {
			w = SIDEBAR_W,
			h = 104,
			shrink = 0,
			p = K.sp(8),
			gap = K.raw(2),
			K.text(9.5, "$text.tertiary", "shop"),
			ui.div {
				shrink = 0,
				overflow = "hidden",
				h = function(): number
					return 22 * came()
				end,
				ui.row {
					h = 20,
					shrink = 0,
					items = "center",
					justify = "between",
					px = K.sp(4),
					rounded = K.raw(5),
					bg = "$zeron.whats_new.wash_10",
					opacity = came,
					K.text(10, "$text.primary", "Fix the cart total"),
					ui.overlay {
						shrink = 0,
						ui.div {
							opacity = function(): number
								return 1 - done()
							end,
							K.spinner(clock, 10),
						},
						ui.div { opacity = done, K.glyph("check", 10, "$text.secondary") },
					},
				},
			},
			chat("Ship the shop"),
			chat("Product page copy"),
		}),
	}
end

return { period = 6.2, rest = 4.6, build = build }
