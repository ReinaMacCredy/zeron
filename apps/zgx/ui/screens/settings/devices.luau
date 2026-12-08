-- Settings → Devices: the computers your sessions sync across, the shipping app's Devices (crates/ui settings/devices.rs): this one first, each with its system, t

local ds = require("@ds")
local Menu = require("@ds/menu")
local locale = require("@ds/locale")
local toast = require("@ds/toast")
local status = require("@ds/status")
local sessions = require("@account/sessions")
local search = require("@app/screens/settings/search")
local rename = require("@app/screens/settings/rename_row")
local visits = require("@app/screens/settings/visits")
local add_agent = require("@app/screens/settings/add_agent")

local M = {}

M.ID = "devices"
M.TITLE = "Devices"

search.index(M.ID, ui.t("settings.devices.title"), ui.t("settings.devices.terms"), {
	{ key = "devices", title = ui.t("settings.devices.yours.label"), terms = ui.t("settings.devices.yours.terms") },
	{ key = "devices", title = ui.t("settings.devices.rename_one.label"), terms = ui.t("settings.devices.rename_one.terms") },
	{ key = "devices", title = ui.t("settings.devices.remove_one.label"), terms = ui.t("settings.devices.remove_one.terms") },
	{ key = "device_work", title = ui.t("settings.devices.accept_one.label"), terms = ui.t("settings.devices.accept_one.terms") },
	{ key = "device_projects", title = ui.t("settings.devices.projects_one.label"), terms = ui.t("settings.devices.projects_one.terms") },
})

local PLATFORMS: { [string]: string } = {
	macos = "macOS",
	linux = "Linux",
	windows = "Windows",
	ios = "iOS",
	android = "Android",
}

function M.describe(d: sessions.Device, now: number): string
	local parts = { PLATFORMS[d.platform] or d.platform }
	if d.version then
		table.insert(parts, `v{d.version}`)
	end
	if d.here then
		return table.concat(parts, " · ")
	elseif d.online then
		table.insert(parts, ui.t("settings.devices.online"):get())
	elseif d.seen then
		table.insert(parts, ui.t("settings.devices.last_seen", { ago = status.ago(math.max(0, now - d.seen)) }):get())
	else
		table.insert(parts, ui.t("settings.devices.offline"):get())
	end
	return table.concat(parts, " · ")
end


local renaming = ui.state("settings_device_renaming", "")
local new_name = ui.state("settings_device_name", "")
local removing = ui.state("settings_device_removing", "")
local removing_name = ui.state("settings_device_removing_name", "")
local removing_open = ui.state("settings_device_removing_open", false)
local removing_busy = ui.state("settings_device_removing_busy", false)
local pending = ui.state("settings_device_pending_names", {} :: { [string]: string })

local function device(id: string): sessions.Device?
	for _, d in sessions.devices:get() or {} do
		if d.id == id then
			return d
		end
	end
	return nil
end

local function trimmed(s: string): string
	return string.match(s, "^%s*(.-)%s*$") or ""
end

local function name_of(d: sessions.Device): string
	return pending:get()[d.id] or d.name
end

local function set_pending(id: string, name: string?)
	pending:set_key(id, name)
end

ui.effect(function()
	local waiting = pending:get()
	for id, name in waiting do
		local d = device(id)
		if not d or d.name == name then
			set_pending(id, nil)
		end
	end
end)

local function why(err: any): string
	local word = if type(err) == "string" then err elseif type(err) == "table" or type(err) == "userdata" then err.message else nil
	if word == "offline" then
		return ui.t("settings.engine.offline"):get()
	elseif word == "online" then
		return ui.t("settings.devices.online_now"):get()
	elseif word == "outdated" then
		return ui.t("settings.engine.outdated"):get()
	end
	return ui.t("settings.devices.try_later"):get()
end

local function save_rename(id: string)
	local name = trimmed(new_name:peek())
	renaming:set("")
	local d = device(id)
	if not d or name == "" or name == name_of(d) then
		return
	end
	set_pending(id, name)
	sessions.rename_device(id, name):after(function() end, function(err: any)
		set_pending(id, nil)
		toast.show { title = ui.t("settings.devices.couldnt_rename"):get(), body = why(err), tone = "danger" }
	end)
