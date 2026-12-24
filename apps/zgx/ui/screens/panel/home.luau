--!strict

local ds = require("@ds")
local locale = require("@ds/locale")
local PanelHome = require("@ds/panel_home")
local Icon = require("@ds/icon")
local Tile = require("@ds/tile")
local Tooltip = require("@ds/tooltip")
local sessions = require("@account/sessions")
local route = require("@app/screens/shell/route")
local boundary = require("@app/screens/shell/boundary")
local store = require("@app/screens/chat/store")
local Actions = require("@app/screens/panel/actions")
local panel_state = require("@app/screens/panel/state")
local Dock = require("@app/screens/chat/dock")
local Previews = require("@app/screens/panel/previews")
local lanes_seen = require("@app/screens/panel/lanes_seen")

local M = {}

-- The home showing now (one panel shows at a time): its letters, whether
-- it shows, and where a letter it has no row for goes.
-- (A letter whose row shows only sometimes is the home's only while it shows.)
type Letter = { run: () -> (), shown: (() -> boolean)? }
type Live = { letters: { [string]: Letter }, showing: () -> boolean, pass: (letter: string) -> () }
local live: Live? = nil

local passed = ui.state("panel_home_key", { key = "", n = 0 } :: { key: string, n: number })

function M.key(e: any): boolean
	local now = live
	if not now or e.editing or e.cmd or e.ctrl or e.alt or e.meta or e["repeat"] then
		return false
	end
	local k = e.key
	if type(k) ~= "string" or #k ~= 1 or not string.match(k, "%a") then
		return false
	end
	if not now.showing() then
		return false
	end
	local letter = string.upper(k)
	local own = now.letters[letter]
	if own and (own.shown == nil or own.shown()) then
		own.run()
		return true
	end
	now.pass(letter)
	return false
end

local sidebar_view = ui.shared("sidebar.view", {} :: { [string]: any })
local folds = ui.persist("panel_home_folds", {} :: { [string]: boolean })
local working_first = ui.persist("panel_home_working_first", false)
local whole = ui.state("panel_home_whole", {} :: { [string]: boolean })

local function trim(s: string?): string
	return string.match(s or "", "^%s*(.-)%s*$") or ""
end

local function chat_of(id: string?): sessions.Chat?
	if not id then
		return nil
	end
	for _, c in sessions.now:get().chats do
		if c.id == id then
			return c
		end
	end
	return nil
end
local function device_of(id: string?): sessions.Device?
	for _, d in sessions.devices:get() do
		if d.id == id then
			return d
		end
	end
	return nil
end
local function project_of(id: string?): sessions.Project?
	if not id then
		return nil
	end
	for _, p in sessions.projects:get() do
		if p.id == id then
			return p
		end
	end
	return nil
end

local function device_icon(d: sessions.Device?): Icon.Name
	if not d then
		return "monitor"
	elseif d.platform == "cloud" then
		return "cloud"
	elseif d.here then
		return "laptop"
	elseif d.platform == "linux" then
		return "remote-server"
	elseif d.platform == "ios" or d.platform == "android" then
		return "smartphone"
	end
	return "monitor"
end

export type Props = {
	key: string,
	session: string?,
	open_kind: (kind: string) -> (),
	open_plugin_tab: (session: string, tab: { [string]: any }) -> (),
	open_action: (title: string, run: { [string]: any }) -> (),
	new_side_chat: ((session: string, at: { project: string?, device: string? }?) -> ())?,
	fork: ((session: string) -> ())?,
	side: ((session: string) -> { any })?,
	subagents: (() -> { any })?,
	open_side: ((session: string, child: any) -> ())?,
	open_subagent: ((session: string, sub: any) -> ())?,
	open_url: ((session: string, url: string) -> ())?,
	showing: () -> boolean,
	keys_on: (() -> boolean)?,
	above: number?,
}

local function info(sid: string): Node
	local function chat(): sessions.Chat?
		return chat_of(sid)
	end
	local function device(): sessions.Device?
		local c = chat()
		return if c then device_of(c.device) else nil
	end
	local function project(): sessions.Project?
		local c = chat()
		return if c then project_of(c.project) else nil
	end
	local function branch(): string
		local c = chat()
		return trim(if c then c.branch else nil)
	end
	local function away(): boolean
		local d = device()
		return d ~= nil and not d.here and d.online == false
	end

	local branch_info = ui.state(`panel_home_branch.{sid}`, nil :: any)
	ui.effect(function()
		local c = chat()
		local now = if c and branch() ~= "" then { session = sid } else nil
		local was = branch_info:peek()
		if ui.json.encode(was) ~= ui.json.encode(now) then
			branch_info:set(now)
		end
	end)

	return ui.column {
		id = "panel-home-info",
		w_full = true,
		gap = "$zeron.list.gap",
		PanelHome.Row {
			id = "panel-home-device",
			lead = ui.presence(function(): string
				return device_icon(device())
			end, function(name: string): Node
				return Icon { name = name :: Icon.Name, size = 16 }
			end),
			label = function(): string
				local d = device()
				return if d then d.name else locale.s("panel.home.unknown_device")
			end,
			trail = ui.show(away, ui.div {
				role = "img",
				label = locale.t("panel.home.away"),
				tooltip = Tooltip { locale.t("panel.home.away") },
				color = "$warning",
				Icon { name = "wifi-off", size = 14 },
			}),
		},
		ui.presence(function(): string
			local p = project()
			return if p then `p:{p.id}` else "none"
		end, function(which: string): Node
			local p = project()
			if which == "none" or not p then
				return PanelHome.Row { id = "panel-home-project", icon = "folder", label = locale.t("panel.home.no_project"), tone = "muted" }
			end
			local id = p.id
			return PanelHome.Row {
				id = "panel-home-project",
				lead = Tile {
					label = function(): string?
						local now = project_of(id)
						return if now then now.name else nil
					end,
					hue = function(): string?
						local l = route.look(id)
						return if l then l.hue else route.hue(id)
					end,
					src = function(): string?
						local l = route.look(id)
						return if l then l.src else nil
					end,
					emoji = function(): string?
						local l = route.look(id)
						return if l then l.emoji else nil
					end,
					size = 16,
					project = id,
				},
				label = function(): string
					local now = project_of(id)
					return if now then now.name else ""
				end,
				tooltip = function(): string
					local now = project_of(id)
					return if now then now.path else ""
				end,
			}
		end, { w_full = true }),
		ui.show(function(): boolean
			return branch() ~= ""
		end, ui.column {
			w_full = true,
			PanelHome.Row {
				id = "panel-home-branch",
				icon = "git-branch",
				label = branch,
				tooltip = branch,
				trail = ui.row {
					id = "panel-home-branch-slot",
					shrink = 0,
					items = "center",
					provide = { panel_branch = branch_info },
					ui.slot("zeron.panel.branch", { direction = "row", items = "center" }),
				},
			},
			ui.column {
				id = "panel-home-details",
				w_full = true,
				provide = { panel_details = branch_info },
				ui.slot("zeron.panel.details", { w_full = true }),
			},
		}),
	}
end

local function actions(props: Props, sid: string): Node
	local bound = Actions.bind(function(): string?
		return sid
	end, props.open_action)
	local now, list, imports, can_run, run, edit = bound.now, bound.list, bound.imports, bound.can_run, bound.run, bound.edit
	local action_icon = Actions.icon
	local function action_row(_a: any, _i: State<number>, a: State<any>): Node
		local gear_ring = PanelHome.inner(6)
		local hovered = ui.use_state(false)
		local gear_focused = ui.use_state(false)
		return ui.row {
			on_hover = function(inside: boolean)
				hovered:set(inside)
			end,
			class = "panel-home-action",
			w_full = true,
			h = PanelHome.ROW_H,
			role = "button",
			label = function(): string
				return locale.s("panel.home.run_named", { name = a:get().name })
			end,
			focusable = true,
			cursor = function(): string
				return if can_run() then "pointer" else "default"
			end,
			opacity = function(): number
				return if can_run() then 1 else 0.5
			end,
			px = "$space.2",
			pr = "$space.1",
			gap = "$space.3",
			items = "center",
			rounded = PanelHome.ROW_RADIUS,
			color = "$text.primary",
			hover = { bg = "$hover" },
			focus = require("@ds/control").ring,
			on_click = function()
				run(a:peek())
			end,
			on_key = function(e: any): boolean?
				if (e.key == "Enter" or e.key == " ") and not (e.cmd or e.ctrl or e.alt) then
					run(a:peek())
					return true
				end
				return nil
			end,
			ui.row {
				w = PanelHome.ICON,
				h = PanelHome.ICON,
				shrink = 0,
				items = "center",
				justify = "center",
				color = "$text.secondary",
				ui.presence(function(): string
					return action_icon(a:get().icon)
				end, function(n: string): Node
					return Icon { name = n :: Icon.Name, size = 16 }
				end),
			},
			ui.text {
				function(): string
					local now_a = a:get()
					return if now_a.setup then locale.s("panel.home.setup_suffix", { name = now_a.name }) else now_a.name
				end,
				literal = true,
				grow = 1,
				min_w = 0,
				truncate = true,
				text_size = "$font.size.md",
			},
			ds.IconButton {
				class = "panel-home-edit-action",
				icon = "settings-minimalistic",
				label = function(): string
					return locale.s("panel.home.edit_named", { name = a:get().name })
				end,
				tooltip = locale.s("panel.home.edit_action"),
				tooltip_side = "left",
				size = "md",
				tone = "quiet",
				rounded = gear_ring,
				opacity = function(): number
					return if hovered:get() or gear_focused:get() then 1 else 0
				end,
				on_focus = function()
					gear_focused:set(true)
				end,
				on_blur = function()
					gear_focused:set(false)
				end,
				on_click = function()
					edit(a:peek())
				end,
			},
		}
	end
	local function import_row(_d: any, _i: State<number>, d: State<any>): Node
		return ui.row {
			class = "panel-home-import",
			w_full = true,
			h = PanelHome.ROW_H,
			role = "button",
			label = function(): string
				return locale.s("panel.home.import_named", { name = d:get().name })
			end,
			focusable = true,
			cursor = "pointer",
			px = "$space.2",
			gap = "$space.3",
			items = "center",
			rounded = PanelHome.ROW_RADIUS,
			color = "$text.primary",
			hover = { bg = "$hover" },
			focus = require("@ds/control").ring,
			on_click = function()
				edit({ name = d:peek().name, command = d:peek().command, icon = d:peek().icon, setup = d:peek().setup })
			end,
			on_key = function(e: any): boolean?
				if (e.key == "Enter" or e.key == " ") and not (e.cmd or e.ctrl or e.alt) then
					edit({ name = d:peek().name, command = d:peek().command, icon = d:peek().icon, setup = d:peek().setup })
					return true
				end
				return nil
			end,
			ui.row {
				w = PanelHome.ICON,
				h = PanelHome.ICON,
				shrink = 0,
				items = "center",
				justify = "center",
				color = "$text.tertiary",
				ui.presence(function(): string
					return action_icon(d:get().icon)
				end, function(n: string): Node
					return Icon { name = n :: Icon.Name, size = 16 }
				end),
			},
			ui.text {
				function(): string
					return d:get().name
				end,
				literal = true,
				grow = 1,
				min_w = 0,
				truncate = true,
				text_size = "$font.size.md",
				color = "$text.secondary",
			},
			ds.Badge { locale.t("panel.home.import") },
		}
	end
	local function note(text: () -> string): Node
		return ui.text {
			text,
			literal = true,
			w_full = true,
			px = "$space.2",
			py = "$space.1",
			wrap = true,
			text_size = "$font.size.sm",
			color = "$text.tertiary",
		}
	end

	return ui.show(function(): boolean
		local s = now()
		return bound.place() ~= nil and not (s and s.state == "unsupported")
	end, ui.column {
		id = "panel-home-actions",
		w_full = true,
		gap = "$zeron.list.gap",
		PanelHome.Heading { label = locale.t("panel.home.actions") },
		ui.show(function(): boolean
			local s = now()
			return (s == nil or s.state == "loading") and #list:get() == 0
		end, note(function(): string
			return locale.s("panel.home.actions_loading")
		end)),
		ui.show(function(): boolean
			local s = now()
			return s ~= nil and s.state == "failed"
		end, ui.column {
			w_full = true,
			gap = "$zeron.list.gap",
			note(function(): string
				local s = now()
				return if s and s.message then s.message else ""
			end),
			PanelHome.Row {
				id = "panel-home-actions-retry",
				icon = "refresh",
				label = locale.t("panel.home.retry"),
				tone = "muted",
				on_click = bound.retry,
			},
		}),
		ui.each(list, action_row, {
			key = function(a: any): string
				return a.id
			end,
			w_full = true,
			gap = "$zeron.list.gap",
		}),
		ui.each(imports, import_row, {
			key = function(d: any): string
				return d.name
			end,
			w_full = true,
			gap = "$zeron.list.gap",
		}),
		ui.show(function(): boolean
			local s = now()
			return s ~= nil and s.snapshot ~= nil and s.snapshot.issue ~= nil
		end, note(function(): string
			local s = now()
			return if s and s.snapshot and s.snapshot.issue then s.snapshot.issue else ""
		end)),
		PanelHome.Row {
			id = "panel-home-add-action",
			icon = "plus",
			label = locale.t("panel.home.add_action"),
			tone = "muted",
			on_click = function()
				edit(nil)
			end,
		},
		bound.dialogs,
	})
end

local function lanes(props: Props, sid: string): Node
	local function in_sidecar(): boolean
		return panel_state.sidecar_holds:get() == sid
	end
	local function fold(part: string): () -> boolean
		return function(): boolean
			return folds:get()[`{sid}/{part}`] ~= true
		end
	end
	local function toggle(part: string): () -> ()
		return function()
			local k = `{sid}/{part}`
			folds:set_key(k, if folds:peek()[k] == true then nil else true)
		end
	end
	local function group_open(part: string): (key: string) -> boolean
		return function(key: string): boolean
			return folds:get()[`{sid}/{part}/g/{key}`] ~= true
		end
	end
	local function group_toggle(part: string): (key: string) -> ()
		return function(key: string)
			local k = `{sid}/{part}/g/{key}`
			folds:set_key(k, if folds:peek()[k] == true then nil else true)
		end
	end
	local function shown_whole(part: string): (key: string) -> boolean
		return function(key: string): boolean
			return whole:get()[`{sid}/{part}/{key}`] == true
		end
	end
	local function show_whole(part: string): (key: string, on: boolean) -> ()
		return function(key: string, on: boolean)
			whole:set_key(`{sid}/{part}/{key}`, if on then true else nil)
		end
	end
	local function view(): { [string]: any }
		local v = sidebar_view:get()
		return if type(v) == "table" then v else {}
	end
	local function project_data(id: string?): any
		local p = project_of(id)
		local l = if p then route.look(p.id) else nil
		return if p then { id = p.id, name = p.name, hue = if l then l.hue else route.hue(p.id), src = if l then l.src else nil, emoji = if l then l.emoji else nil } else nil
	end
	local function device_data(id: string?): any
		local d = device_of(id)
		if d then
			if d.cloud or d.platform == "cloud" then
				return { id = "cloud", name = d.name, here = false, cloud = true }
			end
			return { id = d.id, name = d.name, here = d.here }
		end
		if id and (id == "cloud" or string.sub(id, 1, 6) == "cloud-") then
			return { id = "cloud", name = locale.s("settings.projects.cloud"), here = false, cloud = true }
		end
		return if id then { id = "none", name = locale.s("ds.sidebar.unknown_device") } else nil
	end
	local function showing(id: string, status: string?, at: number?): string?
		if (status == "done" or status == "failed") and not lanes_seen.unseen({ id = id, status = status, at = at }) then
			return nil
		end
		return status
	end
	local side = ui.computed(function(): { any }
		local out = {}
		local parent = chat_of(sid)
		local project = if parent then parent.project else nil
		for _, c in (if props.side then props.side(sid) else {}) do
			if c.yours == false then
				continue
			end
			table.insert(out, {
				id = c.id,
				title = c.title,
				status = showing(c.id, c.status, c.updated),
				agent = c.agent,
				at = c.updated,
				created = c.created,
				child = c,
				project = project_data(project),
				device = device_data(c.device),
			})
		end
		return out
	end)
	local subs = ui.computed(function(): { any }
		local s = store.session:get()
		if not s or s.id ~= sid or not props.subagents then
			return {}
		end
		local parent = chat_of(sid)
		local harness = if parent then parent.agent else nil
		local project = project_data(if parent then parent.project else nil)
		local device = device_data(if parent then parent.device else nil)
		local out = {}
		for _, a in props.subagents() do
			table.insert(out, {
				id = a.ref,
				title = a.title,
				status = showing(a.ref, a.status, a.at),
				agent = a.agent or harness,
				at = a.at,
				created = a.at,
				sub = a,
				project = project,
				device = device,
			})
		end
		return out
	end)
	local function side_menu(l: any): { any }?
		local sidebar: any = boundary.load("@app/screens/shell/sidebar")
		if sidebar and sidebar.session_menu then
			return sidebar.session_menu(l.id)
		end
		return nil
	end
	local function side_archive(l: any)
		local sidebar: any = boundary.load("@app/screens/shell/sidebar")
		if sidebar and sidebar.archive then
			sidebar.archive(l.id)
		end
	end
	local function unread(): { any }
		local out = {}
		for _, list in { side:get(), subs:get() } do
			for _, l in list do
				if l.status == "done" or l.status == "failed" then
					table.insert(out, { id = l.id, at = l.at })
				end
			end
		end
		return out
	end
	local function lanes_options(): { any }
		local waiting = unread()
		return {
			{
				label = locale.s("panel.home.working_first"),
				icon = "status-working",
				checked = function(): boolean
					return working_first:get()
				end,
				keep_open = true,
				on_select = function()
					working_first:set(not working_first:peek())
				end,
			},
			{ separator = true },
			{
				label = locale.s("panel.home.mark_all_read"),
				icon = "check-circle",
				disabled = #waiting == 0,
				on_select = function()
					lanes_seen.mark_all(waiting)
				end,
			},
		}
	end
	local function new_in(groups: { any })
		local new_side = props.new_side_chat
		if not new_side then
			return
		end
		local parent = chat_of(sid)
		local project: string? = if parent then parent.project else nil
		local device: string? = nil
		for _, g in groups do
			if g.kind == "project" then
				local id = string.match(g.key, "project:([^/]+)$")
				project = if id == "none" then "none" else id
			elseif g.kind == "device" then
				local id = string.match(g.key, "device:([^/]+)$")
				if id and id ~= "none" and id ~= "cloud" then
					device = id
				end
			end
		end
		local p = project_of(project)
		if device and p and p.device ~= device then
			local same: string? = nil
			for _, other in sessions.now:peek().projects do
				if other.device == device and (other.name == p.name or other.path == p.path) then
					same = other.id
				end
			end
			project = same
		elseif not device and p then
			device = p.device
		end
		new_side(sid, { project = project, device = device })
	end
	local function new_label(g: any): string
		if g.kind == "device" then
			return locale.s("panel.home.new_side_on", { name = g.name })
		end
		return locale.s("panel.home.new_side_in", { name = g.name })
	end
	local function part(id: string, list: string, label: string, key: string, items: () -> { any }, name: (any) -> string, on_open: (any) -> (), menu: ((any) -> { any }?)?, extra: { icon: (any) -> string? }?, flat: boolean?, archive: ((any) -> ())?, tooltip: ((any) -> string)?, lanes_part: boolean?): Node
		return ui.show(
			function(): boolean
				return #items() > 0
			end,
			PanelHome.Lanes {
				id = id,
				list = list,
				label = locale.t(label),
				open = fold(key),
				on_toggle = toggle(key),
				group_open = group_open(key),
				on_group_toggle = group_toggle(key),
				expanded = shown_whole(key),
				on_expand = show_whole(key),
				view = view :: any,
				flat = flat,
				on_archive = archive,
				tooltip = tooltip,
				icon = if extra then extra.icon :: any else nil,
				menu = menu,
				items = items,
				name = name,
				on_open = on_open,
				working_first = if lanes_part
					then function(): boolean
						return working_first:get()
					end
					else nil,
				options = if lanes_part then lanes_options :: any else nil,
				on_new = if id == "panel-home-side" and props.new_side_chat then new_in :: any else nil,
				new_label = new_label :: any,
			}
		)
	end
	ui.effect(function()
		if props.showing() then
			ui.on_cleanup(Previews.use(sid))
		end
	end)
	local held = Previews.hold(function(): string?
		return sid
	end)
	local ports = ui.computed(function(): { any }
		local out = {}
		for _, sv in held() do
			local host = string.match(sv.url or "", "^%a+://([^/]+)") or ""
			local name = if sv.name and sv.name ~= "" then sv.name else host
			local process = if type(sv.process) == "string" and sv.process ~= "" then sv.process else nil
			table.insert(out, {
				id = `port:{sv.id}:{sv.port}`,
				title = process or name,
				corner = `:{sv.port}`,
				detail = if sv.remote and sv.device and sv.device ~= "" then `{sv.device} · {host}` else host,
				url = sv.url,
				faded = sv.closed == true,
				command = if type(sv.command) == "string" and sv.command ~= "" then sv.command else nil,
				closed = sv.closed == true,
			})
		end
		return out
	end)
	local function port_tip(l: any): string
		local says = l.command or l.url or l.title
		return if l.closed then `{locale.s("panel.home.port_closed")}\n{says}` else says
	end
	local function port_menu(l: any): { any }?
		local url = l.url
		if type(url) ~= "string" or url == "" then
			return nil
		end
		return M.port_menu(url, function()
			if props.open_url then
				props.open_url(sid, url)
			end
		end)
	end
	local trouble = ui.computed(function(): string?
		for _, l in ports:get() do
			if not l.closed then
				return Previews.trouble(sid)
			end
		end
		return nil
	end)
	return ui.column {
		id = "panel-home-lanes",
		w_full = true,
		gap = "$space.3",
		ui.column {
			w_full = true,
			gap = "$zeron.list.gap",
			part("panel-home-ports", "panel-home-port-list", "panel.home.ports", "ports", function(): { any }
				return ports:get()
			end, function(l: any): string
				return locale.s("panel.browser.start.open_preview", { name = l.title })
			end, function(l: any)
				if props.open_url and l.url then
					props.open_url(sid, l.url)
				end
			end, port_menu, {
				icon = function(_l: any): string?
					return "global"
				end,
			}, true, nil, port_tip),
			ui.show(function(): boolean
				return trouble:get() ~= nil
			end, ui.row {
				id = "panel-home-ports-trouble",
				role = "status",
				w_full = true,
				h = 24,
				px = "$space.2",
				items = "center",
				tooltip = Tooltip {
					function(): string
						return trouble:get() or ""
					end,
				},
				ui.text {
					locale.t("panel.home.previews_unavailable"),
					grow = 1,
					min_w = 0,
					truncate = true,
					text_size = "$font.size.sm",
					color = "$zeron.tone.warning.ink",
				},
			}),
		},
		part("panel-home-side", "panel-home-side-list", "panel.home.side_chats", "side", function(): { any }
			return if in_sidecar() then {} else side:get()
		end, function(l: any): string
			return locale.s("panel.home.open_side", { title = l.title })
		end, function(l: any)
			if props.open_side then
				props.open_side(sid, l.child)
			end
		end, side_menu, nil, false, side_archive, nil, true),
		part("panel-home-subagents", "panel-home-subagent-list", "panel.home.subagents", "subagents", function(): { any }
			return if in_sidecar() then {} else subs:get()
		end, function(l: any): string
			return locale.s("panel.home.open_subagent", { title = l.title })
		end, function(l: any)
			if props.open_subagent then
				props.open_subagent(sid, l.sub)
			end
		end, function(l: any): { any }?
			return M.subagent_menu(function()
				if props.open_subagent then
					props.open_subagent(sid, l.sub)
				end
			end)
		end, nil, true, nil, nil, true),
	}
end

function M.port_menu(url: string, open: () -> ()): { any }
	return {
		{ label = locale.s("common.open"), icon = "global", on_select = open },
		{
			label = locale.s("panel.home.port_open_external"),
			icon = "arrow-up-right",
			on_select = function()
				require("@app/screens/panel/browser_api").open_externally(url)
			end,
		},
		{
			label = locale.s("panel.home.port_copy"),
			icon = "copy",
			on_select = function()
				ui.clipboard.write(url)
				ds.toast.show { title = locale.s("panel.home.port_copied"), tone = "success" }
			end,
		},
	}
end

function M.subagent_menu(open: () -> ()): { any }
	return { { label = locale.s("common.open"), icon = "side-chat", on_select = open } }
end

-- ---------------------------------------------------------------------------
-- The page.

type Choice = { id: string, icon: Icon.Name, label: string, key: string, run: () -> (), shown: (() -> boolean)?, row: ((key: string) -> Node)? }

M.Page = ui.component(function(props: Props): Node
	local sid = props.session
	local choices: { Choice } = {
		{ id = "panel-open-browser", icon = "global", label = "panel.empty.browser", key = "B", run = function()
			props.open_kind("browser")
		end },
		{ id = "panel-open-files", icon = "folder-with-files", label = "panel.empty.files", key = "F", run = function()
			props.open_kind("files")
		end },
		{ id = "panel-open-terminal", icon = "terminal", label = "panel.empty.terminal", key = "T", run = function()
			props.open_kind("terminal")
		end },
	}
	if props.key == "no-project" then
		table.remove(choices, 2)
	end
	if sid and props.new_side_chat and props.fork then
		local new_side, fork = props.new_side_chat, props.fork
		table.insert(choices, { id = "panel-open-side-chat", icon = "side-chat", label = "panel.empty.side_chat", key = "S", run = function()
			new_side(sid)
		end })
		table.insert(choices, { id = "panel-open-fork", icon = "git-branch", label = "panel.empty.fork", key = "K", run = function()
			fork(sid)
		end })
	end
	-- A Device tab (gpui's pane tool): while the Device built-in is on, from
	-- a chat on this computer with an engine that has devices, and none open.
	if sid then
		local Device = (require :: any)("@app/screens/device/panel")
		local Builtins = require("@app/screens/plugins/builtins")
		table.insert(choices, {
			id = "panel-open-device",
			icon = "smartphone",
			label = "panel.empty.device",
			key = "D",
			run = function()
				props.open_kind("device")
			end,
			shown = function(): boolean
				if not Builtins.on("device") or Device.unavailable(sid) ~= nil then
					return false
				end
				for _, t in panel_state.of(props.key).tabs do
					if t.kind == "device" then
						return false
					end
				end
				return true
			end,
		})
	end
	if sid then
		local Threads: any = boundary.load("@app/screens/chat/threads")
		if Threads then
			table.insert(choices, { id = "panel-open-threads", icon = "chat-round-line", label = "panel.tab.threads", key = "A", run = function()
				Threads.open(sid)
			end })
		end
		local Review: any = boundary.load("@app/screens/chat/review")
		if Review then
			table.insert(choices, {
				id = "chat-review",
				icon = "checklist",
				label = "chat.review.button",
				key = "R",
				run = function()
					Review.start(sid)
				end,
				shown = function(): boolean
					return Review.reviewable(sid)
				end,
				row = function(key: string): Node
					return Review.Choice { chat = sid, key = key }
				end,
			})
		end
	end
	local letters: { [string]: Letter } = {}
	local rows: { Node } = {}
	for _, c in choices do
		local shown = c.shown
		letters[c.key] = { run = c.run, shown = shown }
		local choice = if c.row then c.row(c.key) else PanelHome.Choice { id = c.id, icon = c.icon, label = locale.t(c.label), key = c.key, on_click = c.run }
		table.insert(rows, if shown then ui.show(shown, choice) else choice)
	end
	local mine: Live = {
		letters = letters,
		showing = props.keys_on or props.showing,
		pass = function(letter: string)
			passed:set({ key = letter, n = passed:peek().n + 1 })
		end,
	}
	live = mine
	ui.on_cleanup(function()
		if live == mine then
			live = nil
		end
	end)

	local parts: { Node } = {}
	if sid then
		-- (Where it runs and its actions stand in the Sidecar while that shows this session.)
		table.insert(parts, ui.presence(function(): string
			return if panel_state.sidecar_holds:get() == sid then "held" else "own"
		end, function(which: string): Node
			if which == "held" then
				return ui.div {}
			end
			return ui.column { w_full = true, gap = "$space.5", info(sid), actions(props, sid) }
		end, { w_full = true }))
	end
	table.insert(
		parts,
		ui.column {
			id = "panel-home-open",
			w_full = true,
			gap = "$zeron.list.gap",
			PanelHome.Heading { label = locale.t("panel.home.open") },
			ui.column {
				hook = "panel.empty",
				w_full = true,
				gap = "$zeron.list.gap",
				table.unpack(rows),
			},
		}
	)
	if sid then
		table.insert(parts, lanes(props, sid))
	end

	local view = ui.ref()
	local block = ui.ref()
	local room = ui.use_state(0)
	local lift = (props.above or 0) / 2 - Dock.hero_offset()
	local function under(): number
		local spare = room:get() - (block.height or 0)
		return ui.raw(math.clamp(2 * lift, 0, math.max(spare, 0)), "the composer's lift, as room under the block")
	end
	return ui.scroll {
		ref = view,
		id = "panel-empty",
		role = "group",
		label = locale.t("panel.home.label"),
		w_full = true,
		grow = 1,
		min_h = 0,
		overscroll = "contain",
		fade = { 24, 24 },
		fade_overflow = true,
		provide = { session = sid, panel_key = passed },
		on_resize = function(size: { w: number, h: number })
			if math.abs(room:peek() - size.h) >= 0.5 then
				room:set(size.h)
			end
		end,
		ui.column {
			w_full = true,
			min_h = function(): number
				return room:get()
			end,
			justify = "center",
			items = "center",
			pb = under,
			ui.column {
				id = "panel-home-block",
				ref = block,
				w_full = true,
				max_w = ui.theme.get("zeron.form.list") :: number?,
				px = "$space.4",
				py = "$space.6",
				gap = "$space.5",
				table.unpack(parts),
			},
		},
	}
end)

return M
