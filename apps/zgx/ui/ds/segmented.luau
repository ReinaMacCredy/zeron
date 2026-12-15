-- A segmented control: one of a few options, in a filled track with a flat
-- thumb that springs to the chosen one, each segment as wide as its label
-- (the thumb taking the chosen one's place and width). For a choice of two or three
-- that sits beside other controls (a title bar's), where a switch needs a
-- label to say what it means.
-- `Segmented { value = state, options = { { value = false, label = "Light" }, { value = true, label = "Dark" } } }`.

-- (A label may be a message, `ui.t`, drawn as it is.)
export type Option = { value: any, label: string | Message | () -> string, id: string?, trail: Node? }
export type Props = {
	value: State<any>,
	options: { Option },
	-- Called with the value pressed, in place of setting `value` (a choice
	-- kept elsewhere, `value` a computed reading it).
	on_pick: ((any) -> ())?,
	-- Each segment's width, if they should all be one (equal, so the thumb's
	-- travel is even); else each as wide as its label.
	segment: number?,
	fill: boolean?,
	id: string?,
	label: Label?,
	thumb: any?,
	glide: TweenOptions?,
}

local H = 26
local TRACK_RADIUS = "$radius.md"

local motion = require("@self/motion")
local control = require("@self/control")
local look = require("@self/look")

local recipe = ui.variants {
	base = {
		cursor = "pointer",
		rounded = "$radius.sm",
		focus = { outline = 1, outline_offset = -1, outline_color = "$focus.ring" },
	},
	variants = {
		chosen = {
			[true] = { color = "$text.primary" },
			[false] = { color = "$text.secondary", hover = { color = "$text.primary" } },
		},
	},
	defaults = { chosen = false },
}

return function(props: Props): Node
	local value = props.value
	local function pick(v: any)
		if props.on_pick then
			props.on_pick(v)
		else
			value:set(v)
		end
	end
	local fixed = props.segment
	local PAD = ui.theme.get("zeron.space.hair") :: number
	local index = ui.computed(function(): number
		local v = value:get()
		for i, option in props.options do
			if option.value == v then
				return i - 1
			end
		end
		return 0
	end)
	local segments: { Node } = {}
	local refs: { any } = {}
	for _, option in props.options do
		local function chosen(): boolean
			return value:get() == option.value
		end
		local ref = ui.ref()
		table.insert(refs, ref)
		table.insert(
			segments,
			ui.div {
				ref = ref,
				id = option.id,
				role = "radio",
				checked = chosen,
				focusable = true,
				variants = recipe { chosen = chosen },
				w = if props.fill then nil else fixed,
				grow = if props.fill then 1 else nil,
				basis = if props.fill then 0 else nil,
				min_w = if props.fill then 0 else nil,
				px = if fixed or props.fill then nil else "$space.3",
				shrink = if props.fill then 1 else 0,
				h_full = true,
				direction = "row",
				items = "center",
				justify = "center",
				gap = if option.trail then "$space.1" else nil,
				on_click = function()
					pick(option.value)
				end,
				on_key = function(e)
					if e.key == " " or e.key == "Enter" then
						pick(option.value)
						return true
					end
					return false
				end,
				ui.text {
					option.label,
					literal = true,
					text_size = "$font.size.sm",
					weight = "$font.weight.medium",
				},
				option.trail,
			}
		)
	end
	local function width(i: number): number
		return refs[i].width or 0
	end
	local function measured(): boolean
		for i in refs do
			if width(i) <= 0 then
				return false
			end
		end
		return true
	end
	local SPRING: SpringOptions = { stiffness = 380, damping = 30 }
	local function move(to: any): any
		return if props.glide then motion.tween(to, props.glide) else motion.spring(to, SPRING)
	end
	local track: ContainerProps = {
		role = "radiogroup",
		id = props.id,
		label = props.label,
		h = H,
		shrink = 0,
		w_full = props.fill or nil,
		w = if props.fill
			then nil
			elseif fixed then fixed * #props.options + PAD * 2
			else function(): number?
				if not measured() then
					return nil
				end
				local sum = PAD * 2
				for i in refs do
					sum += width(i)
				end
				return sum
			end,
		relative = true,
		bg = "$zeron.secondary.bg",
		ui.show(
			measured,
			ui.div {
				id = if props.id then `{props.id}-thumb` else nil,
				absolute = true,
				left = PAD,
				top = PAD,
				h = H - PAD * 2,
				rounded = look.corner(function(): any return ui.raw(control.nest(TRACK_RADIUS, PAD), "the track's corner less the thumb's inset: concentric") end),
				bg = props.thumb or "$zeron.segmented.thumb",
				-- (Equal segments: the width changes only with the layout, which
				-- it follows at once rather than springing to.)
				w = if fixed or props.fill
					then function(): number
						return width(index:get() + 1)
					end
					else move(ui.computed(function(): number
						return width(index:get() + 1)
					end)),
				x = move(ui.computed(function(): number
					local x = 0
					for i = 1, index:get() do
						x += width(i)
					end
					return x
				end)),
			}
		),
		table.unpack(segments),
	}
	control.contain(track, { radius = TRACK_RADIUS, inset = "$zeron.space.hair" })
	return ui.row(track)
end