end

local function remove()
	local id = removing:peek()
	if id == "" or removing_busy:peek() then
		return
	end
	removing_busy:set(true)
	sessions.remove_device(id):after(function()
		ui.batch(function()
			removing_busy:set(false)
			removing_open:set(false)
		end)
	end, function(err: any)
		ui.batch(function()
			removing_busy:set(false)
			removing_open:set(false)
		end)
		toast.show { title = ui.t("settings.devices.couldnt_remove"):get(), body = why(err), tone = "danger" }
	end)
end

M.icon = sessions.device_icon
local icon_of = M.icon

function M.picker(shown: () -> string?, choose: (id: string) -> (), extra: (() -> { any })?): Node
	local function computers(): { sessions.Device }
		return sessions.computers(sessions.devices:get(), true)
	end
	local function here(): string
		for _, d in sessions.devices:get() or {} do
			if d.here then
				return d.id
			end
		end
		return ""
	end
	local function extras(): { any }
		return if extra then extra() else {}
	end
	return ui.show(
		function(): boolean
			return #computers() > 1 or #extras() > 0
		end,
		ui.component(function(): Node
			local chosen = ui.use_state(shown() or here())
			ui.effect(function()
				local id = shown() or here()
				if id ~= chosen:peek() then
					chosen:set(id)
				end
			end)
			return ds.Select {
				value = chosen,
				name = ui.t("settings.providers.device"),
				size = "sm",
				w = 200,
				options = function(): { any }
					local options = {}
					for _, d in computers() do
						table.insert(options, {
							value = d.id,
							label = d.name,
							icon = icon_of(d.platform),
							description = if not d.here and d.online == false then ui.t("settings.devices.offline") else nil,
						})
					end
					for _, e in extras() do
						table.insert(options, e)
					end
					return options
				end,
				on_change = choose,
			}
		end)({})
	)
end

local clock: State<number> = ui.state("settings_devices_clock", 0)
local open_id = ui.state("settings_devices_open", "")
local profiles = ui.state("settings_devices_profiles", {} :: { [string]: any })
local asking = ui.state("settings_devices_forget_asking", "")
local forgetting = ui.state("settings_devices_forgetting", false)

local function accepts_work(d: sessions.Device): boolean
	return d.work == true and d.work_off ~= true
end

local function projects_on(id: string): number
	local n = 0
	for _, p in sessions.projects:get() or {} do
		if p.device == id then
			n += 1
		end
	end
	return n
end

local function running_on(id: string): number
	local now = sessions.now:get()
	local n = 0
	for _, c in now.chats or {} do
		if c.device == id and c.status == "working" then
			n += 1
		end
	end
	for _, kids in now.children or {} do
		for _, c in kids do
			if c.device == id and c.status == "working" then
				n += 1
			end
		end
	end
	return n
end

local function words_of(err: any): string
	local word = if type(err) == "string" then err elseif type(err) == "table" or type(err) == "userdata" then err.message else nil
	if word == "offline" then
		return ui.t("settings.engine.offline"):get()
	elseif type(word) ~= "string" or word == "" then
		return ui.t("settings.devices.try_later"):get()
	end
	return word
end

local function load_profile(d: sessions.Device)
	if not d.here and not d.online then
		profiles:set_key(d.id, { state = "unread" })
		return
	end
	profiles:set_key(d.id, { state = "loading" })
	local ok, asked = pcall(sessions.device_profile, d.id)
	if not ok then
		profiles:set_key(d.id, { state = "unread" })
		return
	end
	asked:after(function(p: any)
		profiles:set_key(d.id, if type(p) == "table" then { state = "ready", profile = p } else { state = "unread" })
	end, function()
		profiles:set_key(d.id, { state = "unread" })
	end)
end

function M.open(id: string)
	asking:set("")
	open_id:set(id)
end

local function shared_size(bytes: number): string
	return (require("@app/screens/chat/shared") :: any).size_label(bytes)
end

