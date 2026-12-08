local ds = require("@ds")
local locale = require("@ds/locale")
local Menu = require("@ds/menu")
local appearance = require("@app/screens/shell/appearance")
local wallpaper = require("@app/screens/settings/wallpaper")
local route = require("@app/screens/shell/route")

local M = {}

local PREVIEW_H = 140
local PAD = ui.raw(8, "the menu rows' inset")

local function picture(): Node
	return ui.div {
		id = "quick-look-picture",
		role = "img",
		label = function(): string
			local image = appearance.image:get()
			return if image then image.name else locale.s("shell.rail.customize_none")
		end,
		w_full = true,
		h = PREVIEW_H,
		relative = true,
		overflow = "hidden",
		rounded = "$radius.lg",
		border = 1,
		border_color = "$border",
		bg = "$zeron.secondary.bg",
		items = "center",
		justify = "center",
		ui.presence(function(): string
			local image = appearance.image:get()
			return if image and not wallpaper.missing() then image.path else ""
		end, function(path: string): Node
			local image = appearance.image:peek()
			if path == "" or not image then
				return ui.div {
					w_full = true,
					h_full = true,
					items = "center",
					justify = "center",
					ui.text { locale.s("shell.rail.customize_none"), color = "$text.tertiary", text_size = "$font.size.sm" },
				}
			end
			return ds.wallpaper.Picture { src = image.path, w = image.w, h = image.h, x = image.x, y = image.y, zoom = image.zoom }
		end, { w_full = true, h_full = true, relative = true, items = "center", justify = "center" }),
	}
end

local function line(label: Message, control: Node): Node
	return ui.row {
		w_full = true,
		gap = "$space.2",
		items = "center",
		ui.text { label, grow = 1, min_w = 0, truncate = true, color = "$text.secondary", text_size = "$font.size.sm" },
		control,
	}
end

local function has_image(): boolean
	return appearance.image:get() ~= nil
end

local function background(): Node
	return Menu.Group {
		heading = locale.t("shell.rail.customize_background"),
		ui.column {
			w_full = true,
			px = PAD,
			pb = PAD,
			gap = "$space.2",
			picture(),
			ui.row {
				gap = "$space.2",
				items = "center",
				flex_wrap = true,
				ds.Button {
					function(): string
						local key = if has_image() then "replace" else "choose"
						return ui.t(`settings.appearance.wallpaper.image.{key}`):get()
					end,
					id = "quick-look-choose",
					tone = "secondary",
					size = "sm",
					on_click = wallpaper.choose,
				},
				ui.show(function(): boolean
					return appearance.folder:get() ~= ""
				end, ds.Button { ui.t("settings.appearance.folder.shuffle"), id = "quick-look-shuffle", tone = "secondary", size = "sm", on_click = wallpaper.shuffle }),
				ui.show(has_image, ds.Button { ui.t("settings.appearance.wallpaper.image.remove"), id = "quick-look-remove", tone = "secondary", size = "sm", on_click = wallpaper.remove }),
			},
			ui.show(function(): boolean
				return wallpaper.problem_text() ~= ""
			end, ui.text { wallpaper.problem_text, color = "$danger", text_size = "$font.size.sm" }),
			ui.show(has_image, line(ui.t("settings.appearance.effect.label"), wallpaper.EffectSelect(appearance.effect))),
			ui.show(has_image, line(ui.t("settings.appearance.chat.label"), ds.Switch { value = appearance.chat_enabled, label = ui.t("settings.appearance.chat.label") })),
			ui.show(function(): boolean
				return has_image() and appearance.chat_enabled:get()
			end, line(
				ui.t("settings.appearance.chat.opacity.label"),
				ds.Slider {
					value = appearance.chat_opacity,
					min = 0,
					max = 1,
					step = 0.01,
					w = 120,
					label = ui.t("settings.appearance.chat.opacity.label"),
					format = function(v: number): string
						return `{math.floor(v * 100 + 0.5)}%`
					end,
				}
			)),
		},
	}
end

local function colors(): Node
	return Menu.Group {
		heading = locale.t("shell.rail.customize_colors"),
		ui.column {
			w_full = true,
			px = PAD,
			pb = PAD,
			gap = "$space.3",
			ds.Segmented {
				id = "quick-look-scheme",
				value = appearance.scheme,
				label = ui.t("settings.appearance.scheme.label"),
				fill = true,
				options = {
					{ value = "system", label = ui.t("settings.appearance.scheme.system") },
					{ value = "light", label = ui.t("settings.appearance.scheme.light") },
					{ value = "dark", label = ui.t("settings.appearance.scheme.dark") },
				},
			},
			ds.AppearancePicker.Accents { value = ds.look.accent },
		},
	}
end

function M.Panel(close: () -> ()): Node
	return ui.column {
		id = "quick-look",
		w_full = true,
		background(),
		Menu.Rule {},
		colors(),
		Menu.Rule {},
		Menu.Group {
			Menu.Row {
				id = "quick-look-more",
				icon = "settings",
				label = locale.t("shell.rail.customize_more"),
				on_click = function()
					close()
					route.settings("appearance")
				end,
			},
		},
	}
end

return M
