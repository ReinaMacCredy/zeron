local K = require("@app/screens/shell/whats_new_visuals/kit")

local TYPE_AT, SEND_AT, SENT_AT, STEP_AT, GONE_AT = 0.3, 1.5, 2.7, 3.8, 5.6
local WIDTH = 280
local TYPED = "Use the staging key"

local function build(clock: K.Clock): Node
	local function typing(): boolean
		local t = clock.t()
		return t >= TYPE_AT and t < SEND_AT
	end
	local function shown(): number
		local t = clock.t()
		return K.ramp(t, SEND_AT, 220, K.EASE_OUT_QUINT) * (1 - K.ramp(t, GONE_AT, 200, K.EASE_IN))
	end
	local function caption(): string
		local t = clock.t()
		return if t < SENT_AT
			then "Sending through the lead"
			elseif t < STEP_AT then "Sent through the lead \u{b7} arrives at its next step"
			else "Sent through the lead"
	end
	local function stepped(): number
		local t = clock.t()
		return K.ramp(t, STEP_AT, 220, K.EASE_OUT) * (1 - K.ramp(t, GONE_AT, 200, K.EASE_IN))
	end
	local bubble = ui.column {
		w_full = true,
		items = "end",
		gap = K.raw(3),
		opacity = shown,
		y = function(): number
			return (1 - shown()) * 6
		end,
		ui.row {
			shrink = 0,
			h = 22,
			px = K.sp(8),
			items = "center",
			rounded = K.raw(10),
			bg = "$zeron.whats_new.wash_08",
			K.text(11, "$text.primary", TYPED),
		},
		ui.row {
			shrink = 0,
			items = "center",
			gap = K.sp(4),
			ui.show(function(): boolean
				return clock.t() < SENT_AT
			end, K.spinner(clock, 9)),
			K.text(9.5, "$text.secondary", caption),
		},
	}
	local step = ui.row {
		shrink = 0,
		h = 16,
		items = "center",
		gap = K.raw(6),
		opacity = stepped,
		K.glyph("lucide-check", 10, "$zeron.whats_new.done"),
		K.text(10.5, "$text.secondary", "Switched to the staging key"),
	}
	local box = K.card {
		h = 26,
		pl = K.sp(8),
		pr = K.raw(3),
		justify = "center",
		ui.row {
			items = "center",
			gap = K.raw(1),
			K.text(11, function(): string
				return if typing() then "$text.primary" else "$text.tertiary"
			end, function(): string
				return if typing() then K.typed(TYPED, clock.t(), TYPE_AT, 0.05) else "Message this agent"
			end),
			ui.show(typing, K.caret(clock)),
			ui.div { grow = 1 },
			ui.row {
				shrink = 0,
				w = 20,
				h = 20,
				items = "center",
				justify = "center",
				rounded = "$radius.full",
				bg = function(): string
					return if typing() then "$text.primary" else "$zeron.whats_new.wash_10"
				end,
				K.glyph("arrow-up", 10, function(): string
					return if typing() then "$background" else "$text.tertiary"
				end),
			},
		},
	}
	return ui.column {
		w = WIDTH,
		shrink = 0,
		gap = K.sp(6),
		K.card {
			w = WIDTH,
			shrink = 0,
			px = K.sp(10),
			py = K.sp(6),
			gap = K.sp(4),
			ui.row {
				h = 16,
				items = "center",
				gap = K.raw(6),
				K.spinner(clock, 11),
				K.clip(11, "$text.primary", "Deploy the shop"),
				K.text(9.5, "$text.tertiary", "Working"),
			},
			bubble,
			step,
		},
		box,
		K.text(9.5, "$text.tertiary", "Goes through the lead: one lead turn per message."),
	}
end

return { period = 6.4, rest = 4.4, build = build }
