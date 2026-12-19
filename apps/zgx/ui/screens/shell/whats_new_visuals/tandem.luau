local K = require("@app/screens/shell/whats_new_visuals/kit")

local PLAN_AT, HAND_AT, BACK_AT, REPORT_AT = 0.2, 1.3, 3.7, 4.2
local WIDTH, HEIGHT = 340, 162
local PLAN_H, LINE_H, ROW_H, REPORT_H = 66, 16, 16, 18
local SWAP = '<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.75" stroke-linecap="round" stroke-linejoin="round"><path d="M5 8h14m-3.25-3.25L19 8l-3.25 3.25M19 16H5m3.25-3.25L5 16l3.25 3.25"/></svg>'

local STEPS = { "Add a coupon field to checkout", "Take the discount off the total" }

local ROWS: { { icon: string, doing: string, did: string, what: string, start: number, done: number } } = {
	{ icon = "pen", doing = "Editing", did = "Edited", what = "the checkout and its total", start = 1.9, done = 2.5 },
	{ icon = "terminal", doing = "Running", did = "Ran", what = "the cart tests", start = 2.6, done = 3.3 },
}

local LINE1_Y = PLAN_H + 6
local ROWS_Y = LINE1_Y + LINE_H + 3
local LINE2_Y = ROWS_Y + #ROWS * ROW_H + 3
local REPORT_Y = LINE2_Y + LINE_H + 1

local function build(clock: K.Clock): Node
	local function t(): number
		return clock.t()
	end
	local function rise(at: number, ms: number): (() -> number, () -> number)
		return function(): number
			return K.ramp(t(), at, ms, K.EASE_OUT)
		end, function(): number
			return (1 - K.ramp(t(), at, ms, K.EASE_OUT_QUINT)) * 5
		end
	end

	local function divider(at: number, from: string, to: string, why: string): Node
		local function drawn(): number
			return K.ramp(t(), at, 360, K.EASE_OUT_QUINT)
		end
		local function rule(toward_left: boolean): Node
			return ui.div {
				grow = 1,
				min_w = 12,
				h = 1,
				relative = true,
				ui.div {
					absolute = true,
					top = 0,
					bottom = 0,
					left = if toward_left then nil else 0,
					right = if toward_left then 0 else nil,
					w = function(): string
						return `{drawn() * 100}%`
					end,
					bg = "$zeron.divider.subtle",
				},
			}
		end
		local function name(words: string): Node
			return ui.text { words, text_size = K.raw(9.5), weight = "$font.weight.semibold", color = "$text.primary", wrap = false, shrink = 0 }
		end
		return ui.row {
			w_full = true,
			h = LINE_H,
			shrink = 0,
			gap = K.sp(6),
			items = "center",
			rule(true),
			ui.row {
				shrink = 0,
				gap = K.raw(5),
				items = "center",
				color = "$text.tertiary",
				opacity = function(): number
					return K.ramp(t(), at + 0.12, 220, K.EASE_OUT)
				end,
				ui.svg { src = `code:{SWAP}`, w = 10, h = 10, shrink = 0, tint = "currentColor" },
				name(from),
				K.glyph("arrow-right", 10, "$text.tertiary"),
				name(to),
				K.text(9.5, "$text.tertiary", `\u{b7} {why}`),
			},
			rule(false),
		}
	end

	local function step(n: number): Node
		local shown, y = rise(PLAN_AT + 0.25 + 0.15 * n, 220)
		return ui.row {
			h = 15,
			gap = K.raw(6),
			items = "center",
			opacity = shown,
			y = y,
			ui.row { shrink = 0, w = 10, K.mono(9.5, "$text.tertiary", `{n}.`) },
			K.clip(10.5, "$text.primary", STEPS[n]),
		}
	end

	local function row(n: number): Node
		local spec = ROWS[n]
		local shown, y = rise(spec.start, 200)
		local function done(): boolean
			return t() >= spec.done
		end
		return ui.row {
			h = ROW_H,
			gap = K.raw(6),
			items = "center",
			opacity = shown,
			y = y,
			K.glyph(spec.icon :: any, 11, "$text.tertiary"),
			K.text(10, "$text.secondary", function(): string
				return if done() then spec.did else spec.doing
			end),
			K.clip(10, "$text.primary", spec.what),
			ui.row {
				shrink = 0,
				w = 12,
				justify = "center",
				ui.switch(function(): string
					return if done() then "done" else "working"
				end, {
					working = K.spinner(clock, 11),
					done = K.glyph("lucide-check", 11, "$zeron.whats_new.done"),
				}),
			},
		}
	end

	local plan_shown, plan_y = rise(PLAN_AT, 260)
	local report_shown, report_y = rise(REPORT_AT, 220)

	return ui.column {
		w = WIDTH,
		h = HEIGHT,
		shrink = 0,
		ui.column(K.surface {
			w_full = true,
			h = PLAN_H,
			shrink = 0,
			px = K.sp(10),
			py = K.raw(7),
			gap = K.raw(4),
			bg = "$zeron.whats_new.panel",
			opacity = plan_shown,
			y = plan_y,
			ui.row {
				h = 16,
				gap = K.sp(6),
				items = "center",
				ui.text { "Plan", text_size = K.raw(10.5), weight = "$font.weight.semibold", color = "$text.primary", wrap = false, shrink = 0 },
				ui.row {
					shrink = 0,
					h = 14,
					px = K.sp(6),
					items = "center",
					rounded = "$radius.full",
					bg = "$zeron.whats_new.accent_16",
					K.text(8.5, "$accent", "Started"),
				},
			},
			ui.column { step(1), step(2) },
		}),
		ui.div { h = LINE1_Y - PLAN_H, shrink = 0 },
		divider(HAND_AT, "Opus", "Sonnet", "plan ready"),
		ui.div { h = ROWS_Y - LINE1_Y - LINE_H, shrink = 0 },
		ui.column { pl = K.sp(4), row(1), row(2) },
		ui.div { h = LINE2_Y - ROWS_Y - #ROWS * ROW_H, shrink = 0 },
		divider(BACK_AT, "Sonnet", "Opus", "finished"),
		ui.div { h = REPORT_Y - LINE2_Y - LINE_H, shrink = 0 },
		ui.row {
			h = REPORT_H,
			pl = K.sp(4),
			gap = K.raw(6),
			items = "center",
			opacity = report_shown,
			y = report_y,
			K.glyph("document", 11, "$text.tertiary"),
			K.text(10, "$text.secondary", "Report"),
			K.clip(10, "$text.primary", "Coupons work at checkout, cart tests pass"),
		},
	}
end

return { period = 7.0, rest = 5.0, build = build }
