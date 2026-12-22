local M = {}

function M.setup()
	ui.theme.tokens { palette = require("@self/palette") }
	-- zgx's own menus, where they still show (a plugin's own fields: a
	-- plugin's VM can't reach the app's host for ds/editor_menu): our menus'
	-- panel tint and row wash, in every theme and template, rather than
	-- zgx's (a saturated highlight). Their rows and panel keep zgx's shape.
	-- The app's own editors draw ds/editor_menu.
	-- (Their glass as the menus' own, ds/glass `menu`, in the popup window's tones: the tint where a
	-- popup's glass shows through, solid where it can't, or opaque.)
	local material = require("@self/material")
	ui.effect(function()
		local through = material.menus_see_through()
		ui.theme.tokens {
			menu = {
				bg = if through then "{zeron.popup.tint}" else "{zeron.popup.solid}",
				hover = "{hover}",
			},
		}
	end)
	ui.theme.tokens {
		zeron = {
			space = { hair = 2, tight = 6, snug = 10 },
			dropdown = { chip = { ink = "{text.secondary}", ink_hover = "{text.primary}", detail = "{text.tertiary}" } },
			inset = {
				gap = 4,
				radius = "{radius.xl}",
				bg = "{surface.raised}",
				edge = "{border.subtle}",
				edge_hover = "{border.strong}",
				framed_edge = "alpha({border.subtle}, 2)",
				framed_bg = "over({zeron.window}, {surface.raised})",
				-- Split chats (screens/shell/split): what lies over a pane
				-- that isn't focused (lighter under the pointer), the focused
				-- one's edge, and where a chat dragged over the panes lands.
				-- (Lighter than it was: a pane's own fill says which is
				-- focused, `active` and `inactive`.)
				dim = "alpha({background}, 0.4)",
				dim_hover = "alpha({background}, 0.2)",
				pane_dim = "alpha({background}, 0.3)",
				focus_edge = "{border.subtle}",
				drop = "alpha({accent}, 0.14)",
				drop_edge = "alpha({accent}, 0.7)",
			},
			panel = { tint = "{zeron.inset.bg}" },
			sidebar = { tint = "{zeron.inset.bg}", solid = "{zeron.inset.bg}" },
			-- Between the items of any list (a menu's rows, a sidebar's pages):
			-- enough that one row's wash (hover, selected) never touches the
			-- next's, no more.
			list = { gap = 2, sidebar_gap = 1 },
			-- An icon button (ds/icon_button): a glyph alone on a square. Three
			-- sizes: a row's corner or a bar's tight controls, a title bar's, a
			-- toolbar's; the glyph at each; and its corner, a button's 8.
			icon_button = {
				sm = 22,
				md = 24,
				lg = 28,
				glyph = { sm = 14, md = 16, lg = 16 },
				radius = "{radius.lg}",
			},
			bar = { hover = "{hover}", pressed = "{pressed}", ink = "{text.secondary}" },
			tab = { w = 112, gap = 3, size = 11.5, selected = "{zeron.selected.flat.bg}", hover = "{hover}" },
			tree = "alpha({text.primary}, 0.12)",
			-- A group's block in the sidebar's list.
			block = { bg = "alpha({text.primary}, 0.045)" },
			title = "alpha({text.primary}, 0.85)",
			edge = "{border.subtle}",
			-- A line between areas (a split, a bar's foot, a table's rows):
			-- the edges' colours, its own so "Borders" can keep it alone.
			divider = { line = "{border}", subtle = "{border.subtle}", strong = "{border.strong}" },
			-- A fill in an edge's colour that is no edge (a switch's track, a
			-- sketch's lines, a split's handle as it lights): every level keeps it.
			faint = "{border.strong}",
			-- What a box drawn by its outline fills with (a step up once
			-- "Borders" takes the outline away).
			outlined = "{surface.base}",
			-- A corner in points where no radius step fits; "Square corners"
			-- takes each to none.
			corner = { ["1"] = 1, ["2"] = 2, ["3"] = 3, ["4"] = 4, ["5"] = 5, ["6"] = 6, ["7"] = 7, ["8"] = 8, ["9"] = 9, ["10"] = 10, ["11"] = 11, ["12"] = 12, ["13"] = 13, ["14"] = 14, ["15"] = 15, ["16"] = 16, ["17"] = 17, ["18"] = 18, ["19"] = 19, ["20"] = 20, ["21"] = 21, ["22"] = 22, ["23"] = 23, ["24"] = 24 },
			highlight = "0 0 0 0 #00000000",
			lift = "{shadow.sm}",
			well = { edge = "{border.subtle}", inset = "0 0 0 0 #00000000" },
			selected = {
				bg = "{selection.item}",
				ring = "{border}",
				highlight = "0 0 0 0 #00000000",
				lift = "0 0 0 0 #00000000",
				flat = { bg = "{selection.item}" },
			},
			menu = {
				tint = "{surface.overlay}",
				solid = "{surface.overlay}",
				shadow = "{shadow.lg}",
				selected = "{zeron.selected.flat.bg}",
				danger = "alpha({danger}, 0.14)",
				row = 28,
				heading = 24,
				glyph = { box = 18, size = 16 },
				width = 232,
				launcher = { width = 440, min_width = 320, tab = 24, time = 40, key = 18 },
				blur = 16,
			},
			-- The browser's overlay in a page.
			browser_overlay = "#2a2a2f",
			-- What stands in a popup window of its own (ds/glass `popup`): frosted
			-- and solid, opaque either way, so its number is the token's.
			popup = {
				tint = "{zeron.menu.solid}",
				solid = "{zeron.menu.solid}",
				selected = "{zeron.menu.selected}",
			},
			-- An island: controls gathered on glass over the page (the title
			-- bar's at the window's top left as the sidebar goes, the sidebar's
			-- rail at its bottom left), one look for both, as Zeron's
			-- (shell.rs `titlebar_island_vertical_geometry`): its corner, its
			-- inset from the window's edges, its padding round its controls,
			-- its controls' size, the gap between them and between their
			-- groups; and its glass.
			island = {
				radius = 12,
				inset = 6,
				pad = 4,
				control = 24,
				gap = 2,
				group = 8,
				tint = "{zeron.menu.tint}",
				blur = 20,
				shadow = "{shadow.sm}",
			},
			composer = {
				tint = "{surface.raised}",
				solid = "{surface.overlay}",
				plan_knob = "{zeron.switch.knob}",
				plan_glow = "0 10 40 -18 alpha({accent}, 0.3)",
				mission = { ring = "0 0 0 3 alpha({accent}, 0.14)", wash = "alpha({accent}, 0.06)", thumb = "over(alpha({accent}, 0.3), {zeron.segmented.thumb})" },
				edge = "{border}",
				shadow = "{shadow.lg}",
				rest = "0 0 0 0 #00000000",
				radius = 26,
				text = 14,
				line = 22,
				caret = "{accent}",
				caret_width = 2,
				chip = {
					h = 40,
					glyph = 18,
					hollow = 2,
					cross = "{pressed}",
					thumb = 56,
					max = 214,
					gap = "{space.2}",
					inset = 16,
					top = 16,
					below = 12,
					bg = "{zeron.secondary.bg}",
					edge = "{border}",
					scrim = "#00000073",
					scrim_ink = "#ffffff",
				},
				tray = {
					tint = "{zeron.composer.tint}",
					solid = "{zeron.composer.solid}",
					edge = "{border}",
					blur = "{zeron.menu.blur}",
					radius = 16,
					step = 16,
					tuck = 18,
					header = 32,
					row = 32,
					body = 216,
				},
				deck = {
					inset = 10,
					tab = 30,
					thumb = "{zeron.menu.selected}",
				},
				option = { h = 36, key = 20, ring = "{accent}" },
				-- Something mentioned in the draft, in type alone (zgx's text
				-- has no inline chips): its trigger greyed as a markdown marker
				-- is, a file's name in the text's own ink and a command's or a
				-- skill's in the accent, both a weight up. And the track that
				-- unrolls from the microphone while dictating.
				token = { trigger = "{text.tertiary}", file = "{text.primary}", action = "{accent}", skill = "{accent}", weight = 500 },
				voice = { h = 28, ink = "{accent}", bg = "{zeron.secondary.bg}" },
			},
			glyph = { stroke = 1.1667 },
			code = { wash = "{zeron.secondary.bg}" },
			editor = {
				size = 13,
				line = 20,
				current = "alpha({text.primary}, 0.03)",
				bracket = "alpha({text.primary}, 0.14)",
				match = "alpha({warning}, 0.16)",
				match_current = "alpha({warning}, 0.55)",
				reveal = "alpha({accent}, 0.22)",
				selection = "alpha({accent}, 0.28)",
				fold = "alpha({text.primary}, 0.08)",
				status = 26,
			},
			match = { ink = "{text.primary}", wash = "alpha({accent}, 0.2)" },
			-- The command palette's card: in the window over its dimmed page
			-- (not over the platform's material, as a menu is), so a denser
			-- glass than a menu's tint over its own blur.
			palette = { tint = "{surface.overlay}", solid = "{zeron.menu.solid}", browse = "{zeron.palette.tint}" },
			-- A transcript, set for reading at length. Prose a step up from
			-- Zeron's 14 on 22: 15 on 24 (a 1.6 leading) reads easier over a
			-- long reply on glass. Headings in three real steps, tight above
			-- what they head; tables a touch smaller than prose; code in Geist
			-- Mono at 13 on 20, which sits at the prose's x-height, and inline
			-- a half point larger, so a `name` in a sentence doesn't shrink.
			-- `measure`: the column, never wider, about 85 characters of prose.
			-- An agent's visual (ds/visual): its six type sizes on the
			-- transcript's scale (`body` the prose's, `xl` and `xxl` its
			-- headings'); and the chart colours after the accent, six fixed
			-- hues of which the five farthest from the accent show
			-- (ds/visual_ink), at a middle step here and at each theme's own
			-- in the themes (brighter on dark, deeper on light).
			visual = {
				text = {
					xs = { size = 12, line = 16 },
					sm = { size = 13, line = 20 },
					body = { size = "{zeron.prose.size}", line = "{zeron.prose.line}" },
					lg = { size = 16, line = 24 },
					xl = { size = "{zeron.prose.h2.size}", line = "{zeron.prose.h2.line}" },
					xxl = { size = "{zeron.prose.h1.size}", line = "{zeron.prose.h1.line}" },
				},
				series = {
					teal = "{palette.teal.500}",
					amber = "{palette.amber.500}",
					rose = "{palette.rose.500}",
					violet = "{palette.violet.500}",
					lime = "{palette.lime.500}",
					sky = "{palette.sky.500}",
				},
			},
			-- A device's own hue (ds/device_mark), on its glyph alone; a Cloud machine's
			-- violet. None is a status hue but plan's violet, which no glyph wears.
			device = {
				pink = "{palette.pink.500}",
				teal = "{palette.teal.500}",
				fuchsia = "{palette.fuchsia.500}",
				violet = "{palette.violet.500}",
			},
			prose = {
				size = 15,
				line = 24,
				h1 = { size = 22, line = 30 },
				h2 = { size = 18, line = 26 },
				h3 = { size = 15, line = 24 },
				small = { size = 14, line = 20 },
				code = {
					size = 13,
					line = 20,
					inline = 13.5,
					bg = "alpha({text.primary}, 0.04)",
					edge = "{border.subtle}",
				},
				measure = 660,
				bubble = { bg = "{zeron.secondary.bg}", radius = 16 },
				thumb = { w = 120, h = 84, radius = 10 },
				picture = {
					w = 660,
					h = 420,
					place = 1.6,
					radius = 12,
					min = 64,
					tall = 0.5,
					wide = 5,
					tray = { inset = 4, row = 300 },
					control = { inset = 6 },
					thumb = { w = 240, h = 160 },
				},
			},
			effort = {
				none = "#8b8b93",
				minimal = "#8a9fa5",
				low = "#7d9bb8",
				medium = "#8d86d8",
				high = "#b47ec2",
				xhigh = "#cda34d",
				max = "#d9845a",
			},
			pr = { open = "{success}", merged = "{accent}", closed = "{danger}", draft = "{text.tertiary}" },
			git = {
				modified = "{warning}",
				added = "{success}",
				untracked = "{success}",
				renamed = "{accent}",
				deleted = "{danger}",
				conflict = "{danger}",
			},
			drop = { scrim = "#00000066" },
			files = {
				guide = "alpha({text.primary}, 0.24)",
				drop = "alpha({accent}, 0.14)",
				checker = "alpha({text.primary}, 0.06)",
				head = 40,
				stack = 48,
				tree = 288,
				view = 360,
				-- Which of a file icon's two drawings shows (its light
				-- theme's, for light; as drawn, for dark).
				light = 1,
				dark = 0,
			},
			status = {
				working = "{info}",
				connecting = "{info}",
				waiting = "{text.tertiary}",
				input = "{accent}",
				approval = "{warning}",
				plan = "{accent}",
				done = "{success}",
				failed = "{danger}",
				limited = "{warning}",
				dot = {
					working = "{info}",
					connecting = "{info}",
					waiting = "{text.tertiary}",
					input = "{accent}",
					approval = "{warning}",
					plan = "{accent}",
					done = "{success}",
					failed = "{danger}",
					limited = "{warning}",
				},
			},
			-- A slider's track: an inset groove; and how strongly its fill
			-- takes the level's colour (its tint and its ring), each theme its
			-- own.
			slider = {
				track = "{surface.sunken}",
				tint = 0.14,
				ring = 0.3,
				rail_top = "#ffffff14",
				rail_foot = "#ffffff0d",
				rail_edge = "#ffffff17",
				rail_inset = "0 1 0 0 #ffffff12",
				rail_drop = "0 1 2 0 #00000029",
				thumb_edge = "#0000001f",
				thumb_drop = "0 1 2 0 #00000038",
				thumb_light = "0 1 0 0 #ffffffcc",
				press = "0 2 8 0 #0000001f",
				accent_wash = "alpha({accent}, 0.16)",
				warning_wash = "alpha({warning}, 0.18)",
				stop_on = "#ffffff66",
				stop_off = "#ededef47",
			},
			-- A segmented control's thumb.
			segmented = { thumb = "{zeron.selected.flat.bg}" },
			switch = {
				track = "{surface.sunken}",
				on = "{accent}",
				knob = "#ffffff",
				knob_lift = "{shadow.sm}",
			},
			primary = { bg = "{text.primary}", hover = "{text.primary}", active = "{text.primary}", text = "{background}" },
			secondary = { bg = "{hover}", hover = "{pressed}", active = "{pressed}" },
			accent = { active = "{accent.hover}" },
			destructive = { bg = "{danger}", hover = "{danger}", active = "{danger}", text = "#ffffff" },
			focus = { ring = "{focus.ring}", width = 2, offset = 1, error = "alpha({danger}, 0.5)" },
			disabled = 0.4,
			field = {
				bg = "{surface.sunken}",
				hover = "{surface.sunken}",
				edge = "{border}",
				edge_hover = "{border.strong}",
				edge_focus = "alpha({accent}, 0.7)",
				edge_error = "alpha({danger}, 0.7)",
				placeholder = "{text.tertiary}",
				glass = "{zeron.field.bg}",
				glass_hover = "{zeron.field.hover}",
				line = 20,
			},
			check = { bg = "{zeron.field.bg}", edge = "{border.strong}", on = "{accent}", mark = "{accent.text}" },
			tone = {
				neutral = { ink = "{text.secondary}", wash = "{zeron.secondary.bg}", edge = "{border}" },
				accent = { ink = "{accent}", wash = "alpha({accent}, 0.14)", edge = "alpha({accent}, 0.3)" },
				info = { ink = "{info}", wash = "alpha({info}, 0.12)", edge = "alpha({info}, 0.28)" },
				success = { ink = "{success}", wash = "alpha({success}, 0.12)", edge = "alpha({success}, 0.28)" },
				warning = { ink = "{warning}", wash = "alpha({warning}, 0.12)", edge = "alpha({warning}, 0.28)" },
				danger = { ink = "{danger}", wash = "alpha({danger}, 0.12)", edge = "alpha({danger}, 0.28)" },
			},
			badge = { wash = 0.12, ink = 0.9, lit = { wash = 0.22, ink = 1 } },
			review = { approved = "{success}", changes = "{danger}", commented = "{text.secondary}", pending = "{warning}" },
			-- A review finding's Risk: the danger hue muted under a Bug's (gpui's `severity_colors`).
			finding = { risk = { ink = "alpha({danger}, 0.6)", wash = "alpha({danger}, 0.08)" } },
			-- gpui's transcript chips: a question's fill (ink 0.045), an error's borderless red wash.
			chip = { bg = "alpha({text.primary}, 0.045)", alert = "alpha({danger}, 0.1)" },
			tab = { working = "#2b7fff" },
			-- Checks on a commit: passing, failing, running.
			checks = { passing = "{success}", failing = "{danger}", running = "{warning}" },
			diff = {
				added = "{success}",
				removed = "{danger}",
				comment_wash = "alpha({accent}, 0.14)",
				sticky = { tint = "alpha({background}, 0.12)", solid = "{popover.bg}", blur = 24 },
			},
			dialog = {
				tint = "{surface.overlay}",
				solid = "{zeron.menu.solid}",
				shadow = "{shadow.lg}",
				stage = "0 0 0 0 #00000000",
				radius = 16,
				scrim = "{backdrop}",
				sm = 380,
				md = 460,
				lg = 560,
				sheet = 400,
			},
			toast = { width = 340 },
			lightbox = { inset = 40, foot = 72, island_inset = 16, blur = 24, scrim = "{backdrop}", shadow = "{zeron.dialog.stage}" },
			settings = {
				measure = 720,
				row = 52,
				control = 240,
				card = "{surface.base}",
				tint = "{zeron.settings.card}",
				note = "{zeron.settings.card}",
				comment = "{zeron.settings.card}",
				edge = "{border.subtle}",
				rule = "{border.subtle}",
			},
			hero = { measure = 440 },
			form = { measure = 360, list = 480 },
			option = { bg = "{surface.base}", edge = "{border}", ring = "{accent}" },
			display = { size = 40, line = 46 },
			window = "{surface.base}",
			wall = {
				scrim = "alpha({zeron.window}, 0)",
				veil = "alpha({zeron.window}, 0.56)",
				shadow = "{zeron.card.shadow}",
			},
			card = {
				paper = "#f1efe8",
				ink = "#161616",
				muted = "#55534e",
				faint = "#9a978e",
				violet = "#5a46c8",
				rule = "#16161633",
				light = "#ffffff",
				pill = "#16161680",
				edge = "#0000001f",
				caption = "{text.tertiary}",
				mono = "{font.mono}",
				size = { name = 34, tagline = 12, number = 12, mark = 16, tag = 11, caption = 11, badge = 10 },
				shadow = "0 24 48 0 #0000004d",
				radius = 16,
				glow = 0.5,
			},
			mark = { bg = "#ffffff", border = "#ffffffcc" },
			scene = {
				words = "#ffffff",
				pill = {
					tint = "#ffffff",
					hover = "#ededed",
					active = "#e2e2e2",
					edge = "#ffffff",
					ink = "#0a0a0a",
					blur = 18,
				},
			},
			syntax = {
				text = "{text.primary}",
				keyword = "{accent}",
				string = "{success}",
				escape = "{warning}",
				regex = "{info}",
				number = "{warning}",
				constant = "{warning}",
				comment = "{text.tertiary}",
				["function"] = "{info}",
				macro = "{accent}",
				type = "{info}",
				variable = "{danger}",
				property = "{text.primary}",
				attribute = "{warning}",
				label = "{danger}",
				operator = "{text.secondary}",
				punctuation = "{text.tertiary}",
				tag = "{danger}",
				heading = "{accent}",
				link = "{info}",
				url = "{text.tertiary}",
				emphasis = "{text.primary}",
				strong = "{text.primary}",
				quote = "{text.secondary}",
				inserted = "{success}",
				deleted = "{danger}",
				hunk = "{accent}",
				meta = "{text.secondary}",
			},
			-- gpui's inks for What's New's visuals (screens/shell/whats_new_visuals), in standard terms.
			whats_new = {
				frame = "alpha({text.primary}, 0.04)",
				block = "alpha({text.primary}, 0.045)",
				wash_06 = "alpha({text.primary}, 0.06)",
				wash_08 = "alpha({text.primary}, 0.08)",
				wash_10 = "alpha({text.primary}, 0.1)",
				accent_wash = "alpha({accent}, 0.12)",
				accent_edge = "alpha({accent}, 0.8)",
				success_line = "alpha({success}, 0.8)",
				working = "{zeron.tab.working}",
				done = "#00bc7d",
				track = "alpha({zeron.whats_new.working}, 0.25)",
				raised = "{surface.overlay}",
				split = { fill = "{popover.bg}", rule = "alpha({text.primary}, 0.15)" },
			},
		},
	}
	ui.theme.tokens {
		zeron = {
			prose = {
				marker = "{text.tertiary}",
				quote_rail = "{border.strong}",
				code_wash = "{zeron.code.wash}",
			},
			accented = {
				ink = "{accent}",
				find = "alpha({accent}, 0.18)",
				find_current = "alpha({accent}, 0.45)",
				rail = "alpha({accent}, 0.6)",
				code_wash = "alpha({accent}, 0.12)",
			},
		},
	}
	ui.effect(function()
		local kind = ui.theme.kind()
		local dark = not (kind == "light" or kind == "high-contrast-light")
		local glass = material.see_through()
		local well = if dark then "#000000" else "#ffffff"
		ui.theme.tokens {
			zeron = {
				chip = {
					bg = if dark then "#ffffff17" else "#00000017",
					well = well .. (if glass then "52" else "29"),
					glyph = "{text.secondary}",
				},
				diff_bg = well,
				message_rail = {
					tick = if dark then "#ffffff29" else "#00000029",
					lit = "alpha({text.primary}, 0.8)",
				},
			},
		}
	end)
	ui.theme.load("ds/themes/zeron-dark.json")
	ui.theme.load("ds/themes/zeron-light.json")
	local palettes = require("@self/palettes")
	local ok, own = pcall(require, "@app/theme")
	if ok then
		ui.effect(function()
			palettes.wear(palettes.slots(own), palettes.template_tokens(own))
		end)
	else
		palettes.wear(nil)
	end
	ui.theme.follow_system(palettes.scheme)
	ui.effect(function()
		local kind = ui.theme.kind()
		local dark = not (kind == "light" or kind == "high-contrast-light")
		ui.theme.tokens {
			zeron = {
				composer = {
					accent_wash = if dark then "alpha({accent}, 0.45)" else "alpha({accent}, 0.1)",
					faint = if dark then "#858589" else "#797980",
				},
				-- gpui's file badge on a tool's row: its plate, and the well its icon sits on (`file_icons::well_bg`).
				tool_badge = {
					bg = "alpha({text.primary}, 0.06)",
					hover = "alpha({text.primary}, 0.1)",
					well = if dark then "#00000029" else "#ffffff29",
				},
				-- (gpui's surface_card and card_fill: the Home panel under a new chat's composer, and its widgets.)
				home = {
					panel = if dark then "#111111" else "#ffffff",
					card = if dark then "#ffffff0b" else "#00000000",
					answer = "alpha({accent}, 0.12)",
					answer_hover = "alpha({accent}, 0.18)",
					bar = "alpha({accent}, 0.7)",
					choice_edge = "alpha({text.primary}, 0.24)",
				},
				reference = {
					skill = if dark then "#c4b4ff" else "#7f22fe",
					skill_fill = if dark then "#c4b4ff29" else "#7f22fe29",
					command = "{accent}",
					command_fill = "alpha({accent}, 0.16)",
					working = "#2b7fff",
					needs = if dark then "#a3b3ff" else "#4f39f6",
					done = "#00bc7d",
				},
				inset = {
					-- (Lifted by its edge, not its tone: Zeron's, 13 on 17 dark, 255 on 245 light.)
					bg = if dark then "{zeron.window}" else "over({zeron.window}, {surface.raised})",
					framed_bg = if dark then "{zeron.window}" else "over({zeron.window}, {surface.raised})",
					-- A pane with focus a touch brighter than the cards round it.
					active = if dark then "alpha({text.primary}, 0.06)" else "alpha({background}, 0.85)",
					inactive = if dark then "alpha({text.primary}, 0.035)" else "alpha({background}, 0.55)",
					dim = "#00000000",
					dim_hover = "#00000000",
					pane_dim = "#00000000",
				},
			},
		}
	end)
	local control = require("@self/control")
	local ok, corner = pcall(ui.shared, "window.corner_radius", nil :: number?)
	if ok then
		ui.effect(function()
			local radius = (corner :: any):get()
			if type(radius) ~= "number" then
				return
			end
			local gap = (ui.theme.get("zeron.inset.gap") :: number?) or 4
			local card = math.max(0, radius - gap)
			ui.theme.tokens {
				zeron = {
					inset = { radius = card, inner_radius = math.max(0, card - 1) },
				},
			}
		end)
	end
	ui.effect(function()
		local chip = control.nest("$zeron.composer.radius", 1, "$zeron.composer.chip.inset")
		local option = control.nest("$zeron.composer.radius", 1, control.nest("$zeron.composer.chip.inset", 8))
		local tray_row = control.nest("$zeron.composer.tray.radius", 1, "$space.1")
		ui.theme.tokens {
			zeron = {
				menu = { row_radius = control.nest("$radius.lg", 1, "$space.1") },
				inset = { inner_radius = control.nest("$zeron.inset.radius", 1) },
				tag = { remove_radius = control.nest("$radius.md", 3) },
				composer = {
					chip = { radius = chip },
					option = { radius = option, key_radius = control.nest(option, "$space.2") },
					tray = { row_radius = tray_row, thumb_radius = control.nest(tray_row, "$space.1") },
				},
			},
		}
	end)
end

return M
