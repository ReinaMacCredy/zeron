local K = require("@app/screens/shell/whats_new_visuals/kit")

-- The Threads tab: Waiting on you is the chip shown, a batch of numbered
-- threads sits folded in one row, opens, two of its rows are picked, and the
-- bulk bar marks them done, so the counts move from Waiting on you to Done.
local OPEN_AT, PICK_AT, PICK2_AT, PRESS_AT, DONE_AT = 0.8, 1.9, 2.4, 3.9, 4.2
local W, H, ROW = 340, 166, 18

local BATCH = {
	{ title = "Translate guides: verify batch 01", picked = PICK_AT },
	{ title = "Translate guides: verify batch 02", picked = PICK2_AT },
	{ title = "Translate guides: verify batch 03" },
	{ title = "Translate guides: verify batch 04" },
	{ title = "Translate guides: verify batch 05" },
}
local SHOWN = 3

local function build(clock: K.Clock): Node
	local function t(): number
		return clock.t()
	end
	local function opened(): number
		return K.ramp(t(), OPEN_AT, 260, K.EASE_OUT_QUINT)
	end
	local function picking(): number
		return K.ramp(t(), PICK_AT - 0.25, 160, K.EASE_OUT) * (1 - K.ramp(t(), DONE_AT, 160, K.EASE_OUT))
	end
	local function done(): number
		return K.ramp(t(), DONE_AT, 300, K.EASE_OUT_QUINT)
	end
	local function marked(): boolean
		return t() >= DONE_AT
	end

	local function chip(name: string, count: () -> string, active: boolean): Node
		return ui.row {
			shrink = 0,
			h = 18,
			px = K.sp(6),
			gap = K.raw(4),
			items = "center",
			rounded = K.r(6),
			bg = if active then "$zeron.whats_new.wash_08" else "#00000000",
			K.text(9.5, if active then "$text.primary" else "$text.secondary", name),
			K.text(9.5, "$text.tertiary", count),
		}
	end

	local function row(item: any): Node
		local function picked(): number
			return if item.picked then K.ramp(t(), item.picked, 120, K.EASE_OUT) else 0
		end
		local function gone(): number
			return if item.picked then done() else 0
		end
		return ui.div {
			shrink = 0,
			w_full = true,
			overflow = "hidden",
			h = function(): number
				return ROW * (1 - gone())
			end,
			hidden = function(): boolean
				return gone() >= 1
			end,
			opacity = function(): number
				return 1 - gone()
			end,
			ui.row {
				h = ROW,
				pl = K.sp(16),
				pr = K.sp(6),
				gap = K.raw(6),
				items = "center",
				rounded = K.r(6),
				bg = function(): string
					return if picked() > 0.5 then "$zeron.whats_new.wash_08" else "#00000000"
				end,
				ui.overlay {
					shrink = 0,
					w = 11,
					h = 11,
					ui.div {
						opacity = function(): number
							return 1 - picking()
						end,
						K.glyph("clock-circle", 11, "$warning"),
					},
					ui.div {
						opacity = picking,
						w = 11,
						h = 11,
						rounded = K.raw(3),
						border = 1,
						border_color = "$zeron.check.edge",
					},
					ui.row {
						opacity = picked,
						w = 11,
						h = 11,
						items = "center",
						justify = "center",
						rounded = K.raw(3),
						bg = "$zeron.check.on",
						K.glyph("lucide-check", 8, "$zeron.check.mark"),
					},
				},
				K.clip(10, "$text.primary", item.title),
				K.text(9, "$text.tertiary", "23m"),
			},
		}
	end

	local bar = ui.row(K.surface {
		w_full = true,
		h = 24,
		bg = "$zeron.whats_new.panel",
		shrink = 0,
		pl = K.sp(8),
		pr = K.sp(4),
		gap = K.sp(8),
		items = "center",
		opacity = function(): number
			return K.ramp(t(), PICK_AT, 160, K.EASE_OUT) * (1 - done())
		end,
		y = function(): number
			return 6 * (1 - K.ramp(t(), PICK_AT, 220, K.EASE_OUT_QUINT))
		end,
		K.clip(9.5, "$text.primary", function(): string
			return if t() >= PICK2_AT then "2 selected" else "1 selected"
		end),
		ui.row {
			shrink = 0,
			h = 18,
			px = K.sp(6),
			items = "center",
			rounded = K.r(4),
			bg = "$zeron.primary.bg",
			opacity = function(): number
				return 1 - 0.25 * K.ramp(t(), PRESS_AT, 100, K.EASE_OUT)
			end,
			K.text(9, "$zeron.primary.text", "Mark done"),
		},
		K.text(9, "$text.secondary", "Stop"),
		K.text(9, "$text.secondary", "Archive"),
	})

	return K.card {
		w = W,
		h = H,
		shrink = 0,
		px = K.sp(10),
		pt = K.sp(8),
		pb = K.sp(6),
		gap = K.sp(4),
		ui.row {
			h = 18,
			items = "center",
			gap = K.sp(6),
			K.glyph("chat-round-line", 11, "$text.secondary"),
			K.text(10.5, "$text.secondary", "Threads"),
			ui.div { grow = 1 },
			ui.row {
				shrink = 0,
				w = 96,
				h = 18,
				px = K.sp(6),
				gap = K.raw(4),
				items = "center",
				rounded = K.r(6),
				border = 1,
				border_color = "$border",
				K.glyph("magnifer", 9, "$text.tertiary"),
				K.text(9, "$text.tertiary", "Find a thread"),
			},
		},
		ui.row {
			gap = K.raw(2),
			items = "center",
			chip("Working", function(): string
				return "1"
			end, false),
			chip("Waiting on you", function(): string
				return if marked() then "58" else "60"
			end, true),
			chip("Ready for review", function(): string
				return "5"
			end, false),
			chip("Done", function(): string
				return if marked() then "5" else "3"
			end, false),
		},
		ui.row {
			h = ROW,
			px = K.sp(2),
			gap = K.raw(6),
			items = "center",
			ui.div {
				shrink = 0,
				rotate = function(): number
					return -90 * (1 - opened())
				end,
				K.glyph("lucide-chevron-down", 10, "$text.tertiary"),
			},
			ui.row {
				grow = 1,
				min_w = 0,
				gap = K.raw(5),
				items = "center",
				K.text(10, "$text.primary", "Translate guides: verify batch"),
				K.text(9.5, "$text.tertiary", function(): string
					return if marked() then "58" else "60"
				end),
			},
			ui.row {
				shrink = 0,
				w = 44,
				h = 4,
				gap = K.raw(1),
				rounded = "$radius.full",
				overflow = "hidden",
				ui.div { h_full = true, grow = 9, bg = "$warning" },
				ui.div { h_full = true, grow = 1, bg = "$danger" },
			},
			K.text(9, "$text.tertiary", "23m"),
		},
		ui.column {
			w_full = true,
			overflow = "hidden",
			h = function(): number
				return ROW * SHOWN * opened()
			end,
			hidden = function(): boolean
				return opened() <= 0
			end,
			opacity = opened,
			row(BATCH[1]),
			row(BATCH[2]),
			row(BATCH[3]),
			row(BATCH[4]),
			row(BATCH[5]),
		},
		ui.div { grow = 1 },
		bar,
	}
end

return { period = 7.0, rest = 3.0, build = build }
