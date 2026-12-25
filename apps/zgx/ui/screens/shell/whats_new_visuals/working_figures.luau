local K = require("@app/screens/shell/whats_new_visuals/kit")
local Orb = require("@ds/orb")
local Scene = require("@ds/scene")
local status = require("@ds/status")

-- Four chats at work, each its agent's kind of figure; the open one's reply says what it is at, until it is done and its figure is a check mark.
local CHATS = { { "claude-code", "Fix the cart total" }, { "codex", "Move the order pages" }, { "devin", "Add gift cards" }, { "cursor", "Tune the search box" } }
local STEPS = { { "thinking", "Thinking…" }, { "analyzing", "Reading…" }, { "writing", "Editing…" }, { "building", "Running…" } }
local STEP = 1.6
local DONE_AT = #STEPS * STEP

local function build(clock: K.Clock): Node
	local step = ui.computed(function(): number
		return math.min(clock.t() // STEP + 1, #STEPS)
	end)
	local done = ui.computed(function(): boolean
		return clock.t() >= DONE_AT
	end)
	local rows: { Node } = {}
	for i, chat in CHATS do
		local figure = Orb.Orb { variant = Orb.of(chat[1], chat[2]), size = 14 }
		table.insert(
			rows,
			ui.row {
				h = 24,
				px = K.sp(6),
				gap = K.sp(6),
				items = "center",
				rounded = K.r(6),
				bg = if i == 1 then "$zeron.whats_new.wash_10" else nil,
				if i == 1
					then ui.show(function(): boolean
						return done:get()
					end, function(): Node
						return status.Mark { mark = "tick", ink = "$zeron.status.done", size = 14, draws = true }
					end, figure)
					else figure,
				K.clip(11, "$text.primary", chat[2]),
			}
		)
	end
	return ui.row {
		shrink = 0,
		gap = K.sp(8),
		ui.column(K.surface { w = 150, p = K.sp(6), gap = K.sp(2), rows }),
		ui.column(K.surface {
			w = 170,
			p = K.sp(12),
			gap = K.sp(10),
			bg = "$zeron.whats_new.panel",
			K.bar(120),
			K.bar(140),
			K.bar(86),
			ui.row {
				h = 22,
				gap = K.sp(6),
				items = "center",
				opacity = function(): number
					return 1 - K.ramp(clock.t(), DONE_AT, 200, K.EASE_OUT)
				end,
				ui.presence(function(): number
					return step:get()
				end, function(at: number): Node
					return ui.row {
						gap = K.sp(6),
						items = "center",
						Scene.Scene { name = STEPS[at][1] :: Scene.Name },
						K.text(11, "$text.secondary", STEPS[at][2]),
					}
				end),
			},
		}),
	}
end

return { period = DONE_AT + 1.6, rest = STEP * 2.5, build = build }
