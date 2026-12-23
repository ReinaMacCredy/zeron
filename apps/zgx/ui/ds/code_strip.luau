-- The strip over a code block: its language at the left, its buttons at the
-- right. Scrolled past, the language goes with it and the buttons hold at the
-- top of the scroll view, on a pill of glass, until their block ends.
--
-- Two children of the block itself (`relative`), its strip first: a held
-- element stays inside its parent, so buttons in the strip would leave with it.

local material = require("@self/material")
local motion = require("@self/motion")

local M = {}

M.HEIGHT = 34
-- Where the buttons hold under the top of their scroll view: clear of the
-- transcript's fade over its top 24. A view may `provide` another `code_hold`.
M.HOLD = 26

function M.Language(name: string): Node
	return ui.row {
		h = M.HEIGHT,
		pl = "$space.4",
		items = "center",
		selectable = false,
		ui.text {
			name,
			literal = true,
			text_size = "$font.size.xs",
			color = "$text.tertiary",
			max_w = "60%",
			truncate = true,
		},
	}
end

local function glass(): Node
	return ui.div {
		w_full = true,
		h_full = true,
		aria_hidden = true,
		rounded = "$zeron.corner.11",
		bg = material.pick("$zeron.diff.sticky.tint", "$zeron.menu.solid"),
		backdrop_blur = function(): any
			return if material.see_through() then "$zeron.diff.sticky.blur" else 0
		end,
		border = 1,
		border_color = "$border.strong",
		shadow = "$shadow.md",
	}
end

function M.Buttons(buttons: { Child }): Node
	local held = ui.use_state(false)
	return ui.row {
		absolute = true,
		top = 0,
		right = 0,
		h = M.HEIGHT,
		pr = ui.raw(5, "even with Copy's room in the 34 strip"),
		items = "center",
		selectable = false,
		sticky_top = ui.use_context("code_hold", M.HOLD),
		-- Just over the buttons: outside the block, which clips it, until they hold.
		ui.div {
			absolute = true,
			top = -2,
			left = 0,
			w = 1,
			h = 1,
			pointer_events = "none",
			aria_hidden = true,
			on_visible = function(visible: boolean)
				held:set(visible)
			end,
		},
		ui.div {
			relative = true,
			theme = function(): any
				return if held:get() then { ["text.tertiary"] = "$text.secondary" } else nil
			end,
			ui.presence(function(): boolean?
				return if held:get() then true else nil
			end, glass, {
				-- Placed here, not by the glass: what leaves keeps this box's size.
				absolute = true,
				top = -3,
				left = -3,
				right = -3,
				bottom = -3,
				pointer_events = "none",
				enter = motion.transition { opacity = { 0, 1 }, duration = 140, ease = motion.EASE_OUT },
				exit = motion.transition { opacity = 0, duration = 140, ease = motion.EASE_OUT },
			}),
			ui.row { gap = "$space.1", items = "center", focus_group = "horizontal", buttons },
		},
	}
end

return M