local function device_row(_d: sessions.Device, _i: number, d: State<sessions.Device>): Node
	local id = d:peek().id
	local menu_open = ui.use_state(false)
	local trigger = ui.ref()
	local function editing(): boolean
		return renaming:get() == id
	end
	local function refocus()
		ui.after(0, function()
			local el = trigger:peek()
			if el then
				el:focus()
			end
		end)
	end
	local more = ds.IconButton {
		icon = "more-horizontal",
		label = ui.t("settings.devices.more_for", { name = d:peek().name }),
		size = "md",
		tone = "quiet",
		on_click = function()
			menu_open:set(not menu_open:peek())
		end,
	}
	local function online(): boolean
		return d:get().online == true
	end
	local remove_row = Menu.Row {
		icon = "trash-bin-minimalistic",
		label = locale.s("settings.devices.remove"),
		danger = true,
		on_click = function()
			menu_open:set(false)
			removing:set(id)
			removing_name:set(name_of(d:peek()))
			removing_open:set(true)
		end,
	}
	local remove_later = Menu.Row {
		icon = "trash-bin-minimalistic",
		label = locale.s("settings.devices.remove"),
		description = locale.s("settings.devices.remove_online"),
		disabled = true,
	}
	local menu = ui.menu(Menu.panel {
		open = menu_open,
		anchor = more,
		placement = { side = "bottom", align = "end", offset = 4 },
		w = 232,
		Menu.Group {
			Menu.Row {
				icon = "pen",
				label = locale.s("settings.devices.rename"),
				on_click = function()
					menu_open:set(false)
					new_name:set(name_of(d:peek()))
					renaming:set(id)
				end,
			},
		},
		if d:peek().here
			then nil
			else ui.column {
				w_full = true,
				Menu.Rule {},
				Menu.Group {
					ui.show(function(): boolean
						return not online()
					end, remove_row),
					ui.show(online, remove_later),
				},
			},
	})
	local icon = icon_of(d:peek().platform)
	local function running(): number
		return running_on(id)
	end
	local words = ui.row {
		shrink = 0,
		gap = "$space.2",
		items = "center",
		ui.show(function(): boolean
			return running() > 0
		end, ui.row {
			gap = "$space.1",
			items = "center",
			status.Loading { ink = "$zeron.status.dot.working", size = 11 },
			ui.text {
				function(): string
					return ui.t("settings.devices.running", { n = running() }):get()
				end,
				text_size = "$font.size.sm",
				line_height = "$font.line.sm",
				color = "$text.primary",
			},
		}),
		ui.text {
			function(): string
				local d_ = d:get()
				local work = ui.t(if accepts_work(d_) then "settings.devices.accepts" else "settings.devices.refuses"):get()
				local words = `{work} · {ui.t("settings.devices.projects_n", { n = projects_on(id) }):get()}`
				return if running() > 0 then `· {words}` else words
			end,
			id = `device-words-{id}`,
			text_size = "$font.size.sm",
			line_height = "$font.line.sm",
			color = "$text.secondary",
		},
		-- (Its own: a click on the menu doesn't open the device.)
		ui.div { ref = trigger, on_click = function() end, menu },
		ui.div { color = "$text.tertiary", aria_hidden = true, ds.Icon { name = "alt-arrow-right", size = 14 } },
	}
	return rename.Row {
		row = ui.div {
			id = `device-row-{id}`,
			w_full = true,
			role = "button",
			label = ui.t("settings.devices.open", { name = d:peek().name }),
			focusable = true,
			cursor = "pointer",
			hover = { bg = "$hover" },
			active = { bg = "$pressed" },
			focus = { outline = "$zeron.focus.width", outline_color = "$zeron.focus.ring", outline_offset = -2 },
			on_click = function()
				M.open(id)
			end,
			ds.Settings.Row {
				label = function(): string
					return name_of(d:get())
				end,
				description = function(): string
					return M.describe(d:get(), clock:get())
				end,
				lead = rename.lead(icon),
				truncate = true,
				control = words,
			},
		},
		lead = function(): Node
			return rename.lead(icon)
		end,
		editing = editing,
		value = new_name,
		name = ui.t("settings.devices.name_of", { name = d:peek().name }),
		can_save = function(): boolean
			return trimmed(new_name:get()) ~= ""
		end,
		on_save = function()
			save_rename(id)
			refocus()
		end,
		on_cancel = function()
			renaming:set("")
			refocus()
		end,
	}
end

local function list_kind(list: State<{ sessions.Device }>): string
	if #list:get() > 0 then
		return "devices"
	end
	local s = sessions.state:get()
	return if s == "offline" then "offline" elseif s == "ready" then "none" else "loading"
end

local function each(list: State<{ sessions.Device }>): Node
	return ds.Settings.Each(list, device_row, {
		key = function(d: sessions.Device): string
			return d.id
		end,
	})
end

local function list_page(): Node
	local list = ui.computed(function(): { sessions.Device }
		return sessions.computers(sessions.devices:get())
	end)
	local here = ui.computed(function(): { sessions.Device }
		local out = {}
		for _, d in list:get() do
			if d.here then
				table.insert(out, d)
			end
		end
		return out
	end)
	local others = ui.computed(function(): { sessions.Device }
		local out = {}
		for _, d in list:get() do
			if not d.here then
				table.insert(out, d)
			end
		end
		return out
	end)
	return ds.Settings.Page {
		title = ui.t("settings.devices.title"),
		description = ui.t("settings.devices.description"),
		search.anchor(
			"devices",
			ds.Settings.Section {
				ui.presence(function(): string
					return list_kind(list)
				end, function(kind: string): Node
					if kind == "loading" then
						return ui.column {
							w_full = true,
							label = ui.t("common.loading"),
							live = "polite",
							ds.Settings.Group {
								ds.SkeletonRow { trail = 28 },
								ds.SkeletonRow { title = 110, line = 180, trail = 28 },
							},
						}
					elseif kind == "offline" then
						return ds.Callout {
							tone = "danger",
							title = ui.t("settings.devices.offline_title") :: any,
							body = ui.t("settings.engine.offline") :: any,
						}
					elseif kind == "none" then
						return ds.EmptyState {
							icon = "laptop",
							title = ui.t("settings.devices.empty_title"),
							body = ui.t("settings.devices.empty_body"),
							size = "sm",
						}
					end
					return ui.column {
						w_full = true,
						gap = "$space.6",
						ui.show(function(): boolean
							return #here:get() > 0
						end, ds.Settings.Section { title = ui.t("settings.devices.this_device"), each(here) }),
						ui.show(function(): boolean
							return #others:get() > 0
						end, ds.Settings.Section { title = ui.t("settings.devices.others"), each(others) }),
					}
				end, { w_full = true, enter = { opacity = { 0, 1 }, duration = 120 }, exit = { opacity = 0, duration = 60 }, mode = "wait" }),
			}
		),
	}
end

local function line(text: () -> string, color: string?): Node
	return ui.text {
		text,
		px = ds.Settings.inset(),
		text_size = "$font.size.sm",
		line_height = "$font.line.sm",
		color = color or "$text.secondary",
		wrap = true,
	}
end

local function accept_row(d: () -> sessions.Device, read: () -> boolean): Node
	return ui.component(function(): Node
		local on = ui.use_state(read())
		ui.effect(function()
			local v = read()
			if v ~= on:peek() then
				on:set(v)
			end
		end)
		local here = d().here
		local switch = ds.Switch {
			value = on,
			label = ui.t("settings.devices.accept"),
			disabled = not here,
			on_change = function(v: boolean)
				local id = d().id
				if not here then
					on:set(read())
					return
				end
				sessions.set_accept_work(v):after(function()
					local now = profiles:peek()[id]
					if now and now.profile then
						local p = table.clone(now.profile)
						p.accepts = v
						profiles:set_key(id, { state = now.state, profile = p })
					end
				end, function(err: any)
					on:set(read())
					toast.show { title = ui.t("settings.devices.couldnt_switch"):get(), body = words_of(err), tone = "danger" }
				end)
			end,
		}
		return search.anchor(
			"device_work",
			ds.Settings.Row {
				label = ui.t("settings.devices.accept"),
				description = function(): string
					if here then
						return ui.t("settings.devices.accept_body"):get()
					end
					return ui.t("settings.devices.accept_elsewhere", { device = name_of(d()) }):get()
				end,
				control = if here then switch else ui.div { opacity = "$zeron.disabled", switch },
			}
		)
	end)()
end

local function forget(device_id: string, p: any)
	if forgetting:peek() then
		return
	end
	forgetting:set(true)
	sessions.forget_project(p.id):after(function()
		ui.batch(function()
			forgetting:set(false)
			asking:set("")
			local now = profiles:peek()[device_id]
			if now and now.profile then
				local kept = {}
				for _, q in now.profile.projects or {} do
					if q.id ~= p.id then
						table.insert(kept, q)
					end
				end
				local next = table.clone(now.profile)
				next.projects = kept
				profiles:set_key(device_id, { state = now.state, profile = next })
			end
		end)
	end, function(err: any)
		ui.batch(function()
			forgetting:set(false)
			asking:set("")
		end)
		toast.show { title = ui.t("settings.devices.couldnt_forget", { project = p.name }):get(), body = words_of(err), tone = "danger" }
	end)
end

local function project_row(d: () -> sessions.Device, p: any): Node
	local can_forget = d().here and p.kept
	local function asked(): boolean
		return asking:get() == p.id
	end
	local said = if p.kept
		then (if type(p.bytes) == "number" then shared_size(p.bytes) else "")
		else ui.t("settings.devices.lives_here"):get()
	return ui.column {
		id = `device-project-{p.id}`,
		w_full = true,
		ds.Settings.Row {
			label = p.name,
			description = p.path,
			icon = "folder",
			truncate = true,
			control = ui.row {
				gap = "$space.3",
				items = "center",
				ui.text { said, text_size = "$font.size.sm", line_height = "$font.line.sm", color = "$text.secondary" },
				if can_forget
					then ds.Button {
						ui.t("settings.devices.forget"),
						label = ui.t("settings.devices.forget_one", { project = p.name }),
						tone = "ghost",
						size = "xs",
						on_click = function()
							asking:set(if asked() then "" else p.id)
						end,
					}
					else nil,
			},
		},
		if can_forget
			then ui.show(asked, ui.row {
				id = `device-forget-{p.id}`,
				w_full = true,
				px = "$space.4",
				pb = "$space.3",
				gap = "$space.2",
				items = "center",
				ui.text {
					function(): string
						return ui.t("settings.devices.forget_ask", { project = p.name, device = name_of(d()) }):get()
					end,
					grow = 1,
					basis = 0,
					min_w = 0,
					text_size = "$font.size.sm",
					line_height = "$font.line.sm",
					color = "$text.secondary",
					wrap = true,
				},
				ds.Button {
					ui.t("common.cancel"),
					tone = "secondary",
					size = "xs",
					on_click = function()
						asking:set("")
					end,
				},
				ds.Button {
					ui.t("settings.devices.forget"),
					tone = "danger",
					size = "xs",
					busy = forgetting,
					on_click = function()
						forget(d().id, p)
					end,
				},
			})
			else nil,
	}
end

local function device_page(id: string): Node
	return ui.component(function(): Node
		local known = device(id) :: sessions.Device
		local function d(): sessions.Device
			local now = device(id)
			if now then
				known = now
			end
			return known
		end
		local function up(): boolean
			local now = device(id)
			return now ~= nil and (now.here or now.online == true)
		end
		local last: boolean? = nil
		ui.effect(function()
			local now = up()
			if now ~= last then
				last = now
				load_profile(d())
			end
		end)
		local function got(): any
			return profiles:get()[id] or { state = "loading" }
		end
		local function accepts(): boolean
			local p = got().profile
			if p and p.accepts ~= nil then
				return p.accepts == true
			end
			return accepts_work(d())
		end
		local function knows_work(): boolean
			return got().profile ~= nil or d().work == true
		end
		local projects = ui.computed(function(): { any }
			local p = got().profile
			return if p then p.projects or {} else {}
		end)
		local function agents(): string
			local p = got().profile or {}
			local names = table.clone(p.agents or {})
			for _, n in p.signed_out or {} do
				table.insert(names, ui.t("settings.devices.agent_signed_out", { name = n }):get())
			end
			return if #names > 0 then table.concat(names, ", ") else ui.t("settings.devices.none_found"):get()
		end
		local function toolchains(): string
			local t = (got().profile or {}).toolchains or {}
			return if #t > 0 then table.concat(t, ", ") else ui.t("settings.devices.none_found"):get()
		end
		local function body(state: string): Node
			if state == "loading" then
				return ui.column {
					w_full = true,
					label = ui.t("common.loading"),
					live = "polite",
					ds.Settings.Group {
						ds.SkeletonRow { title = 90, line = 200 },
						ds.SkeletonRow { title = 70, line = 160 },
						ds.SkeletonRow { title = 220, line = 260, trail = 40 },
					},
				}
			elseif state == "unread" then
				return ui.column {
					w_full = true,
					gap = "$space.4",
					ui.show(knows_work, ds.Settings.Group { accept_row(d, accepts) }),
					line(function(): string
						local now = device(id)
						local key = if now and not now.here and not now.online then "settings.devices.unread_offline" else "settings.devices.unread"
						return ui.t(key, { device = if now then name_of(now) else "" }):get()
					end),
				}
			end
			return ui.column {
				w_full = true,
				gap = "$space.6",
				ds.Settings.Group {
					ds.Settings.Row { label = ui.t("settings.devices.toolchains"), description = toolchains },
					ds.Settings.Row { label = ui.t("settings.devices.agents"), description = agents },
					accept_row(d, accepts),
				},
				search.anchor(
					"device_projects",
					ds.Settings.Section {
						title = ui.t("settings.devices.projects_here"),
						ui.presence(function(): string
							return if #projects:get() > 0 then "some" else "none"
						end, function(kind: string): Node
							if kind == "none" then
								return line(function(): string
									return ui.t("settings.devices.no_projects"):get()
								end, "$text.tertiary")
							end
							return ds.Settings.Each(projects, function(p: any): Node
								return project_row(d, p)
							end, {
								key = function(p: any): string
									return p.id
								end,
							})
						end, { w_full = true, enter = { opacity = { 0, 1 }, duration = 120 }, exit = { opacity = 0, duration = 60 }, mode = "wait" }),
					}
				),
			}
		end
		return add_agent.sub_page(
			add_agent.back(ui.t("settings.devices.title"), "", {
				go = function()
					M.open("")
				end,
				device = function(): string
					return ""
				end,
			}),
			ds.Settings.Page {
				title = function(): string
					return name_of(d())
				end,
				description = function(): string
					return M.describe(d(), clock:get())
				end,
				ui.presence(function(): string
					return got().state
				end, body, { w_full = true, enter = { opacity = { 0, 1 }, duration = 120 }, exit = { opacity = 0, duration = 60 }, mode = "wait" }),
			}
		)
	end)()
end

local LIT_HERE = { device_work = true, device_projects = true }

function M.view(): Node
	visits.once("devices", function()
		if not LIT_HERE[search.lit:peek() or ""] then
			M.open("")
		end
	end)
	ui.effect(function()
		if LIT_HERE[search.lit:get() or ""] then
			local here = sessions.here:get()
			if here and device(here) then
				M.open(here)
			end
		end
	end)
	clock = ui.use_state(os.time())
	ui.every(60000, function()
		clock:set(os.time())
		return true
	end)
	return ui.column {
		w_full = true,
		items = "center",
		ui.presence(function(): string
			local id = open_id:get()
			return if id ~= "" and device(id) then id else ""
		end, function(id: string): Node
			return ui.column { w_full = true, items = "center", if id == "" then list_page() else device_page(id) }
		end, { w_full = true, enter = { opacity = { 0, 1 }, y = { 6, 0 }, duration = 160 }, exit = { opacity = 0, duration = 80 }, mode = "wait" }),
		ds.Dialog {
			open = removing_open,
			title = (function(): string
				return ui.t("settings.devices.remove_title", { name = removing_name:get() }):get()
			end) :: any,
			body = ui.t("settings.devices.remove_body"),
			tone = "danger",
			size = "sm",
			confirm = {
				label = ui.t("settings.devices.remove_confirm"),
				keep_open = true,
				busy = function(): boolean
					return removing_busy:get()
				end,
				on_click = remove,
			},
		},
	}
end

return M
