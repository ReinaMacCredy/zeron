-- The main window's page, beside the sidebar: where the route is (a new chat over its wallpaper, a session, settings), the window's one composer over it, travelli

local ds = require("@ds")
local motion = require("@ds/motion")
local seam = require("@ds/seam")
local locale = require("@ds/locale")
local route = require("@app/screens/shell/route")
local shell_view = require("@app/screens/shell/view")
local fit = require("@app/screens/shell/fit")
local sessions = require("@account/sessions")
local appearance = require("@app/screens/shell/appearance")
local art = require("@app/screens/shell/art")
local frame = require("@app/screens/shell/frame")
local boundary = require("@app/screens/shell/boundary")
local splits = require("@app/screens/shell/split")
local SplitCards = require("@app/screens/shell/split_cards")

-- A pane zoomed in or out: Zeron's WidthTween::panel, apart from the panel's other steps.
local ZOOM_EASE = motion.EASE
local function zoom_ms(distance: number): number
	return math.clamp(180 * math.sqrt(math.abs(distance) / 256), 180, 240)
end
local session_tabs = require("@app/screens/shell/session_tabs")
local swipe = require("@app/screens/shell/swipe")
local top_bar = require("@app/screens/shell/top_bar")
local refocus = require("@app/screens/shell/refocus")
local switcher = require("@app/screens/shell/switcher")
local lanes = require("@app/screens/chat/lanes")
local LaneTab = require("@app/screens/chat/lane_tab")
local chat_shared = require("@app/screens/chat/shared")
local DropOverlay = require("@ds/drop_overlay")
local composer_surface = require("@ds/composer_surface")
local Dock = require("@app/screens/chat/dock")
local control = require("@ds/control")
local Glass = require("@ds/glass")

export type Props = {
	files: State<boolean>,
	width: () -> number,
}

local TITLE_H = 38
local TOP_BAR = 42
local WINDOW_EDGE = 5
local SIDEBAR_GAP = 5
local EXPAND = 24
local TITLE_RIGHT = 64
local TITLE_ROW_PAD = 10
local FILES_MIN, FILES_W = fit.RIGHT_PANE_MIN, 660
local INSET = (ui.theme.get("zeron.inset.gap") :: number?) or 4
local CLOSE = 22
local SEAM_H = 20
local CARD_LIFT = { y = 6, blur = 20, color = "#00000059" }
-- Whether the panel's tabs show in groups (screens/panel sets it).
-- How far up from a split pane's foot a click is on its composer.
local COMPOSER_ROOM = 130
fit.page_holds(function(): number
	return fit.floor_of(splits.across:get(), splits.GAP)
end)

