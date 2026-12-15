-- Which device something runs on, where that isn't this one: its glyph in the
-- device's own hue (the only colour it wears), its name in the text's ink.
-- `Tag`: inline, no pill or border ("on ▢ Gaming PC · offline"). `Badge`: a
-- disc at a tile's corner. `Lost`: a still, struck ring for work on a device
-- that stopped answering. The caller gives the look (account/sessions'
-- device_look); none, nothing shows.
local Icon = require("@self/icon")
local locale = require("@self/locale")

local M = {}

export type Look = { name: string, icon: string, ink: string, offline: boolean? }
type Given = Look? | () -> Look?

local function reader(given: Given): () -> Look?
	if type(given) == "function" then
		return given :: () -> Look?
	end
	return function(): Look?
		return given :: Look?
	end
end

local function glyph(now: () -> Look?, size: number): Node
	return ui.div {
		shrink = 0,
		color = function(): string
			local l = now()
			return if l then l.ink else "$text.tertiary"
		end,
		opacity = function(): number
			local l = now()
			return if l and l.offline then 0.5 else 1
		end,
		Icon {
			name = function(): any
				local l = now()
				return if l then l.icon else "laptop"
			end,
			size = size,
		},
	}
end

-- Its glyph alone (a tab's, where a name has no room).
function M.Glyph(props: { look: Given, size: number? }): Node
	return glyph(reader(props.look), props.size or 12)
end

-- `lead`: a word before it ("on"), quieter than the name.
function M.Tag(props: { look: Given, lead: string?, size: number?, text_size: string?, color: string?, shrink: number? }): Node
	local now = reader(props.look)
	local text_size = props.text_size or "$font.size.sm"
	return ui.show(function(): boolean
		return now() ~= nil
	end, ui.row {
		class = "device-tag",
		shrink = props.shrink or 1,
		min_w = 0,
		gap = "$zeron.space.hair",
		items = "center",
		label = function(): string
			local l = now()
			if not l then
				return ""
			end
			return if l.offline then locale.s("ds.device.on_offline", { name = l.name }) else locale.s("ds.device.on", { name = l.name })
		end,
		if props.lead then ui.text { props.lead, literal = true, shrink = 0, text_size = text_size, color = "$text.tertiary" } else nil,
		glyph(now, props.size or 12),
		ui.text {
			function(): string
				local l = now()
				return if l then l.name else ""
			end,
			literal = true,
			shrink = 1,
			min_w = 0,
			truncate = true,
			text_size = text_size,
			color = props.color or "$text.secondary",
		},
		ui.show(function(): boolean
			local l = now()
			return l ~= nil and l.offline == true
		end, ui.text { locale.t("ds.device.offline"), shrink = 0, ml = "$space.1", text_size = text_size, color = "$text.tertiary" }),
	})
end

-- At a tile's bottom-right corner, over its edge: the tile's parent is
-- `relative`.
function M.Badge(props: { look: Given, size: number? }): Node
	local now = reader(props.look)
	-- (The sidebar's tiles are 13-16pt: a disc much larger buries the tile's letter.)
	local size = props.size or 10
	return ui.show(function(): boolean
		return now() ~= nil
	end, ui.div {
		class = "device-badge",
		absolute = true,
		right = -3,
		bottom = -3,
		w = size,
		h = size,
		rounded = "$radius.full",
		bg = "$zeron.window",
		items = "center",
		justify = "center",
		pointer_events = "none",
		label = function(): string
			local l = now()
			return if l then locale.s("ds.device.on", { name = l.name }) else ""
		end,
		glyph(now, size - 3),
	})
end

-- (Not dashed: the working ring rests as dashes.)
local LOST = '<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.4" stroke-linecap="round"><circle cx="8" cy="8" r="6.2"/><path d="M3.8 12.2l8.4-8.4"/></svg>'
function M.Lost(props: { size: number? }): Node
	local size = props.size or 14
	return ui.div {
		class = "device-lost",
		shrink = 0,
		color = "$text.tertiary",
		opacity = 0.7,
		label = locale.t("ds.device.lost"),
		ui.svg { src = `code:{LOST}`, w = size, h = size, shrink = 0, aria_hidden = true, tint = "currentColor" },
	}
end

return M
