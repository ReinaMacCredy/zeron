local material = require("@self/material")
local locale = require("@self/locale")
local palettes = require("@self/palettes")

local M = {}

export type Accent = { value: string, label: string, preset: boolean? }

local function accent(value: string, preset: boolean?): Accent
	return setmetatable({ value = value, preset = preset }, {
		__index = function(_, field: string): string?
			if field == "label" then
				return if value == "zeron" then "Zeron" else locale.s(`ds.look.accent.{value}`)
			end
			return nil
		end,
	}) :: any
end

M.ACCENTS = {
	accent("default"),
	accent("zeron", true),
	accent("orange", true),
	accent("amber", true),
	accent("green", true),
	accent("cyan", true),
	accent("blue", true),
	accent("pink", true),
} :: { Accent }

M.accent = ui.persist("accent", "default")
M.inset_card = ui.persist("inset_card", true)
M.wallpaper_colors = ui.persist("wallpaper_theme_colors", false)
M.wallpaper_tint = ui.state("wallpaper_tint", nil :: string?)

function M.find(value: string): Accent
	for _, a in M.ACCENTS do
		if a.value == value then
			return a
		end
	end
	return M.ACCENTS[1]
end

function M.ink(a: Accent): string
	return `$zeron.accents.{a.value}`
end

function M.theme(value: string?): { [string]: any }?
	local a = M.find(value or M.accent:get())
	if not a.preset then
		return nil
	end
	return { accent = `$zeron.accents.{a.value}` }
end

M.TEXT_SIZES = { 12, 13, 14, 15, 16 }
M.text_size = ui.persist("text_size", 13)

local SIZED = {
	"font.size.xs", "font.size.sm", "font.size.md", "font.size.lg", "font.size.xl", "font.size.xxl",
	"font.line.xs", "font.line.sm", "font.line.md", "font.line.lg", "font.line.xl", "font.line.xxl",
	"zeron.prose.size", "zeron.prose.line",
	"zeron.prose.h1.size", "zeron.prose.h1.line",
	"zeron.prose.h2.size", "zeron.prose.h2.line",
	"zeron.prose.h3.size", "zeron.prose.h3.line",
	"zeron.prose.small.size", "zeron.prose.small.line",
}

function M.text_theme(size: number?): { [string]: any }?
	local body = size or M.text_size:get()
	local base = (ui.theme.get("font.size.md") :: number?) or 13
	if body == base then
		return nil
	end
	local scale = body / base
	local out: { [string]: any } = {}
	for _, token in SIZED do
		local v = ui.theme.get(token) :: number?
		if type(v) == "number" then
			local line = string.find(token, "line", 1, true) ~= nil
			out[token] = if line then math.floor(v * scale + 0.5) else math.floor(v * scale * 2 + 0.5) / 2
		end
	end
	return out
end

M.interface_font = ui.persist("interface_font", "")
M.code_font = ui.persist("code_font", "")

function M.font_theme(interface: string?, code: string?): { [string]: any }?
	local sans = interface or M.interface_font:get()
	local mono = code or M.code_font:get()
	if sans == "" and mono == "" then
		return nil
	end
	local out: { [string]: any } = {}
	if sans ~= "" then
		out["font.sans"] = `"{sans}"`
	end
	if mono ~= "" then
		out["font.mono"] = `"{mono}"`
	end
	return out
end

function M.code_family(): string
	local chosen = M.code_font:get()
	if chosen ~= "" then
		return chosen
	end
	local own = ui.theme.get("font.mono")
	return if type(own) == "string" and own ~= "" then own else "mono"
end

-- (What `ui.measure_text` takes: a family, not a "$token".)
function M.interface_family(): string?
	local chosen = M.interface_font:get()
	if chosen ~= "" then
		return chosen
	end
	local own = ui.theme.get("font.sans")
	return if type(own) == "string" and own ~= "" then own else nil
end

