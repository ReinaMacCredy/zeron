local Icon = require("@self/icon")
local locale = require("@self/locale")

-- `past`: how many lines fold it (else `lines`), so a fold never hides only a line or two.
export type Props = {
	lines: number,
	past: number?,
	open: () -> boolean,
	set_open: (on: boolean) -> (),
	[number]: Node,
}

local FADE_LINES = 1.5

-- Words shown to their first `lines` lines, fading out, and the button under them that shows the rest.
return function(props: Props): (Node, Node)
	local body = ui.ref()
	local line = ui.theme.get("zeron.prose.line") :: number
	local folded_h = props.lines * line
	local past_h = (props.past or props.lines) * line
	local long = ui.computed(function(): boolean
		return (body.height or 0) > past_h + 0.5
	end)
	local function folded(): boolean
		if props.open() then
			return false
		end
		return (body.height or 0) <= 0 or long:get()
	end
	return ui.column {
		w_full = true,
		overflow = "hidden",
		max_h = function(): number
			return if folded() then folded_h else 1e6
		end,
		layout = "height",
		layout_clip = true,
		layout_duration = 260,
		layout_ease = "outQuart",
		fade = function()
			return { 0, if folded() and long:get() then line * FADE_LINES else 0 }
		end,
		ui.column {
			ref = body,
			w_full = true,
			shrink = 0,
			props[1],
		},
	}, ui.show(
		long,
		ui.button {
			label = function()
				return if props.open() then locale.s("ds.user_message.collapse") else locale.s("ds.user_message.expand")
			end,
			expanded = props.open,
			self = "start",
			p = 0,
			bg = "#00000000",
			active = { bg = "#00000000" },
			mt = "$space.2",
			gap = "$space.1",
			items = "center",
			cursor = "pointer",
			selectable = false,
			text_size = "$font.size.md",
			line_height = "$font.line.md",
			color = "$text.secondary",
			hover = { color = "$text.primary", bg = "#00000000" },
			focus = { border = 0 },
			on_click = function()
				props.set_open(not props.open())
			end,
			ui.text(function()
				return if props.open() then locale.s("ds.user_message.show_less") else locale.s("ds.user_message.show_more")
			end),
			Icon {
				name = function()
					return if props.open() then "alt-arrow-up" else "alt-arrow-down"
				end,
				size = 12,
			},
		}
	)
end