return function(props: Props): Node
	local box = ui.ref()
	local px, py = art.px, art.py
	-- (The chat route: held while settings shows over the window, so what
	-- this page shows stays as it was, scroll and all, under it.)
	local function home(): boolean
		return route.chat:get().name == "home"
	end
	local function in_session(): boolean
		return route.chat:get().name == "session"
	end
	local function on_plugin(): boolean
		return route.current:get().name == "plugin"
	end

	local view = ui.presence(function(): string
		if route.chat:get().name == "plugin" then
			return "none"
		end
		return if in_session() then "session" else "home"
	end, function(kind: string): Node
		if kind == "none" then
			return ui.div {}
		end
		if kind == "session" then
			-- (Arriving from a new chat, it comes in under the composer on its way down, rising 8: gpui's transcript.)
			return ui.div {
				w_full = true,
				h_full = true,
				opacity = function(): number
					return composer_surface.thread:get()
				end,
				y = function(): number
					return 8 * (1 - composer_surface.thread:get())
				end,
				boundary.screen(boundary.named("shell.boundary.screen.session_page"), "@app/screens/chat", function(chat): Node
					return chat.Session()
				end),
			}
		end
		return boundary.screen(boundary.named("shell.boundary.screen.new_chat_page"), "@app/screens/chat", function(chat): Node
			return chat.Home()
		end)
	end, { w_full = true, h_full = true, exit = motion.transition({ opacity = 0, duration = 110 }) })

	local members = ui.computed(function(): { string }
		local list = splits.members:get()
		if #list > 0 then
			return list
		end
		local f = splits.focused:get()
		return if f then { f } else {}
	end)
	local grouped_now = ui.computed(function(): boolean
		return #members:get() >= 2
	end)
	local function grouped(): boolean
		return grouped_now:get()
	end
	local function paged(): boolean
		return not grouped() or splits.focused:get() == splits.NEW
	end
	local split_ref = ui.ref()
	-- Where a chat's card stands in the page (alone, all of it).
	local function box_of(id: string?): any
		local b = if id then splits.shown_frames:get()[id] else nil
		return b or splits.WHOLE
	end
	local function at_top_left(id: string?): boolean
		return splits.top_left(box_of(id))
	end
	local function at_top_right(id: string?): boolean
		return splits.top_right(box_of(id))
	end
	local panel_open: () -> boolean = function(): boolean
		return false
	end
	local panel_beside: () -> number = function(): number
		return 0
	end
	local function close_right(id: string?): number
		return 8
	end

	-- (A plugin's wallpaper stands in the card's picture, window-sized: where the pointer is, of that; only while a plugin's wallpaper reads it.)
	local pane: ContainerProps = {
		on_pointer_move = function(e: any)
			if home() and string.find(appearance.showing:peek(), "^plugin:") ~= nil then
				local win = art.window:peek()
				px:set(math.clamp(e.x / math.max(win.w, 1), 0, 1))
				py:set(math.clamp(e.y / math.max(win.h, 1), 0, 1))
			end
		end,
		on_hover = function(inside: boolean)
			if not inside then
				px:set(0.5)
				py:set(0.5)
			end
		end,
	}
	pane.ref = box
	pane.id = "shell-page"
	pane.on_key = function(): boolean
		local typing: any = boundary.load("@app/screens/chat/typing")
		if typing then
			typing.through_control(true)
		end
		return false
	end
	pane.hook = "shell.page"
	pane.min_w = 0
	pane.overflow = "hidden"
	splits.place(pane, function(): any
		return if grouped() then box_of(splits.focused:get()) else splits.WHOLE
	end)
	-- (The card behind it is screens/shell/frame's. In a split, every chat's
	-- transcript is its pane's own (each kept as the focus moves, so none is
	-- made again and none moves): this is only the frame of the window's
	-- composer, at the focused pane's foot, over that pane's card, letting the
	-- pointer through to it but for the composer.)
	-- (Its foot follows the card's. Its head is the bar's foot, square.)
	pane.rounded = "$zeron.inset.radius"
	pane.rounded_tl = 0
	pane.rounded_tr = 0
	-- (Its edge's room; the edge itself is the card's.)
	pane.border = 1
	pane.border_color = "#00000000"
	pane.pointer_events = function(): any
		return if paged() then "auto" else "none"
	end
	ui.effect(function()
		local on = home() and not on_plugin() and appearance.showing:get() ~= "none"
		if art.showing:peek() ~= on then
			art.showing:set(on)
		end
	end)
	table.insert(pane, ui.column {
		absolute = true,
		left = 0,
		right = 0,
		pointer_events = function(): any
			return if paged() then "auto" else "none"
		end,
		top = 0,
		bottom = 0,
		opacity = function(): number
			return if on_plugin() then 0 else 1
		end,
		-- (In a split, the panes show the chats: the chat page isn't made.)
		ui.show(paged, view),
	})
	local chat_store = require("@app/screens/chat/store")
	ui.effect(function()
		local key = if paged() then "page" else `lane.split-{splits.focused:get()}`
		if chat_shared.at_foot:peek() ~= key then
			chat_shared.at_foot:set(key)
		end
	end)
	ui.effect(function()
		if not paged() then
			chat_store.open(splits.focused:get())
		end
	end)
	-- A plugin's page ("pages.add"; screens/plugins lists them in the
	-- sidebar): a page of its own, on the window's material as any page is;
	-- the chat's stays as it was under it, unseen (`on_plugin`). Its plugin
	-- fills it by selector (`.plugin-page`); until then, or with its plugin
	-- off, a quiet word. What's around it gives the page.
	local function plugin_page(key: string): Node
		local plugin, page = string.match(key, "^([^/]*)/(.*)$")
		if plugin == "zeron" and (page == "tasks" or page == "inbox" or page == "skills" or page == "bots") then
			return boundary.screen(boundary.named(`shell.boundary.screen.{page}`), `@app/screens/{page}`, function(screen): Node
				return screen.Page()
			end)
		end
		local listed: any = nil
		for _, p in (ui.shared("plugins.pages", {} :: { any }):peek() or {}) :: { any } do
			if p.plugin == plugin and p.id == page then
				listed = p
			end
		end
		local title = if listed then listed.title else "Plugin"
		return ui.column {
			w_full = true,
			h_full = true,
			-- (The page, and its panel: what its plugin opens tabs in.)
			provide = { page = { id = page, title = title }, panel = { page = { plugin = plugin, id = page } } },
			ui.column {
				class = `plugin-page plugin-{plugin}`,
				w_full = true,
				h_full = true,
				ds.EmptyState {
					icon = "widget",
					size = "sm",
					fill = true,
					-- (Unlisted, a plugin's word for it: the plugin's own context
					-- keeps the English.)
					title = if listed then title else function(): string
						return locale.s("shell.page.plugin")
					end,
					body = ui.t("shell.page.plugin_off") :: any,
				},
			},
		}
	end
	table.insert(
		pane,
		ui.show(
			function(): boolean
				return route.current:get().name == "plugin"
			end,
			ui.column {
				id = "plugin-page-area",
				absolute = true,
				left = 0,
				right = 0,
				top = TITLE_H - INSET,
				bottom = 0,
				ui.presence(function(): string
					local c = route.current:get()
					return `{c.plugin or ""}/{c.page or ""}`
				end, plugin_page, { w_full = true, h_full = true }),
			}
		)
	)
	-- The one composer, over whatever shows (it hides itself on settings).
	local chat_screen = boundary.load("@app/screens/chat")
	if chat_screen and chat_screen.Composer then
		table.insert(pane, boundary.screen(boundary.named("shell.boundary.screen.composer"), "@app/screens/chat", function(c): Node
			return c.Composer()
		end, { pass = true }))
	end
	local float_ok, DeviceFloat = pcall(function(): any
		return (require :: any)("@app/screens/device/float")
	end)
	if float_ok and DeviceFloat then
		table.insert(pane, ui.div {
			absolute = true,
			left = 0,
			right = 0,
			top = ui.raw(TITLE_H - INSET, "under the session's header, as gpui's float starts below the title bar"),
			bottom = 0,
			pointer_events = "none",
			DeviceFloat.View {
				chat = function(): string?
					local s = route.session:get()
					return if s then s.id else nil
				end,
				shown = function(): boolean
					return route.current:get().name == "session" and not shell_view.expanded:get()
				end,
			},
		})
	end
	-- Where plugins put something over the page (a banner, a tour).
	table.insert(pane, ui.div {}) --PERFOFF
	-- A session's name on the title line, as the shipping app has it: its
	-- agent's mark and its title, 16 in from the page's edge (past the
	-- bar's controls while the sidebar is collapsed), on the line the bar's
	-- controls centre on. Under the strip that moves the window: it takes
	-- no press of its own.
	-- (Looked for once a change, and what the line shows of it each its
	-- own: the title's bindings wake when the title changes, not whenever
	-- any session does.)
	local open_chat = ui.computed(function(): sessions.Chat?
		local s = route.session:get()
		if not s then
			return nil
		end
		for _, c in sessions.now:get().chats do
			if c.id == s.id then
				return c
			end
		end
		for _, c in sessions.now:get().archived or {} do
			if c.id == s.id then
				return c
			end
		end
		return nil
	end)
	local has_chat = ui.computed(function(): boolean
		return open_chat:get() ~= nil
	end)
	local chat_title = ui.computed(function(): string
		local c = open_chat:get()
		return if c then c.title else ""
	end)
	local inset = (ui.theme.get("space.4") :: number?) or 16
	local function title_left(id: string?, full: boolean?, tracked: boolean?): number
		return inset
	end
	local function full_screen_shift(id: string?, full: boolean?, tracked: boolean?): number
		return title_left(id, full, tracked) - title_left(id, false, tracked)
	end
	local header_ref = ui.ref()
	ds.TitleBar.follow(header_ref, {
		x = function(full: boolean): number
			return full_screen_shift(splits.focused:get(), full)
		end,
	}, motion.sidebar)
	local function head_preview(id: string?, card: any): Node
		local el = if card then card:peek() else nil
		local cw, ch = if el then el.width or 0 else 0, if el then el.height or 0 else 0
		local w = math.clamp(math.floor(cw * 0.22), 140, 320)
		local h = if cw > 0 then math.floor(w * ch / cw) else 90
		if h > 220 then
			w, h = math.floor(w * 220 / h), 220
		end
		local picture: string? = if el then el:snapshot(math.ceil(w * 2)) else nil
		local title = ""
		for _, c in sessions.now:peek().chats do
			if c.id == id then
				title = c.title
			end
		end
		local card_props: { [any]: any } = {
			w = w,
			h = h,
			overflow = "hidden",
			items = "center",
			justify = "center",
			px = "$space.3",
			color = "$text.primary",
			if picture
				then ui.image { src = picture, absolute = true, left = 0, top = 0, w = w, h = h, fit = "cover" }
				else ds.FadeText { title, min_w = 0, text_size = "$font.size.sm", weight = "$font.weight.medium" },
		}
		Glass.style(card_props, "menu")
		card_props.rounded = "$radius.md"
		return ui.row(card_props)
	end
	local function pane_grip(chat: () -> string?, near: () -> boolean, card: any): Node
		local held = ui.use_state(false)
		local function show(): boolean
			if splits.dragging:get() then
				return held:get()
			end
			return near()
		end
		local face: { [any]: any } = Glass.fill {
			class = "pane-grip",
			w = 26,
			h = 16,
			items = "center",
			justify = "center",
			color = "$text.secondary",
			rounded = "$radius.md",
			pointer_events = "auto",
			cursor = function(): string
				return if held:get() then "grabbing" else "grab"
			end,
			opacity = ui.tween(ui.computed(function(): number
				return if show() then 1 else 0
			end), { duration = 160 }),
			on_drag = function(): any
				local id = chat()
				if not id then
					return nil
				end
				held:set(true)
				splits.dragging:set(true)
				splits.carried:set(id)
				return { split_pane = id, session = id }
			end,
			drag_preview = function(): Node
				return head_preview(chat(), card)
			end,
			drag_preview_anchor = { 0.5, 0 },
			drag_preview_offset = { 0, 18 },
			on_drag_end = function()
				held:set(false)
				splits.dragging:set(false)
				splits.carried:set("")
			end,
			ds.Icon { name = "grip-horizontal", size = (ui.theme.get("zeron.menu.glyph.size") :: number?) or 16 },
		}
		return ui.row {
			absolute = true,
			top = ui.raw(6, "off the card's top"),
			left = 0,
			right = 0,
			justify = "center",
			pointer_events = "none",
			hidden = function(): boolean
				return not show()
			end,
			ui.column(face),
		}
	end
	local NEAR_TOP = 32
	local function tracks_near(props: { [any]: any }, near: any)
		local was_move = props.on_pointer_move
		props.on_pointer_move = function(e: any)
			if was_move then
				was_move(e)
			end
			local now = e.local_y < NEAR_TOP
			if near:peek() ~= now then
				near:set(now)
			end
		end
		local was = props.on_hover
		props.on_hover = function(inside: boolean)
			if was then
				was(inside)
			end
			if not inside then
				near:set(false)
			end
		end
	end
	local lone_near = ui.use_state(false)
	tracks_near(pane, lone_near)
	table.insert(pane, ui.show(function(): boolean
		return has_chat:get() and not on_plugin() and not grouped()
	end, pane_grip(function(): string?
		local s = route.session:peek()
		return if s then s.id else nil
	end, function(): boolean
		return lone_near:get()
	end, box)))
	table.insert(
		pane,
		ui.show(
			function(): boolean
				return has_chat:get() and not on_plugin() and not grouped()
			end,
			ui.row {
				id = "session-header",
				provide = {
					session = ui.computed(function(): string?
						local s = route.session:get()
						return if s then s.id else nil
					end),
				},
				absolute = true,
				top = 0,
				h = Dock.head(),
				ref = header_ref,
				left = motion.tween(ui.computed(function(): number
					return title_left(splits.focused:get(), false, true)
				end), motion.sidebar),
				x = full_screen_shift(splits.focused:peek(), ds.TitleBar.full_screen_now(), false),
				right = function(): number
					if grouped() then
						return ui.raw(close_right(splits.focused:get()) + CLOSE + 6, "its pane's × at its right")
					end
					return ui.raw(TITLE_RIGHT - TITLE_ROW_PAD + ds.TitleBar.actions_right(), "the title bar's controls at the right, and their room")
				end,
				gap = "$zeron.space.tight",
				items = "center",
				pointer_events = "none",
				ui.row {
					id = "page-title",
					hidden = true,
					ds.FadeText {
						function(): string
							return chat_title:get()
						end,
						text_size = "$font.size.sm",
					},
				},
			}
		)
	)
	-- A session's files, beside it: its card growing in from the window's
	-- edge as the toggle opens them, what's in it standing still at its own width as the card's edge
	-- uncovers it (nothing re-lays out on the way).
	-- Its docked tree's room while the window's fit shows Zeron's Files:
	-- the tree's own width, so that as the tree goes to float over the file
	-- the panel narrows by just that, and the file stays where it was.
	local TREE = fit.TREE
	local files_w = ui.persist("shell_files_width", FILES_W)
	-- Whether a width was chosen (its edge dragged, or keyed): from then on
	-- it opens at that width (closed and opened again, another chat's panel,
	-- a relaunch), the fit narrowing it only as it must. Until then each
	-- opening splits, and it keeps to its share as the window is resized.
	local chosen = ui.persist("shell_panel_width_chosen", false)
	local from_x, from_w, resizing = 0, 0, false
	local drag_held = ui.use_state(nil :: { w: number }?)
	local edge_over = ui.use_state(false)
	local edge_drag = seam.drag()
	local stepping = ui.use_state(false)
	local shown = ui.computed(function(): boolean
		return props.files:get() and (in_session() or on_plugin() or home()) and fit.current:get().right
	end)
	local function sidebar_settled(): number
		local f = fit.current:get()
		return if f.sidebar and not shell_view.collapsed:get() then f.sidebar_limit else 0
	end
	local function tree_part(): number
		return if fit.current:get().files then TREE else 0
	end
	local function less_gaps(v: number, sd: number): number
		-- (Folded, our rail stands before the page: the gap between cards, as the row's `pl` has it.)
		local before = if sd > 0 then SIDEBAR_GAP + INSET else INSET
		return v - before - INSET - WINDOW_EDGE
	end
	local row_ref = ui.ref()
	local function expanded(): boolean
		return shown:get() and shell_view.expanded:get()
	end
	ui.effect(function()
		if (not shown:get() or expanded()) and (resizing or drag_held:peek() ~= nil) then
			resizing = false
			drag_held:set(nil)
		end
	end)
	local function reserve(): number
		return if on_plugin() then 0 else TREE
	end
	local right_w = ui.state("shell_panel_right_now", math.max(files_w:peek() - reserve(), 0))
	local function right_pref(): number
		return math.max(files_w:get() - reserve(), 0)
	end
	local alloc = { vw = fit.viewport:peek(), side = sidebar_settled(), tree = tree_part(), pref = right_pref(), floor = fit.page_floor:peek() }
	ui.effect(function()
		local vw, side, tree, pref, floor = fit.viewport:get(), sidebar_settled(), tree_part(), right_pref(), fit.page_floor:get()
		local was = alloc
		alloc = { vw = vw, side = side, tree = tree, pref = pref, floor = floor }
		if vw <= 0 or not shown:get() then
			return
		end
		local allowed = fit.panel_room(vw, side, tree, floor)
		local r = right_w:peek()
		local function share(v: number, sd: number): number
			return fit.content_split(math.max(less_gaps(v, sd) - sd - reserve(), 0), floor)
		end
		if pref ~= was.pref then
			-- Split or dragged: what it would take, as far as there's room.
			r = math.min(pref, allowed)
		elseif not chosen:peek() and floor <= fit.CHAT_PANEL_MIN and floor == was.floor and vw ~= was.vw then
			local by = share(vw, side) - share(was.vw, was.side)
			r = math.min(r + by, allowed)
			local moved_pref = math.max(pref + by, 0)
			if moved_pref ~= pref then
				alloc.pref = moved_pref
				files_w:set(reserve() + moved_pref)
			end
		elseif r > allowed then
			r = if floor > fit.CHAT_PANEL_MIN and vw < was.vw
				then math.max(math.min(allowed, r - (was.vw - vw)), fit.RIGHT_PANE_MIN - tree)
				else allowed
		elseif floor > fit.CHAT_PANEL_MIN then
			local least = fit.RIGHT_PANE_MIN - tree
			if floor > was.floor then
				r = least
			elseif vw < was.vw then
				r = math.max(r - (was.vw - vw), least)
			end
		elseif vw > was.vw and r < pref then
			local was_allowed = fit.panel_room(was.vw, was.side, was.tree, was.floor)
			if r >= was_allowed - 0.5 then
				r = math.min(pref, allowed)
			end
		elseif (side < was.side or floor < was.floor) and r < pref then
			r = math.min(pref, allowed)
		end
		r = math.max(r, math.min(fit.RIGHT_PANE_MIN - tree, allowed))
		r = math.max(r, 0)
		if r ~= right_w:peek() then
			right_w:set(r)
		end
	end)
	local function resplit()
		local vw = fit.viewport:peek()
		if vw <= 0 then
			return
		end
		local r = math.max(fit.RIGHT_PANE_MIN - tree_part(), 0)
		local floor = fit.page_floor:peek()
		if floor <= fit.CHAT_PANEL_MIN then
			local side, keep = sidebar_settled(), reserve()
			local part = fit.content_split(math.max(less_gaps(vw, side) - side - keep, 0), floor)
			files_w:set(keep + part)
			r = math.min(part, fit.panel_room(vw, side, tree_part(), floor))
		end
		if r ~= right_w:peek() then
			right_w:set(r)
		end
	end
	-- It opens at its share, unless a width was chosen (its edge dragged):
	-- then at that width, however it comes back (its toggle, another chat's
	-- panel shown, the fit hiding it for room and bringing it back). (The
	-- sidebar folding or coming back leaves its width alone: the chat takes
	-- all the sidebar gives, and the panel gives way only as it must, above.)
	local was_on = shown:peek()
	ui.effect(function()
		local on = shown:get()
		local changed = on ~= was_on
		was_on = on
		local vw = fit.viewport:peek()
		if changed and on and not shell_view.expanded:peek() and vw > 0 then
			local side = sidebar_settled()
			if fit.page_floor:peek() > fit.CHAT_PANEL_MIN or not chosen:peek() then
				resplit()
			else
				local allowed = fit.panel_room(vw, side, tree_part(), fit.page_floor:peek())
				local r = math.max(math.min(math.max(right_pref(), fit.RIGHT_PANE_MIN - tree_part()), allowed), 0)
				if r ~= right_w:peek() then
					right_w:set(r)
				end
			end
		end
	end)
	local resets = shell_view.seam_reset:peek()
	ui.effect(function()
		local n = shell_view.seam_reset:get()
		if n == resets then
			return
		end
		resets = n
		if not shown:peek() or shell_view.expanded:peek() then
			return
		end
		if chosen:peek() then
			chosen:set(false)
		end
		resplit()
	end)
	local held_rest: number? = nil
	local rest_w = ui.computed(function(): number
		if shown:get() then
			local r = tree_part() + right_w:get()
			held_rest = r
			return r
		end
		return held_rest or files_w:get()
	end)
	local function target(): number
		if expanded() then
			local before = if fit.current:get().sidebar then INSET else WINDOW_EDGE
			local room: number = (row_ref.width or 0) - before - WINDOW_EDGE
			if room > 0 then
				return room
			end
		end
		return if shown:get() then rest_w:get() else 0
	end
	-- (The page's card is given this state as its `right`.)
	local open_w = art.panel_w
	if open_w:peek() < 0 then
		open_w:set(target())
	end
	-- Where its width is going (`base` below, told), and whether a step that
	-- opens, closes, expands or collapses it is under way: then what's in it
	-- is laid out at that from the step's first frame, so nothing in it
	-- squeezes as its edge moves. (A column the fit takes away or gives as
	-- the window is resized, it follows the edge: that's the window's edge
	-- under the hand.) (The build's own, as the animation is.)
	local goal = ui.use_state(open_w:peek())
	local holding = ui.use_state(false)
	local left_at: number? = nil
	local showing_w = 0
	local content_el: any = nil
	local page_el: any = nil
	local page_hold = ui.use_state(nil :: number?)
	local held_from: { w: number, vw: number, panel: number }? = nil
	local base = open_w:peek()
	local off = ui.use_state(0)
	local easing: any = nil
	local steps = 0
	local function owner(peek: boolean): string
		local c: any = if peek then route.chat:peek() else route.chat:get()
		if c.name == "plugin" then
			return `page:{c.plugin or ""}/{c.page or ""}`
		end
		return if c.name == "session" then `chat:{c.session or ""}` else c.name or ""
	end
	local function now_of(): { [string]: any }
		local f = fit.current:peek()
		return {
			vw = fit.viewport:peek(),
			shown = shown:peek(),
			expanded = expanded(),
			sidebar = f.sidebar and not shell_view.collapsed:peek(),
			side = if f.sidebar and not shell_view.collapsed:peek() then f.sidebar_limit else 0,
			files = f.files,
			owner = owner(true),
		}
	end
	local seen: { [string]: any } = now_of()
	ui.effect(function()
		local f = fit.current:get()
		local now: { [string]: any } = {
			vw = fit.viewport:get(),
			shown = shown:get(),
			expanded = expanded(),
			sidebar = f.sidebar and not shell_view.collapsed:get(),
			side = if f.sidebar and not shell_view.collapsed:get() then f.sidebar_limit else 0,
			files = f.files,
			owner = owner(false),
		}
		local to = target()
		local opened = now.shown ~= seen.shown or now.expanded ~= seen.expanded
		local flipped = opened or now.sidebar ~= seen.sidebar or now.files ~= seen.files
		local resized = now.vw ~= seen.vw
		local moved = now.owner ~= seen.owner
		local was = seen
		seen = now
		if now.shown ~= was.shown and content_el then
			anime.animate(content_el, motion.content(now.shown, moved))
		end
		if now.expanded ~= was.expanded then
			if page_el then
				anime.animate(page_el, motion.content(not now.expanded, moved, not now.expanded and easing == nil))
			end
			local area = splits.area().w
			if moved and not now.expanded then
				page_hold:set(nil)
			elseif now.expanded then
				page_hold:set(area)
				held_from = { w = area, vw = now.vw, panel = base + off:peek() }
			elseif held_from and held_from.vw == now.vw and held_from.panel == to then
				page_hold:set(held_from.w)
			else
				local whole = area + base + off:peek()
				page_hold:set(math.max(whole - to - (if to > 0 then INSET else 0), 0))
			end
		end
		if to == base and not moved then
			return
		end
		if moved then
			if easing then
				easing:cancel()
				easing = nil
			end
			holding:set(false)
			off:set(0)
			base = to
		elseif resizing then
			if easing then
				easing:cancel()
				easing = nil
			end
			holding:set(false)
			off:set(0)
			base = to
		elseif flipped or not (resized or (now.expanded and not opened)) then
			local showing = base + off:peek()
			base = to
			if easing then
				easing:cancel()
				easing = nil
			end
			if now.shown ~= was.shown then
				left_at = if now.shown then nil else showing_w
				holding:set(true)
			elseif opened then
				holding:set(false)
			end
			off:set(showing - to)
			-- (Giving way as the sidebar comes back, or back as it folds: on the
			-- sidebar's own clock, its curve and its time for its column's travel,
			-- so the chat between them only ever widens or narrows. On the panel's
			-- quicker curve, the chat narrowed a little first, then widened.)
			local params = if now.sidebar ~= was.sidebar and not opened
				then motion.column(math.max(now.side, was.side) + SIDEBAR_GAP, 0)
				elseif now.expanded ~= was.expanded and now.shown and was.shown
				then { value = 0, duration = motion.ms(zoom_ms(showing - to)), ease = ZOOM_EASE }
				else motion.panel(0)
			steps += 1
			local this = steps
			params.onComplete = function()
				if steps == this then
					easing = nil
					stepping:set(false)
					holding:set(false)
					if page_el and shown:peek() and shell_view.expanded:peek() then
						anime.animate(page_el, { opacity = 0, duration = 0 } :: any)
					end
					if not (shown:peek() and shell_view.expanded:peek()) and page_hold:peek() ~= nil then
						page_hold:set(nil)
					end
				end
			end
			easing = anime.animate(off, params)
		else
			base = to
		end
		if not easing and not now.expanded and page_hold:peek() ~= nil then
			page_hold:set(nil)
		end
		if goal:peek() ~= base then
			goal:set(base)
		end
		if stepping:peek() ~= (easing ~= nil) then
			stepping:set(easing ~= nil)
		end
		open_w:set(base + off:peek() + edge_drag.nudge:peek())
	end)
	ui.effect(function()
		local o = off:get()
		local w = base + o + edge_drag.nudge:get()
		if open_w:peek() ~= w then
			open_w:set(w)
		end
	end)
	local function inner_w(): number
		local w: number
		if not holding:get() and shown:get() then
			w = open_w:get()
		else
			local g = goal:get()
			w = if g > 0 then g else left_at or rest_w:get()
		end
		showing_w = w
		return w
	end
	local function most_w(): number
		return math.max(FILES_MIN, fit.viewport:peek() - sidebar_settled() - fit.page_floor:peek())
	end
	local function set_width(want: number)
		local tree = if fit.current:peek().files then TREE else 0
		local w = math.clamp(want, FILES_MIN, most_w())
		files_w:set(reserve() + w - tree)
		if not chosen:peek() then
			chosen:set(true)
		end
	end
	-- Whether any of it shows: none at all under 2 points. (Shut is shut:
	-- what's left of its width as it eases closed, a point or so, would
	-- stand at the window's right as a sliver.) And the gap before its card,
	-- closing with it. (Each worked out as its width eases, telling what
	-- shows them only when they change: its edge's, its fill's and its
	-- gap's bindings don't run on every frame of its glide.)
	-- (And none at all, shut or in its glide's last half point: out of the
	-- layout then, its content kept, rather than laid out in a box of no
	-- width.)
	local seen_step = ui.computed(function(): number
		local w = open_w:get()
		return if w >= 2 then 2 elseif w > 0.5 then 1 else 0
	end)
	local panel_seen = ui.computed(function(): boolean
		return seen_step:get() == 2
	end)
	local gap_before = ui.computed(function(): number
		if expanded() then
			return 0
		end
		return math.min(INSET, if panel_seen:get() then open_w:get() else 0)
	end)
	ui.effect(function()
		local gap = gap_before:get()
		if art.panel_gap:peek() ~= gap then
			art.panel_gap:set(gap)
		end
	end)
	-- (What the tabs leave the panel: under the hand as its edge is dragged or the window resized, gliding with it on a step.)
	local tabs_room = ui.state("shell_files_tabs_room", if shown:peek() then rest_w:peek() else 0)
	local tabs_to = tabs_room:peek()
	local tabs_glide: any = nil
	ui.effect(function()
		local to = if shown:get() then rest_w:get() else 0
		local step = stepping:get()
		if to == tabs_to then
			return
		end
		tabs_to = to
		if tabs_glide then
			tabs_glide:cancel()
			tabs_glide = nil
		end
		if not step then
			tabs_room:set(to)
			return
		end
		local params = motion.panel(to)
		params.onComplete = function()
			if tabs_to == to then
				tabs_glide = nil
			end
		end
		tabs_glide = anime.animate(tabs_room, params)
	end)
	ui.effect(function()
		local on = expanded()
		if art.expanded:peek() ~= on then
			art.expanded:set(on)
		end
	end)
	ui.effect(function()
		local on = grouped()
		if art.split:peek() ~= on then
			art.split:set(on)
		end
	end)
	local beside = ui.column {
		id = "shell-files",
		hook = "shell.files",
		theme = function(): any
			return if frame.framed:get() then { ["zeron.inset.bg"] = "$zeron.inset.framed_bg", ["zeron.inset.edge"] = "$zeron.inset.framed_edge" } else nil
		end,
		w = open_w,
		shrink = 0,
		h_full = true,
		overflow = "hidden",
		relative = true,
		ml = function(): number
			return ui.raw(gap_before:get(), "the gap before the panel's card, closing with it")
		end,
		opacity = function(): number
			return if panel_seen:get() then 1 else 0
		end,
		ui.column {
			w_full = true,
			h_full = true,
			hidden = function(): boolean
				return not shown:get() and not panel_seen:get()
			end,
			if boundary.load("@app/screens/panel")
				then boundary.screen(boundary.named("shell.boundary.screen.panel"), "@app/screens/panel", function(panel): Node
					return panel.Panel {
						visible = function(): boolean
							return shown:get()
						end,
						project = route.project,
						session = route.session,
						page = route.page,
						no_project = true,
						content = {
							id = "shell-files-content",
							w = inner_w,
							absolute = true,
							right = 0,
							top = 0,
							bottom = 0,
							on_mount = function(el: any)
								content_el = el
								anime.animate(el, motion.content(shown:peek(), true))
							end,
						},
					}
				end)
				else ui.column {
					w = inner_w,
					self = "end",
					h_full = true,
					boundary.screen(boundary.named("shell.boundary.screen.files"), "@app/screens/files", function(files): Node
						return files.Pane { project = route.project, session = route.session }
					end),
				},
		},
	}
	panel_open = function(): boolean
		return shown:get()
	end
	panel_beside = function(): number
		return open_w:get() + gap_before:get()
	end
	local panel_edge = ui.div {
			absolute = true,
			right = function(): number
				return ui.raw(WINDOW_EDGE + open_w:get() + gap_before:get() / 2 - seam.REACH, "the seam's reach past the gap's middle")
			end,
			top = ui.raw(TOP_BAR, "as the panel's top"),
			bottom = ui.raw(WINDOW_EDGE, "the window's edge"),
			w = function(): number
				return if expanded() then 0 else ui.raw(2 * seam.REACH, "the seam's reach either side")
			end,
			cursor = "col_resize",
			label = ui.t("shell.page.resize_files"),
			on_hover = function(inside: boolean)
				edge_over:set(inside)
			end,
			role = "slider",
			min = FILES_MIN,
			max = 8192,
			step = 16,
			value = function(): number
				return open_w:get()
			end,
			value_text = function(): string
				return `{math.floor(open_w:get())} points wide`
			end,
			on_change = function(v: number)
				set_width(v)
			end,
			focusable = true,
			hidden = function(): boolean
				return not shown:get() or expanded()
			end,
			focus = { outline = 0, bg = "$border.strong" },
			on_key = function(e): boolean
				if e.key ~= "ArrowLeft" and e.key ~= "ArrowRight" then
					return false
				end
				local by = (if e.shift then 64 else 16) * (if e.key == "ArrowLeft" then 1 else -1)
				set_width(open_w:peek() + by)
				return true
			end,
			on_press = function(e)
				if stepping:peek() then
					return
				end
				if e.clicks == 2 then
					if chosen:peek() then
						chosen:set(false)
					end
					resplit()
					return
				end
				from_x, from_w, resizing = e.x, open_w:peek(), true
				drag_held:set({ w = inner_w() })
			end,
			on_pointer_move = function(e)
				if resizing then
					local want = from_w - (e.x - from_x)
					edge_drag.at(want, FILES_MIN, most_w())
					set_width(want)
				end
			end,
			on_release = function()
				resizing = false
				drag_held:set(nil)
				edge_drag.release()
			end,
			ui.div {
				absolute = true,
				left = function(): number
					return ui.raw(seam.REACH - gap_before:get() / 2, "the gap, in the seam's reach")
				end,
				top = 0,
				bottom = 0,
				w = gap_before,
				rounded = "$radius.full",
				pointer_events = "none",
				bg = "$border.strong",
				opacity = seam.lit(function(): boolean
					return edge_over:get() or drag_held:get() ~= nil
				end, edge_drag),
			},
	}

	local over = ui.use_state(nil :: { id: string, side: string }?)
	local drag_pane = ui.use_state(nil :: string?)
	-- (A drag that ended anywhere leaves no preview.)
	ui.effect(function()
		if not splits.dragging:get() then
			if over:peek() ~= nil then
				over:set(nil)
			end
			if drag_pane:peek() ~= nil then
				drag_pane:set(nil)
			end
		end
	end)
	local function carried_over(id: string)
		if splits.dragging:peek() and drag_pane:peek() ~= id then
			drag_pane:set(id)
		end
	end
	-- Every chat of the split is watched by the host in a lane of its own,
	-- focused or not, for as long as it's in the split: each pane shows its
	-- own chat from its own lane, and the focus moving changes no pane's
	-- source. (Let go as it leaves. A reload asks for the same chats again,
	-- which the host already has: nothing more happens.)
	local watched: { [string]: boolean } = {}
	ui.effect(function()
		local want: { [string]: boolean } = {}
		if grouped() then
			for _, id in members:get() do
				want[id] = id ~= splits.NEW or nil
			end
		end
		for id in watched do
			if not want[id] then
				lanes.watch(`split-{id}`, nil)
			end
		end
		for id in want do
			if not watched[id] then
				lanes.watch(`split-{id}`, id)
			end
		end
		watched = want
	end)
	-- Where a chat dragged over a split's pane lands. Its edges split: a band a
	-- quarter of the pane deep (48 points at least) along each side, the
	-- sides running from its top (owning its top corners) down to its
	-- composer, the top and bottom between them, the bottom ending above the
	-- composer. Its middle and its composer attach it (the chat page's own
	-- drop: a chat mentioned). Each point is one's: the bands stand over
	-- the page, and nothing else does. (Shares and points: nothing here is
	-- worked out from the pane's size.)
	local BAND, LEAST = "25%", 48
	local ZONES: { [string]: { [string]: any } } = {
		top = { left = BAND, right = BAND, top = 0, h = BAND, min_h = LEAST },
		bottom = { left = BAND, right = BAND, top = "75%", mt = ui.raw(-(Dock.GAP + Dock.REST), "over a composer at rest"), min_h = LEAST },
		left = { left = 0, top = 0, w = BAND, min_w = LEAST },
		right = { right = 0, top = 0, w = BAND, min_w = LEAST },
	}
	local HALVES: { [string]: { [string]: any } } = {
		left = { left = 0, top = 0, right = "50%" },
		right = { left = "50%", top = 0, right = 0 },
	}
	local HOME = "home"
	local function home_room(): number
		local _ = composer_surface.moved:get()
		local foot = composer_surface.foot:get()
		local pill, area = composer_surface.element, split_ref:peek()
		if not pill or not area or not area.y then
			return 0
		end
		return ui.raw(math.max(0, area.y + (split_ref.height or 0) - (foot - (pill.height or 0)) + 8), "gpui's slack over the new chat's composer")
	end
	-- The room a pane's composer takes at its foot: the window's own, measured, over
	-- the focused one; a pane's own over another.
	local function composer_room(id: string, extra: number?): () -> number
		-- (A pane's own, as its lane measures it: a draft with a chip stands taller.)
		if id == splits.NEW then
			return home_room
		end
		local own = LaneTab.dock_height(`split-{id}`)
		return function(): number
			local h = if splits.focused:get() == id then chat_shared.dock_h:get() else own:get()
			return ui.raw(Dock.GAP + h + (extra or 0), "the pane's composer, which attaches")
		end
	end
	local function zone(id: string, side: string, alone: boolean): Node
		local props: { [any]: any } = table.clone(if alone then HALVES[side] else ZONES[side])
		props.id = `split-zone-{id}-{side}`
		props.absolute = true
		if id == HOME or id == splits.NEW then
			props.bottom = home_room
		elseif side ~= "top" then
			props.bottom = composer_room(id, if alone then 8 else nil)
		end
		props.pointer_events = "auto"
		props.drop_when = function(payload: any): boolean
			local d = splits.dragged(payload)
			if id == HOME then
				return d ~= nil and payload.split_pane == nil
			end
			-- (A lone chat dropped by its own edge splits with a New chat.)
			return d ~= nil and (if d == id then alone else splits.can_take(d))
		end
		props.on_drag_over = function(_payload: any)
			carried_over(id)
			local o = over:peek()
			if not o or o.id ~= id or o.side ~= side then
				over:set({ id = id, side = side })
			end
		end
		props.on_drag_leave = function()
			local o = over:peek()
			if o and o.id == id and o.side == side then
				over:set(nil)
			end
		end
		props.on_drop = function(payload: any)
			local d = splits.dragged(payload)
			over:set(nil)
			splits.dragging:set(false)
			if d and id == HOME then
				route.open_session(d)
			elseif d then
				-- (A chat from the sidebar is focused as it lands; a pane moved
				-- already is, by the press on its grip.)
				splits.drop(d, id, side, payload.split_pane == nil)
			end
		end
		return ui.div(props)
	end
	local HALF: { [string]: { [string]: any } } = {
		left = { left = 0, top = 0, bottom = 0, right = "50%" },
		right = { left = "50%", top = 0, bottom = 0, right = 0 },
		top = { left = 0, right = 0, top = 0, bottom = "50%" },
		bottom = { left = 0, right = 0, top = "50%", bottom = 0 },
	}
	local divider_ids = ui.computed(function(): { string }
		local out: { string } = {}
		if expanded() or splits.dragging:get() then
			return out
		end
		for _, d in splits.dividers:get() do
			table.insert(out, d.id)
		end
		return out
	end)
	local resizing_split = ui.use_state(false)
	local function size_veil(id: string, card: any): Node
		local function measure(of: string): string
			return tostring(math.floor((card[of] or 0) + 0.5))
		end
		local function figure(text: string | () -> string, color: string): Node
			return ui.text { text, literal = true, font = "$font.mono", text_size = "$font.size.xs", color = color }
		end
		return ui.div {
			id = `split-size-veil-{id}`,
			absolute = true,
			left = 0,
			right = 0,
			top = 0,
			bottom = 0,
			pointer_events = "none",
			items = "center",
			justify = "center",
			bg = function(): string
				local dark = string.find(ui.theme.kind(), "dark", 1, true) ~= nil
				return ui.raw(if dark then "#00000036" else "#0000001d", "gpui's size veil: its scrim at .35")
			end,
			ui.row(Glass.fill {
				px = ui.raw(9, "gpui's size badge"),
				py = ui.raw(5, "gpui's size badge"),
				rounded = ui.raw(6, "gpui's size badge"),
				border = 1,
				border_color = "$border.strong",
				shadow = "$shadow.md",
				items = "center",
				gap = ui.raw(4, "gpui's size badge"),
				figure(function(): string
					return measure("width")
				end, "$text.primary"),
				figure("×", "$text.secondary"),
				figure(function(): string
					return measure("height")
				end, "$text.primary"),
			}),
		}
	end
	-- (The focused pane lifted, the others sunk.)
	local function card_look(look: { [any]: any }, focused: () -> boolean): { [any]: any }
		look.bg = function(): string
			if frame.framed:get() then
				return "$zeron.inset.framed_bg"
			end
			-- (In light the card's own tone, every pane, as Zeron's: a lift over 245 would stand paler than the bar's 253 over it.)
			local kind = ui.theme.kind()
			if kind == "light" or kind == "high-contrast-light" then
				return "$zeron.inset.bg"
			end
			return if focused() then "$zeron.inset.active" else "$zeron.inset.inactive"
		end
		look.rounded = "$zeron.inset.radius"
		look.border = 1
		look.border_color = function(): string
			if frame.framed:get() then
				return "$zeron.inset.framed_edge"
			end
			return if focused() then "$zeron.inset.focus_edge" else "$zeron.inset.edge"
		end
		look.shadow = function(): any
			return if frame.framed:get() then CARD_LIFT else false
		end
		return look
	end
	local function dim(focused: () -> boolean, hovered: any): Node
		return ui.div {
			absolute = true,
			left = 0,
			right = 0,
			top = 0,
			bottom = 0,
			pointer_events = "none",
			bg = function(): string
				if focused() then
					return "#00000000"
				end
				return if hovered:get() then "$zeron.inset.dim_hover" else "$zeron.inset.dim"
			end,
		}
	end
	local function new_chat_item(id: string): Node
		local function focused(): boolean
			return splits.focused:get() == id
		end
		local hovered = ui.use_state(false)
		local card = ui.column(card_look({
			id = "split-new-chat",
			absolute = true,
			left = 0,
			right = 0,
			top = 0,
			bottom = 0,
			overflow = "hidden",
			items = "center",
			justify = "center",
			on_hover = function(inside: boolean)
				hovered:set(inside)
			end,
			on_press = function()
				if not focused() then
					splits.focus(id)
				end
			end,
			ui.show(function(): boolean
				return not focused()
			end, ui.text {
				ui.t("shell.palette.new_chat"),
				color = "$text.tertiary",
				text_size = "$font.size.sm",
				weight = "$font.weight.medium",
			}),
			dim(focused, hovered),
		}, focused))
		local item: { [any]: any } = {
			id = `split-pane-{id}`,
			class = "split-pane",
			pointer_events = "none",
			rounded = "$zeron.inset.radius",
			overflow = function(): string
				return if splits.opening_size(id) then "hidden" else "visible"
			end,
			ui.show(grouped, card),
		}
		splits.place(item, function(): any
			return box_of(id)
		end)
		return ui.column(item)
	end
	local function pane_item(id: string): Node
		if id == splits.NEW then
			return new_chat_item(id)
		end
		local lane_slot = `split-{id}`
		local function focused(): boolean
			return splits.focused:get() == id
		end
		local hovered = ui.use_state(false)
		local near = ui.use_state(false)
		local card_ref = ui.ref()
		local files_zone = chat_shared.drop_zone(`split-{id}`)
		local carrying = ui.use_state(nil :: string?)
		local function after_focus(f: () -> ())
			carrying:set(nil)
			splits.focus(id)
			ui.after(0, f)
		end
		-- Its card: its own transcript, kept for as long as it's in the
		-- split, focused or not (so the focus moving makes none again, and
		-- none moves), and, while it isn't focused, a composer of its own
		-- showing its draft (screens/chat/lane_tab's `split`); focused, the
		-- window's composer stands at its foot instead. Every part of it
		-- takes the pointer as the chat page's does (its transcript
		-- scrolls); a press anywhere in it (heard as it comes up from what
		-- took it) focuses it, and a press on its composer gives the
		-- window's composer, its draft the same, the keys.
		local card = ui.column(card_look({
			ref = card_ref,
			absolute = true,
			left = 0,
			right = 0,
			top = 0,
			bottom = 0,
			min_w = function(): number
				local size = splits.opening_size(id)
				return if size then ui.raw(size.w, "the size it's opening to") else 0
			end,
			min_h = function(): number
				local size = splits.opening_size(id)
				return if size then ui.raw(size.h, "the size it's opening to") else 0
			end,
			overflow = "hidden",
			on_hover = function(inside: boolean)
				hovered:set(inside)
			end,
			on_file_hover = function(inside: boolean)
				if focused() then
					files_zone.on_file_hover(inside)
				else
					carrying:set(if inside then "files" else nil)
				end
			end,
			on_file_drop = function(files: { any })
				if focused() then
					files_zone.on_file_drop(files)
				else
					after_focus(function()
						files_zone.on_file_drop(files)
					end)
				end
			end,
			drop_when = files_zone.drop_when,
			on_drag_over = function(payload: any, e: any)
				carried_over(id)
				if focused() then
					files_zone.on_drag_over(payload, e)
				else
					carrying:set(if type(payload) == "table" and type(payload.session) == "string" then "session" else "files")
				end
			end,
			on_drag_leave = function(payload: any)
				if focused() then
					files_zone.on_drag_leave(payload)
				else
					carrying:set(nil)
				end
			end,
			on_drop = function(payload: any, e: any)
				if focused() then
					files_zone.on_drop(payload, e)
				else
					after_focus(function()
						files_zone.on_drop(payload, e)
					end)
				end
			end,
			on_press = function(e)
				if focused() then
					return
				end
				local on_composer = (e.local_y or 0) > (card_ref.height or 0) - COMPOSER_ROOM
				splits.focus(id)
				if on_composer then
					ui.after(0, function()
						chat_shared.focus:add(1)
					end)
				end
			end,
			on_focus = function()
				if not focused() then
					splits.focus(id)
					ui.after(0, function()
						chat_shared.focus:add(1)
					end)
				end
			end,
			frame.Layer {
				kind = function(): string?
					return if frame.page_art:get() == "chat" then "chat" else nil
				end,
				-- (From its box in the page: opening at its final size, its own x stands at the page's edge with no change of width to say when it moves.)
				origin = function(): { x: number, y: number }
					local _ = art.card_left:get()
					local w, h = split_ref.width or 0, split_ref.height or 0
					local area = split_ref:peek()
					local b = box_of(id)
					return {
						x = (if area and area.x then area.x else 0) + b.left.p * w + b.left.q + 1,
						y = (if area and area.y then area.y else 0) + b.top.p * h + b.top.q + 1,
					}
				end,
			},
			ui.column((function()
				local lane: { [any]: any } = {
					id = `split-lane-{id}`,
					absolute = true,
					left = 0,
					right = 0,
					top = 0,
					bottom = 0,
					LaneTab.Tab {
						tab = {
							id = lane_slot,
							kind = "side_chat",
							chat = id,
							title = "",
							data = { split = true, focused = focused },
						},
					},
					pane_grip(function(): string?
						return id
					end, function(): boolean
						return near:get()
					end, card_ref),
				}
				lane.on_mount = function(el: any)
					if splits.just_added(id) then
						anime.animate(el, motion.content(true, false, true))
					end
				end
				tracks_near(lane, near)
				return lane
			end)()),
			-- Dimmed while another is focused, lighter under the pointer;
			-- it takes no pointer of its own.
			dim(focused, hovered),
			-- What's carried over it, while it isn't focused (focused, the
			-- chat page's overlay stands over it).
			DropOverlay {
				id = `split-drop-{id}`,
				shown = function(): boolean
					return carrying:get() == "files"
				end,
			},
			DropOverlay {
				id = `split-drop-mention-{id}`,
				shown = function(): boolean
					return carrying:get() == "session"
				end,
				label = ui.t("chat.composer.drop_to_mention") :: any,
			},
			ui.show(function(): boolean
				return resizing_split:get()
			end, size_veil(id, card_ref)),
		}, focused))
		local item: { [any]: any } = {
			id = `split-pane-{id}`,
			class = "split-pane",
			provide = { session = id },
			pointer_events = "none",
			rounded = "$zeron.inset.radius",
			overflow = function(): string
				return if splits.opening_size(id) then "hidden" else "visible"
			end,
			ui.show(grouped, card),
		}
		splits.place(item, function(): any
			return box_of(id)
		end)
		return ui.column(item)
	end
	local function landing(id: string): Node
		local function held(): string
			local o = over:get()
			return if o and o.id == id then o.side else ""
		end
		local home_page = id == HOME
		local alone = home_page or #members:peek() == 1
		local function own(): boolean
			return not home_page and alone and splits.carried:get() == id
		end
		local function carded(): boolean
			return not own() and (home_page or #members:get() == 1 or (drag_pane:get() or splits.focused:get()) == id)
		end
		-- (Zeron's cards alone say where a left or right drop lands, with two panes or fewer.)
		local preview = ui.show(function(): boolean
			local side = held()
			if side == "" then
				return false
			end
			return not own() and not ((side == "left" or side == "right") and #members:get() <= 2 and carded())
		end, ui.div {
			id = "split-landing",
			absolute = true,
			left = function(): any
				return (HALF[held()] or HALF.left).left
			end,
			right = function(): any
				return (HALF[held()] or HALF.left).right
			end,
			top = function(): any
				return (HALF[held()] or HALF.left).top
			end,
			bottom = function(): any
				return (HALF[held()] or HALF.left).bottom
			end,
			pointer_events = "none",
			bg = "$zeron.inset.drop",
			border = 2,
			border_color = "$zeron.inset.drop_edge",
			rounded = "$zeron.inset.radius",
		})
		local cards = SplitCards.Cards {
			pane = id,
			shown = carded,
			tall = function(): boolean
				return not session_tabs.carried_in_strip()
			end,
			hot = held,
			inert = function(): boolean
				local d = splits.carried:get()
				return not home_page and d ~= "" and not (d ~= id and splits.can_take(d))
			end,
			bottom = if home_page then home_room else composer_room(id, 8),
		}
		local halves = SplitCards.Halves {
			pane = id,
			shown = own,
			hot = held,
			chat = splits.chat(id),
		}
		-- (The sides last: over the top's and bottom's ends, they own the
		-- corners.)
		local item: { [any]: any } = {
			pointer_events = "none",
			preview,
			cards,
			halves,
		}
		for _, side in if alone then { "left", "right" } else { "top", "bottom", "left", "right" } do
			table.insert(item, zone(id, side, alone))
		end
		splits.place(item, function(): any
			return box_of(id)
		end)
		return ui.column(item)
	end
	local PANE_LEAST_WIDE, PANE_LEAST_TALL = 288, 160
	local SPLIT_SNAP = 14
	local DIVIDER_REACH = seam.REACH - splits.GAP / 2
	local function divider(id: string): Node
		local function find(list: { any }): any
			for _, d in list do
				if d.id == id then
					return d
				end
			end
			return nil
		end
		local function now(): any
			return find(splits.dividers:get()) or { left = splits.WHOLE.left, right = splits.WHOLE.right, top = splits.WHOLE.top, bottom = splits.WHOLE.bottom }
		end
		local first = find(splits.dividers:peek())
		local row = first == nil or first.axis == "row"
		local lit = ui.use_state(false)
		local held = ui.use_state(false)
		local drag = seam.drag()
		local start: any = nil
		local last: any = nil
		local function apply(s: any)
			splits.resize(s.path, s.part, s.shares, s.moved, s.least, drag.nudge:peek() / s.length)
		end
		local was_nudge = 0
		ui.effect(function()
			local n = drag.nudge:get()
			if n == 0 and was_nudge == 0 then
				return
			end
			was_nudge = n
			if last then
				apply(last)
			end
		end)
		local item: { [any]: any } = {
			id = `split-divider-{id}`,
			pointer_events = "auto",
			cursor = if row then "col_resize" else "row_resize",
			on_hover = function(inside: boolean)
				lit:set(inside)
			end,
			on_press = function(e: any)
				local d = find(splits.dividers:peek())
				if not d then
					return
				end
				last = nil
				if e.clicks == 2 then
					splits.even(d.path)
					return
				end
				local area = splits.area()
				local span = if row then area.w else area.h
				start = { at = if row then e.x else e.y, shares = splits.shares_at(d.path), path = d.path, part = d.at, length = d.length.p * span + d.length.q }
				held:set(true)
				resizing_split:set(true)
			end,
			on_pointer_move = function(e: any)
				local s = start
				if s and s.length > 0 then
					local moved = ((if row then e.x else e.y) - s.at) / s.length
					local even = (s.shares[s.part] + s.shares[s.part + 1]) / 2
					if math.abs((s.shares[s.part] + moved - even) * s.length) < SPLIT_SNAP then
						moved = even - s.shares[s.part]
					end
					local least = math.min(0.45, (if row then PANE_LEAST_WIDE else PANE_LEAST_TALL) / s.length)
					local lo, hi = splits.bounds(s.shares, s.part, least)
					drag.at((s.shares[s.part] + moved) * s.length, lo * s.length, hi * s.length)
					last = { path = s.path, part = s.part, shares = s.shares, moved = moved, least = least, length = s.length }
					apply(last)
				end
			end,
			on_release = function()
				start = nil
				held:set(false)
				resizing_split:set(false)
				drag.release()
			end,
			ui.div {
				absolute = true,
				left = if row then DIVIDER_REACH else 0,
				right = if row then DIVIDER_REACH else 0,
				top = if row then 0 else DIVIDER_REACH,
				bottom = if row then 0 else DIVIDER_REACH,
				rounded = "$radius.full",
				pointer_events = "none",
				bg = "$border.strong",
				opacity = seam.lit(function(): boolean
					return lit:get() or held:get()
				end, drag),
			},
		}
		local WHY = "a divider's place: a share of the page, plus points"
		local along = if row then DIVIDER_REACH else 0
		local across = if row then 0 else DIVIDER_REACH
		item.absolute = true
		item.snap = true
		item.left = function(): string
			return `{now().left.p * 100}%`
		end
		item.ml = function(): number
			return ui.raw(now().left.q - along, WHY)
		end
		item.right = function(): string
			return `{(1 - now().right.p) * 100}%`
		end
		item.mr = function(): number
			return ui.raw(-now().right.q - along, WHY)
		end
		item.top = function(): string
			return `{now().top.p * 100}%`
		end
		item.mt = function(): number
			return ui.raw(now().top.q - across, WHY)
		end
		item.bottom = function(): string
			return `{(1 - now().bottom.p) * 100}%`
		end
		item.mb = function(): number
			return ui.raw(-now().bottom.q - across, WHY)
		end
		return ui.div(item)
	end
	local landing_ids = ui.computed(function(): { string }
		if not splits.dragging:get() or expanded() then
			return {}
		end
		return if home() and not grouped() then { HOME } else members:get()
	end)
	-- The page's room: the page's card at the focused chat's place, the
	-- split's panes under it.
	local sidecar_ref = ui.ref()
	switcher.set_column(split_ref)
	local stepped_seen = route.stepped:peek().seq
	ui.effect(function()
		local step = route.stepped:get()
		if step.seq == stepped_seen then
			return
		end
		stepped_seen = step.seq
		refocus()
		for _, part in { split_ref, sidecar_ref } do
			if part:peek() then
				if motion.reduced_now() then
					anime.animate(part, { opacity = { 0, 1 }, duration = 150, ease = "cubicBezier(0.25, 0.1, 0.25, 1)" })
				else
					anime.animate(part, { opacity = { 0, 1 }, x = { -step.sign * 32, 0 }, duration = 260, ease = "outQuint" })
				end
			end
		end
	end)
	-- Off since the chat's card took its place; kept until the card is signed off.
	local live_column = ui.state("live_column", false)
	local function sidecar_shown(): boolean
		return live_column:get() and in_session() and not on_plugin() and not grouped() and not expanded()
	end
	local sidecar = ui.div {
		id = "sidecar-slot",
		shrink = 0,
		h_full = true,
		pointer_events = "none",
		ui.presence(function(): string
			return if sidecar_shown() then "on" else "off"
		end, function(which: string): Node
			if which == "off" then
				return ui.div {}
			end
			return boundary.screen(boundary.named("shell.boundary.screen.sidecar"), "@app/screens/sidecar", function(Sidecar): Node
				return Sidecar.Column {
					root_ref = sidecar_ref,
					session = function(): string?
						local s = route.session:get()
						return if s then s.id else nil
					end,
					panel_open = function(): boolean
						return shown:get()
					end,
					full_w = function(): number
						-- (The viewport is already past the app rail; the sidebar's box stands 5 over its share.)
						local side = sidebar_settled()
						return fit.viewport:get() - (if side > 0 then side + WINDOW_EDGE else 0) - (if appearance.inset_card:get() then INSET + WINDOW_EDGE else 0)
					end,
					close_panel = function()
						shell_view.set_files(false)
					end,
					open_panel = function()
						shell_view.set_files(true)
					end,
				}
			end)
		end, { h_full = true }),
	}
	local split_area = ui.row {
		ref = split_ref,
		grow = 1,
		min_w = 0,
		h_full = true,
		relative = true,
		on_mount = function(el: any)
			splits.set_area(el)
		end,
		pointer_events = function(): any
			return if grouped() then "none" else "auto"
		end,
		overflow = function(): string
			return if page_hold:get() then "hidden" else "visible"
		end,
		rounded = "$zeron.inset.radius",
		ui.div {
			id = "shell-page-room",
			absolute = true,
			left = 0,
			top = 0,
			bottom = 0,
			w = function(): any
				local held = page_hold:get()
				return if held then ui.raw(held, "the page's width held as the panel expands over it") else "100%"
			end,
			pointer_events = function(): any
				return if grouped() then "none" else "auto"
			end,
			on_mount = function(el: any)
				page_el = el
				anime.animate(el, { opacity = if expanded() then 0 else 1, duration = 0 } :: any)
			end,
			ui.div {
				absolute = true,
				left = 0,
				right = 0,
				top = 0,
				bottom = 0,
				pointer_events = "none",
				ui.each(members, function(id: string): Node
					return pane_item(id)
				end, {
					key = function(id: string): string
						return id
					end,
					w_full = true,
					h_full = true,
					relative = true,
				}),
			},
			ui.column(pane),
			ui.div {
				absolute = true,
				left = 0,
				right = 0,
				top = 0,
				bottom = 0,
				pointer_events = "none",
				ui.each(divider_ids, divider, {
					key = function(id: string): string
						return id
					end,
					w_full = true,
					h_full = true,
					relative = true,
				}),
			},
			ui.div {
				absolute = true,
				left = 0,
				right = 0,
				top = 0,
				bottom = 0,
				pointer_events = "none",
				ui.each(landing_ids, landing, {
					key = function(id: string): string
						return id
					end,
					w_full = true,
					h_full = true,
					relative = true,
				}),
			},
		},
	}

	ui.effect(function()
		local gap = if appearance.inset_card:get() then INSET else 0
		local left = props.width() - (row_ref.width or props.width()) + gap
		if art.card_left:peek() ~= left then
			art.card_left:set(left)
		end
		if art.page_left:peek() ~= left - gap then
			art.page_left:set(left - gap)
		end
	end)
	-- (The bar's controls at their widest so far: the tabs hold still as Review and the branch's lines come and go.)
	local actions_room = ui.state("shell_titlebar_actions_room", 0)
	ui.effect(function()
		local w = art.actions_w:get()
		if w > actions_room:peek() then
			actions_room:set(w)
		end
	end)
	-- Two cards, the page and its panel, set in from the window's edges and
	-- the sidebar by the gap, the title bar's line inside them. The window
	-- round them, along the title bar's strip (over them, beside them and
	-- between them), moves the window as the bar does: a strip under the
	-- cards, which let the pointer through but for what takes it.
	return ui.row {
		ref = row_ref,
		grow = 1,
		min_w = 0,
		h_full = true,
		relative = true,
		pt = ui.raw(TOP_BAR, "room for the top bar"),
		-- (The window's edges a little more than the gap between cards: the
		-- same to the eye. Inset card off, the page runs to them.)
		pb = motion.tween(ui.computed(function(): number
			return if appearance.inset_card:get() then WINDOW_EDGE else 0
		end), motion.sidebar),
		pl = motion.tween(ui.computed(function(): number
			return if appearance.inset_card:get() then INSET else 0
		end), motion.sidebar),
		pr = motion.tween(ui.computed(function(): number
			return if appearance.inset_card:get() then WINDOW_EDGE else 0
		end), motion.sidebar),
		pointer_events = "none",
		ui.div { id = "shell-drag", absolute = true, left = 0, right = 0, top = 0, h = TITLE_H, window_drag = true },
		ui.div {
			id = "title-seam",
			absolute = true,
			left = 0,
			top = function(): number
				return ui.raw(ds.TitleBar.middle() - SEAM_H / 2, "on the top bar's line")
			end,
			w = 1,
			h = ui.raw(SEAM_H, "the hairline's height"),
			pointer_events = "none",
			bg = "$border",
			opacity = motion.tween(ui.computed(function(): number
				return if fit.current:get().sidebar and not shell_view.collapsed:get() and not appearance.inset_card:get() and frame.page_art:get() == nil then 1 else 0
			end), motion.sidebar),
		},
		split_area,
		sidecar,
		beside,
		panel_edge,
		ui.div {
			absolute = true,
			pointer_events = "none",
			top = ui.raw(TOP_BAR, "under the top bar"),
			bottom = 0,
			left = function(): number
				return art.card_left:get() - art.page_left:get()
			end,
			w = function(): number
				return split_ref.width or 0
			end,
			swipe.Pill(),
		},
		session_tabs.Strip {
			hidden = expanded,
			window_x = function(): number
				return props.width() - (row_ref.width or props.width())
			end,
			start = function(): number
				return top_bar.tabs_start()
			end,
			card_right = function(): number
				local room = tabs_room:get()
				if room > 0 then
					return props.width() - room - INSET - WINDOW_EDGE
				end
				return props.width() - (if appearance.inset_card:get() then WINDOW_EDGE else 0)
			end,
			-- (Clear of the panel toggle, and of Expand while the panel's open; the notch's flare between.)
			right = function(): number
				local toggle = 34 + 8 - 10 + 12 + ds.TitleBar.actions_right() + math.max(actions_room:get() - 24, 0)
				-- (The tabs are the page card's: none over the panel beside it.)
				local room = tabs_room:get()
				return math.max(toggle + (if shown:get() then EXPAND + 8 else 0), if room > 0 then room + INSET + WINDOW_EDGE else 0)
			end,
		},
		-- Expand: the panel over the session's chat, and back, on the top bar beside
		-- the panel toggle, as far off it as Back is off the sidebar's toggle.
		ui.show(function(): boolean
			return shown:get()
		end, ui.div {
			absolute = true,
			right = function(): number
				return ui.raw(24 + 8 + ds.TitleBar.actions_right() + math.max(art.actions_w:get() - 24, 0), "off the panel toggle")
			end,
			top = function(): number
				return ds.TitleBar.middle() - EXPAND / 2
			end,
			pointer_events = "auto",
			ui.presence(function(): string
				return if expanded() then "collapse" else "expand"
			end, function(which: string): Node
				return ds.IconButton {
					id = "panel-expand",
					label = if which == "collapse" then ui.t("panel.strip.collapse") else ui.t("panel.strip.expand"),
					tooltip_side = "bottom",
					w = EXPAND,
					h = EXPAND,
					tone = "bar",
					on_click = function()
						shell_view.toggle_expanded()
					end,
					ds.Icon { name = if which == "collapse" then "collapse-arrows" else "expand-arrows", size = 14, glyph_stroke = true },
				}
			end),
		}),
	}
end