function M.wallpaper_theme(color: string?): { [string]: any }?
	local c = color or M.wallpaper_tint:get()
	if not c then
		return nil
	end
	local kind = ui.theme.kind()
	local dark = not (kind == "light" or kind == "high-contrast-light")
	local tint = palettes.mix(c, if dark then "#000000" else "#ffffff", if dark then 0.88 else 0.94)
	local function toward(token: string): string?
		local v = ui.theme.get(token)
		return if type(v) == "string" then palettes.mix(v, tint, 0.4) else nil
	end
	local window = toward("zeron.window") or tint
	local accent = palettes.ensure(c, { window }, 3)
	local out: { [string]: any } = {
		["zeron.window"] = window,
		accent = accent,
		hover = `alpha({accent}, 0.09)`,
		pressed = `alpha({accent}, 0.15)`,
		border = `alpha({accent}, 0.14)`,
		["border.strong"] = `alpha({accent}, 0.3)`,
	}
	for _, token in { "text.primary", "text.secondary" } do
		local v = ui.theme.get(token)
		if type(v) == "string" then
			out[token] = palettes.ensure(v, { window }, 4.5)
		end
	end
	return out
end

local function flush_theme(): { [string]: any }?
	if M.inset_card:get() then
		return nil
	end
	return { ["zeron.inset.radius"] = 0, ["zeron.inset.inner_radius"] = 0, ["zeron.inset.edge"] = "#00000000" }
end

-- "Accent colour throughout" (Settings → Appearance): the accent in more
-- places, as the shipping app has it: links, the working dot and its icon,
-- a find's matches, @file tokens in the composer, and the conversation's
-- list markers, quote rail and inline code. Off, each is the neutral it
-- was. On by default; kept across launches.
M.accented = ui.persist("accent_throughout", true)

function M.accented_theme(on: boolean?): { [string]: any }?
	if on == nil then
		on = M.accented:get()
	end
	if not on then
		return nil
	end
	return {
		["zeron.status.working"] = "$zeron.accented.ink",
		["zeron.status.dot.working"] = "$zeron.accented.ink",
		["zeron.editor.match"] = "$zeron.accented.find",
		["zeron.editor.match_current"] = "$zeron.accented.find_current",
		["zeron.composer.token.file"] = "$zeron.accented.ink",
		["zeron.prose.marker"] = "$zeron.accented.ink",
		["zeron.prose.quote_rail"] = "$zeron.accented.rail",
		["zeron.prose.code_wash"] = "$zeron.accented.code_wash",
	}
end

function M.accented_ink(own: any): () -> any
	return function(): any
		if M.accented:get() then
			return "$zeron.accented.ink"
		end
		return if type(own) == "function" then own() else own
	end
end

-- "Borders" (Settings → Appearance): every outline ("full"), only the
-- lines between areas ("lines"), or neither ("none"); and "Square corners".
-- Kept across launches on this device.
M.edges = ui.persist("edges", "full")
M.square = ui.persist("square_corners", false)

