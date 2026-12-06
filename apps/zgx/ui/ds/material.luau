-- How Zeron's surfaces stand: frosted (the window's glass; menus over the
-- platform's frosted material) or opaque (solid colours throughout). One
-- setting for the whole app, kept across launches.
--
-- `material.surface` is the setting (Settings → Appearance's Glass): "theme",
-- "frosted" or "opaque"; `material.frosted` what it comes to, which a switch
-- elsewhere (the palette's) may set, making that the choice. No theme of Zeron's
-- asks for a solid window, so a theme's default is frosted.
-- What draws reads `material.see_through()`: frosted, unless the system
-- asks for no transparency (macOS's Reduce transparency; Windows'
-- Transparency effects off, which the host reports, src/transparency.rs),
-- when every glass turns solid whatever the setting says.

local prefers = require("@self/prefers")

local glass_tint = require("@self/glass_tint")

local M = {}

M.frosted = ui.persist("frosted", true)
M.surface = ui.persist("surface", if M.frosted:peek() then "frosted" else "opaque")
ui.effect(function()
	local on = M.surface:get() ~= "opaque"
	if M.frosted:peek() ~= on then
		M.frosted:set(on)
	end
end)
ui.effect(function()
	local on = M.frosted:get()
	if (M.surface:peek() ~= "opaque") ~= on then
		M.surface:set(if on then "frosted" else "opaque")
	end
end)

M.frost_tint = ui.persist("frost_tint", 0.8)
M.frost_dim = ui.persist("frost_dim_backdrop", true)
M.frost_brightness = ui.persist("frost_backdrop_brightness", 0.3)
M.FROST_TINT_MIN, M.FROST_BRIGHTNESS_MIN = 0.5, 0.1

M.blur = ui.shared("window.blur", nil :: number?)

function M.glass_theme(): { [string]: any }?
	local tint = ui.theme.get("glass.tint")
	if tint == nil then
		return nil
	end
	local own = tostring(tint)
	local kind = ui.theme.kind()
	if not (kind == "light" or kind == "high-contrast-light") then
		local tuned = glass_tint.tuned(own, M.frost_tint:get(), if M.frost_dim:get() then M.frost_brightness:get() else nil)
		own = tuned or own
	end
	local keep = glass_tint.clarity(M.blur:get())
	local out = if keep >= 1 then own else glass_tint.thicker(own, keep)
	return if out and out ~= tostring(tint) then { background = out } else nil
end

function M.solid_theme(): { [string]: any }?
	if M.see_through() then
		return nil
	end
	local out: { [string]: any } = {
		["zeron.island.tint"] = "$zeron.menu.solid",
		["zeron.island.blur"] = 0,
	}
	if ui.theme.get("zeron.solid.secondary") ~= nil then
		out["text.secondary"] = ui.theme.get("zeron.solid.secondary")
		out["text.tertiary"] = ui.theme.get("zeron.solid.tertiary")
	end
	return out
end

local ok, shared = pcall(ui.shared, "system.reduced_transparency", false)
local system_solid: State<boolean>? = if ok then shared :: any else nil

local ok_blur, popups_blur = pcall(ui.shared, "system.popups_blur", true)
local menus_blur: State<boolean>? = if ok_blur then popups_blur :: any else nil

function M.see_through(): boolean
	return M.frosted:get() and not prefers.reduced_transparency:get() and not (system_solid ~= nil and system_solid:get())
end

function M.menus_see_through(): boolean
	return M.see_through() and not (menus_blur ~= nil and menus_blur:get() == false)
end

function M.pick(tint: string, solid: string): () -> string
	return function(): string
		return if M.see_through() then tint else solid
	end
end

return M