local CLEAR = "#00000000"
-- The outlines "lines" and "none" take away: the base edges and every
-- component edge, by name, since the themes give some as literals.
local OUTLINES = {
	"border", "border.subtle", "border.strong",
	"zeron.edge", "zeron.well.edge", "zeron.selected.ring", "zeron.mark.border", "zeron.card.edge",
	"zeron.inset.edge", "zeron.inset.edge_hover", "zeron.inset.framed_edge", "zeron.inset.focus_edge",
	"zeron.composer.edge", "zeron.composer.chip.edge", "zeron.composer.tray.edge",
	"zeron.prose.code.edge", "zeron.field.edge", "zeron.field.edge_hover",
	"zeron.tone.neutral.edge", "zeron.settings.edge", "zeron.option.edge",
	"zeron.switcher.edge", "zeron.switcher.plate_edge", "zeron.tasks.panel_edge",
}
-- The lines between areas, each with the base edge it is drawn in: held at
-- that edge's colour while the outlines go, cleared too at "none".
local DIVIDERS = {
	["zeron.divider.line"] = "border",
	["zeron.divider.subtle"] = "border.subtle",
	["zeron.divider.strong"] = "border.strong",
	["zeron.settings.rule"] = "border.subtle",
	-- (/config's own hairline: no base edge under it, so its own colour.)
	["zeron.config.hairline"] = "zeron.config.hairline",
}
-- What no level takes: a checkbox's box, a quote's rail, a faint fill.
local KEPT = { "zeron.check.edge", "zeron.prose.quote_rail", "zeron.faint" }
-- What an outlined card fills with, a step up, once its outline is gone.
local LIFTED = { "zeron.settings.card", "zeron.option.bg", "zeron.outlined" }

local function border_theme(before: { [string]: any }?): { [string]: any }?
	local level = M.edges:get()
	if level ~= "lines" and level ~= "none" then
		return nil
	end
	local out: { [string]: any } = {}
	for _, token in KEPT do
		out[token] = (before and before[token]) or ui.theme.get(token)
	end
	for token, base in DIVIDERS do
		out[token] = if level == "none" then CLEAR else (before and before[base]) or ui.theme.get(token)
	end
	for _, token in OUTLINES do
		out[token] = CLEAR
	end
	for _, token in LIFTED do
		out[token] = "$surface.raised"
	end
	-- The composer reads by its edge alone: without it, a prompt bubble's fill.
	out["zeron.composer.tint"] = "{zeron.secondary.bg}"
	local solid = ui.theme.get("zeron.composer.solid")
	if type(solid) == "string" then
		out["zeron.composer.solid"] = "over(" .. solid .. ", {zeron.secondary.bg})"
	end
	return out
end

-- Every corner the tokens give, to none; `radius.full` (dots, switches,
-- avatars, pills) stays round. Some are numbers worked out once from
-- others (ds/tokens' `control.nest`), so each is named.
local CORNERS = {
	"radius.sm", "radius.md", "radius.lg", "radius.xl",
	"zeron.inset.radius", "zeron.inset.inner_radius", "zeron.icon_button.radius", "zeron.island.radius",
	"zeron.menu.row_radius", "zeron.tag.remove_radius", "zeron.dialog.radius", "zeron.card.radius",
	"zeron.composer.radius", "zeron.composer.chip.radius", "zeron.composer.option.radius", "zeron.composer.option.key_radius",
	"zeron.composer.tray.radius", "zeron.composer.tray.row_radius", "zeron.composer.tray.thumb_radius",
	"zeron.prose.bubble.radius", "zeron.prose.thumb.radius", "zeron.prose.picture.radius",
}

local function corner_theme(): { [string]: any }?
	if not M.square:get() then
		return nil
	end
	local out: { [string]: any } = {}
	for _, token in CORNERS do
		out[token] = 0
	end
	for n = 1, 24 do
		out[`zeron.corner.{n}`] = 0
	end
	return out
end

-- A corner worked out from others (a nested card's, a size's): none while
-- "Square corners" is on. A fixed one is a `$zeron.corner.<n>` token.
function M.corner(compute: () -> any): () -> any
	return function(): any
		return if M.square:get() then 0 else compute()
	end
end

-- What the main window wears over its theme (ds/palettes, worn by
-- ds/tokens): the text size, the fonts chosen, an accent chosen over the
-- theme's own, a picture's colour over that, the card's shape, and the accent
-- throughout.
function M.window_theme(): { [string]: any }?
	local out: { [string]: any }? = nil
	for _, part in { M.text_theme(), M.font_theme(), M.theme(), M.wallpaper_theme(), flush_theme(), M.accented_theme() } do
		if part then
			out = out or {}
			for k, v in part do
				(out :: any)[k] = v
			end
		end
	end
	for _, part in { border_theme(out), corner_theme() } do
		if part then
			out = out or {}
			for k, v in part do
				(out :: any)[k] = v
			end
		end
	end
	local glass = material.glass_theme()
	if glass then
		out = out or {}
		for k, v in glass do
			(out :: any)[k] = v
		end
	end
	local solid = material.solid_theme()
	if solid then
		out = out or {}
		for k, v in solid do
			(out :: any)[k] = v
		end
	end
	-- (zgx's string tooltips read this, in its popup: what the menus' solid is.)
	if not material.see_through() then
		out = out or {}
		(out :: any)["popover.bg"] = ui.theme.get("zeron.popup.solid")
	end
	local tinted = out and out["zeron.window"]
	if tinted and M.wallpaper_tint:get() then
		local bg = (out :: any).background or ui.theme.get("background")
		local alpha = if type(bg) == "string" then string.match(bg, "^#%x%x%x%x%x%x(%x%x)$") else nil
		if alpha then
			(out :: any).background = `{tinted}{alpha}`
		end
	end
	return out
end

return M
