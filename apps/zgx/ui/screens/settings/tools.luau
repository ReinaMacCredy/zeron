-- Settings → Tools: gpui's settings/tools.rs on the engine's tool settings (Compaction's states) and zeron_proto's groups (`settings.tool_groups`).

local ds = require("@ds")
local host = require("@app/screens/settings/host")
local search = require("@app/screens/settings/search")
local visits = require("@app/screens/settings/visits")
local compaction = require("@app/screens/settings/compaction")
local route = require("@app/screens/shell/route")
local Computer = require("@app/screens/settings/computer")
local DeviceHub = require("@app/screens/settings/device_hub")
local chat = require("@app/screens/chat/store")

local M = {}

M.ID = "tools"
M.TITLE = "Tools"

search.index(M.ID, ui.t("settings.tools.title"), ui.t("settings.tools.terms"), {
	{ key = "tools_all", title = ui.t("settings.tools.all_on"), terms = ui.t("settings.tools.all_terms") },
	{ key = "tools_groups", title = ui.t("settings.tools.groups"), terms = ui.t("settings.tools.groups_terms") },
	{ key = "tools_advisor", title = ui.t("settings.tools.advisor.title"), terms = ui.t("settings.tools.advisor.terms") },
})

local tools = compaction.tools
local groups = ui.state("settings_tools_groups", nil :: { any }?)
local open_groups = ui.state("settings_tools_open", {} :: { [string]: boolean })
local saving = ui.state("settings_tools_saving", 0)
local failed = ui.state("settings_tools_failed", nil :: string?)
local ICONS: { [string]: string } = {
	threads = "chat-round-line",
	workspace = "terminal",
	delegation = "bot",
	pages = "global",
	devices = "smartphone",
	browser = "global",
	computer = "computer-cursor",
	plugins = "widget",
}

local function engine_settings(): any?
	local t = tools:get()
	return t and t.settings
end

local function read_tools()
	compaction.engine("GetToolSettings"):after(function(v: any)
		tools:set(v)
		failed:set(nil)
	end, function(err: any)
		failed:set(compaction.says(err))
	end)
end

-- The engine's AdvisorSettings: { enabled, harness?, model? }.
local advisor = ui.state("settings_tools_advisor", nil :: any)
local advisor_failed = ui.state("settings_tools_advisor_failed", nil :: string?)

local function read_advisor()
	compaction.engine("GetAdvisorSettings"):after(function(v: any)
		advisor:set(v)
		advisor_failed:set(nil)
	end, function(err: any)
		advisor_failed:set(compaction.says(err))
	end)
end

local function set_advisor(enabled: boolean, harness: string?, model: string?)
	local before = advisor:peek()
	if not before then
		return
	end
	local next = { enabled = enabled, harness = harness, model = model }
	advisor:set(next)
	compaction.engine("SetAdvisorSettings", next):after(function(v: any)
		if v ~= nil then
			advisor:set(v)
		end
		advisor_failed:set(nil)
	end, function(err: any)
		advisor:set(before)
		advisor_failed:set(ui.t("settings.tools.couldnt_save", { error = compaction.says(err) }):get())
	end)
end

local function load()
	read_tools()
	read_advisor()
	Computer.load()
	DeviceHub.load()
	if chat.catalog:peek().state ~= "ready" then
		chat.load_catalog()
	end
end

type Own = { page: string, read: () -> boolean?, editable: () -> boolean, write: (on: boolean) -> () }
local OWN: { [string]: Own } = {
	computer = { page = "computer", read = Computer.control, editable = Computer.control_editable, write = Computer.set_control },
	devices = {
		page = "device_hub",
		read = DeviceHub.agent_access,
		editable = DeviceHub.agent_access_editable,
		write = function(on: boolean)
			DeviceHub.set_agent_access(on, function()
				read_tools()
			end)
		end,
	},
}

-- The groups' counts follow what the engine says is off.
ui.effect(function()
	local t = tools:get()
	if not t then
		return
	end
	local ok, p = pcall(host.call, "settings.tool_groups", { disabled = t.disabled or {} })
	if ok and p then
		p:after(function(v: any)
			if type(v) == "table" then
				groups:set(v)
			end
		end, function() end)
	end
end)

local function has(list: { any }?, item: any): boolean
	for _, v in list or {} do
		if v == item then
			return true
		end
	end
	return false
end
local function without(list: { any }?, item: any): { any }
	local out = {}
	for _, v in list or {} do
		if v ~= item then
			table.insert(out, v)
		end
	end
	return out
end

local function save(change: (any) -> ())
	local t = tools:peek()
	if not t or not t.settings then
		return
	end
	local next = table.clone(t.settings)
	change(next)
	local shown = table.clone(t)
	shown.settings = next
	tools:set(shown)
	saving:set(saving:peek() + 1)
	compaction.engine("SetToolSettings", next):after(function(v: any)
		saving:set(saving:peek() - 1)
		if v ~= nil then
			tools:set(v)
		end
		failed:set(nil)
	end, function(err: any)
		saving:set(saving:peek() - 1)
		tools:set(t)
		failed:set(ui.t("settings.tools.couldnt_save", { error = compaction.says(err) }):get())
	end)
end

-- The browser is one tool, so its group's switch is the tool's: an older phone or Mac can't read a group it doesn't know.
local BROWSER = "browser"
-- A group as last counted (rows are built once, by group).
local function current(g: any): any
	for _, now in groups:get() or {} do
		if now.group == g.group then
			return now
		end
	end
	return g
end

local function group_on(g: any): boolean
	local own = OWN[g.group]
	if own then
		local on = own.read()
		if on == nil then
			return current(g).count.live_tools > 0
		end
		return on
	end
	local s = engine_settings()
	local key = if g.group == BROWSER then "disabledTools" else "disabledGroups"
	return s ~= nil and not has(s[key], g.group)
end
local function tool_on(name: string): boolean
	local s = engine_settings()
	return s ~= nil and not has(s.disabledTools, name)
end
local function set_group(next: any, group: string, on: boolean)
	local key = if group == BROWSER then "disabledTools" else "disabledGroups"
	next[key] = without(next[key], group)
	if not on then
		table.insert(next[key], group)
	end
end
local function live(name: string): boolean
	local t = tools:get()
	return t ~= nil and not has(t.disabled, name)
end

-- gpui's group state: OFF, PARTIAL or ALL LIVE.
local function state_of(g: any): string
	local c = current(g).count
	if not group_on(g) or c.live_tools == 0 then
		return "off"
	elseif c.live_tools == c.tools and c.live_actions == c.actions then
		return "on"
	end
	return "partial"
end
local function counted(g: any): string
	local c, partial = current(g).count, state_of(g) == "partial"
	local function part(n: number, of: number): string
		return if partial and n < of then `{n}/{of}` else tostring(of)
	end
	local out = ui.t(if c.tools == 1 then "settings.tools.count_one" else "settings.tools.count", { n = part(c.live_tools, c.tools) }):get()
	if c.actions > 0 then
		out ..= ui.t("settings.tools.actions", { n = part(c.live_actions, c.actions) }):get()
	end
	return out
end

local function totals(): (number, number, boolean, boolean, boolean)
	local live_n, total, all, any_on, any_off = 0, 0, true, false, false
	for _, g in groups:get() or {} do
		live_n += if group_on(g) then g.count.live_tools else 0
		total += g.count.tools
		local st = state_of(g)
		all = all and st == "on"
		any_on = any_on or (st ~= "off" and not OWN[g.group])
		any_off = any_off or (st ~= "on" and not OWN[g.group])
	end
	return live_n, total, all, any_on, any_off
end

local function turn_all(on: boolean)
	save(function(next: any)
		next.disabledGroups = {}
		if on then
			next.disabledTools = {}
			return
		end
		for _, g in groups:peek() or {} do
			if not OWN[g.group] then
				set_group(next, g.group, false)
			end
		end
	end)
end

local function headline(): (string, string, string)
	local live_n, total, all = totals()
	if saving:get() > 0 then
		return ui.t("settings.tools.saving"):get(), ui.t("settings.tools.saving_body"):get(), "saving"
	elseif all then
		return ui.t("settings.tools.all_live"):get(), ui.t("settings.tools.all_live_body", { n = total, groups = #(groups:get() or {}) }):get(), "on"
	elseif live_n > 0 then
		return ui.t("settings.tools.some", { n = live_n, total = total }):get(), ui.t("settings.tools.some_body"):get(), "partial"
	end
	return ui.t("settings.tools.none"):get(), ui.t("settings.tools.none_body"):get(), "off"
end

local TAGS: { [string]: { string } } = {
	saving = { "settings.tools.tag.saving", "neutral" },
	on = { "settings.tools.tag.on", "success" },
	partial = { "settings.tools.tag.partial", "warning" },
	off = { "settings.tools.tag.off", "neutral" },
}

local function status_card(): Node
	return ds.Settings.Group {
		ui.column {
			id = "tools-status",
			w_full = true,
			gap = "$space.2",
			p = "$space.4",
			items = "center",
			ui.row {
				gap = "$space.2",
				items = "center",
				ui.text {
					function(): string
						return (select(1, headline()))
					end,
					id = "tools-headline",
					weight = "$font.weight.medium",
					color = "$text.primary",
				},
				ui.presence(function(): string
					return (select(3, headline()))
				end, function(which: string): Node
					return ds.Badge { ui.t(TAGS[which][1]), tone = TAGS[which][2] :: any }
				end),
			},
			ui.text {
				function(): string
					return (select(2, headline()))
				end,
				text_size = "$font.size.sm",
				color = "$text.secondary",
				wrap = true,
				align = "center",
			},
			search.anchor("tools_all", ui.row {
				gap = "$space.2",
				ds.Button { id = "tools-all-on", tone = "primary", size = "sm", disabled = function(): boolean
					return saving:get() > 0 or not (select(5, totals()))
				end, on_click = function()
					turn_all(true)
				end, ui.t("settings.tools.all_on") },
				ds.Button { id = "tools-all-off", tone = "secondary", size = "sm", disabled = function(): boolean
					return saving:get() > 0 or not (select(4, totals()))
				end, on_click = function()
					turn_all(false)
				end, ui.t("settings.tools.all_off") },
			}, true),
		},
	}
end

-- A switch on the engine's: it follows what the engine says; a flip goes to it unless locked.
local function switch(label: string, read: () -> boolean, write: (on: boolean) -> (), locked: (() -> boolean)?): Node
	return ui.component(function(): Node
		local on = ui.use_state(read())
		ui.effect(function()
			local v = read()
			if v ~= on:peek() then
				on:set(v)
			end
		end)
		return ui.div {
			disabled = function(): boolean
				return locked ~= nil and locked()
			end,
			ds.Switch {
				value = on,
				label = label,
				on_change = function(v: boolean)
					if (locked and locked()) or v == read() then
						on:set(read())
						return
					end
					write(v)
				end,
			},
		}
	end)()
end

local CHEVRON, TILE = 14, 28
local WORDS = ui.raw(16 + CHEVRON + 12 + TILE + 12, "where a group's words start: its inset, chevron and tile and their gaps")
local COUNT = 168

local function tool_row(g: any, tool: any): Node
	local function editable(): boolean
		return group_on(g) and not OWN[g.group] and (tool.needs == nil or live(tool.needs))
	end
	local function dim(): any
		return if group_on(g) and (tool.needs == nil or live(tool.needs)) then nil else "$zeron.disabled"
	end
	return ui.column {
		w_full = true,
		pl = WORDS,
		pr = "$space.4",
		ui.div { h = 1, w_full = true, bg = "$zeron.settings.rule", aria_hidden = true },
		ui.row {
			w_full = true,
			min_h = if tool.summary ~= "" then 44 else 32,
			py = "$space.2",
			gap = "$space.3",
			items = "center",
			ui.column {
				grow = 1,
				min_w = 0,
				gap = "$zeron.space.hair",
				opacity = dim,
				ui.text { tool.name, font = "$font.mono", text_size = "$font.size.sm", color = "$text.primary" },
				if tool.summary ~= "" then ui.text { tool.summary, text_size = "$font.size.sm", line_height = "$font.line.sm", color = "$text.secondary", wrap = true } else nil,
				ui.show(function(): boolean
					return tool.needs ~= nil and group_on(g) and not live(tool.needs)
				end, ui.text { ui.t("settings.tools.needs", { tool = tool.needs or "" }), text_size = "$font.size.sm", line_height = "$font.line.sm", color = "$zeron.tone.warning.ink", wrap = true }),
			},
			switch(tool.name, function(): boolean
				return tool_on(tool.name)
			end, function(v: boolean)
				save(function(next: any)
					next.disabledTools = without(next.disabledTools, tool.name)
					if not v then
						table.insert(next.disabledTools, tool.name)
					end
				end)
			end, function(): boolean
				return not editable()
			end),
		},
	}
end

local function group_row(g: any): Node
	local function is_open(): boolean
		return open_groups:get()[g.group] == true
	end
	local function toggle()
		open_groups:set_key(g.group, if is_open() then nil else true)
	end
	local own = OWN[g.group]
	local page = if own then own.page elseif g.group == BROWSER then "computer" else nil
	return ui.column {
		id = `tools-group-{g.group}`,
		w_full = true,
		ui.row {
			id = `tools-open-{g.group}`,
			w_full = true,
			min_h = "$zeron.settings.row",
			px = "$space.4",
			py = "$space.3",
			gap = "$space.3",
			items = "center",
			role = "button",
			label = ui.t("settings.tools.show_tools", { group = g.title }),
			expanded = is_open,
			focusable = true,
			focus = { outline = "$zeron.focus.width", outline_color = "$zeron.focus.ring", outline_offset = -2 },
			cursor = "pointer",
			hover = { bg = "$hover" },
			on_click = toggle,
			ui.div {
				w = CHEVRON,
				shrink = 0,
				color = "$text.tertiary",
				aria_hidden = true,
				ds.Icon { name = function(): any
					return if is_open() then "alt-arrow-down" else "alt-arrow-right"
				end, size = CHEVRON },
			},
			ui.row {
				w = TILE,
				h = TILE,
				shrink = 0,
				items = "center",
				justify = "center",
				rounded = "$radius.lg",
				bg = "$zeron.secondary.bg",
				color = function(): string
					return if group_on(g) then "$text.primary" else "$text.secondary"
				end,
				aria_hidden = true,
				ds.Icon { name = (ICONS[g.group] or "widget") :: any, size = 16 },
			},
			ui.column {
				grow = 1,
				basis = 0,
				min_w = 0,
				gap = "$zeron.space.hair",
				ui.text { g.title, text_size = "$font.size.md", line_height = "$font.line.md", weight = "$font.weight.medium", color = "$text.primary", wrap = true },
				ui.text { g.summary, text_size = "$font.size.sm", line_height = "$font.line.sm", color = "$text.secondary", wrap = true },
				if page
					then ui.row {
						id = `tools-link-{g.group}`,
						ds.Link {
							ui.t(`settings.tools.linked.{g.group}`),
							tone = "quiet",
							size = "sm",
							on_click = function()
								route.settings(page)
							end,
						},
					}
					else nil,
			},
			ui.row {
				shrink = 0,
				gap = "$space.2",
				items = "center",
				-- (Its own: a click on the count or the switch doesn't open the group.)
				on_click = function() end,
				role = "group",
				ui.row {
					min_w = COUNT,
					justify = "end",
					ui.text {
						function(): string
							return counted(g)
						end,
						font = "$font.mono",
						text_size = "$font.size.xs",
						color = "$text.tertiary",
					},
				},
				switch(g.title, function(): boolean
					return group_on(g)
				end, function(v: boolean)
					if own then
						own.write(v)
						return
					end
					save(function(next: any)
						set_group(next, g.group, v)
					end)
				end, function(): boolean
					return if own then not own.editable() else saving:get() > 0
				end),
			},
		},
		ui.show(is_open, ui.column {
			w_full = true,
			ui.show(function(): boolean
				return not group_on(g)
			end, ui.column {
				w_full = true,
				pl = WORDS,
				pr = "$space.4",
				ui.div { h = 1, w_full = true, bg = "$zeron.settings.rule", aria_hidden = true },
				ui.text { ui.t("settings.tools.group_off"), id = `tools-off-{g.group}`, py = "$space.2", text_size = "$font.size.sm", color = "$text.secondary", wrap = true },
			}),
			ui.each(g.tools, function(tool: any): Node
				return tool_row(g, tool)
			end, { key = function(tool: any): string
				return tool.name
			end }),
			ui.div { h = 6 },
		}),
	}
end

local AUTO = "auto"
-- zeron_harness::one_shot_by_default: the agents whose one-shot runs with no tools.
local ADVISOR_HARNESSES = { ["claude-code"] = true, codex = true }
local function advisor_value(): string
	local a = advisor:get()
	if a and a.harness and a.model and ADVISOR_HARNESSES[a.harness] then
		return `{a.harness}/{a.model}`
	end
	return AUTO
end

local function advisor_model(): Node
	local function options(): { any }
		local out: { any } = { { value = AUTO, label = ui.t("settings.tools.advisor.automatic"):get() } }
		local catalog = chat.catalog:get()
		if catalog.state ~= "ready" then
			return out
		end
		local names: { [string]: string } = {}
		for _, h in catalog.harnesses do
			names[h.id] = h.label
		end
		for _, m in catalog.models do
			if ADVISOR_HARNESSES[m.harness] then
				table.insert(out, { value = m.value, label = m.label, description = names[m.harness] })
			end
		end
		return out
	end
	return ui.component(function(): Node
		local chosen = ui.use_state(advisor_value())
		ui.effect(function()
			local v = advisor_value()
			if v ~= chosen:peek() then
				chosen:set(v)
			end
		end)
		return ui.div {
			id = "tools-advisor-model",
			disabled = function(): boolean
				return advisor:get() == nil
			end,
			ds.Select {
				value = chosen,
				name = ui.t("settings.tools.advisor.model"),
				w = 220,
				options = options,
				on_change = function(v: string)
					local enabled = advisor:peek().enabled == true
					if v == AUTO then
						set_advisor(enabled)
						return
					end
					local harness, model = string.match(v, "^([^/]+)/(.+)$")
					set_advisor(enabled, harness, model)
				end,
			},
		}
	end)()
end

local function advisor_section(): Node
	local label = ui.t("settings.tools.advisor.label"):get()
	return search.anchor("tools_advisor", ds.Settings.Section {
		title = ui.t("settings.tools.advisor.title"),
		description = ui.t("settings.tools.advisor.description"),
		ds.Settings.Group {
			ds.Settings.Row {
				label = label,
				description = function(): string
					return advisor_failed:get() or ui.t("settings.tools.advisor.switch_description"):get()
				end,
				control = switch(label, function(): boolean
					local a = advisor:get()
					return a ~= nil and a.enabled == true
				end, function(on: boolean)
					local a = advisor:peek()
					-- (An agent saved before the one-shot limit reads as Automatic, as the engine runs it.)
					local kept = a.harness ~= nil and ADVISOR_HARNESSES[a.harness] == true
					set_advisor(on, if kept then a.harness else nil, if kept then a.model else nil)
				end, function(): boolean
					return advisor:get() == nil
				end),
			},
			ds.Settings.Rule(),
			ds.Settings.Row {
				label = ui.t("settings.tools.advisor.model"),
				description = function(): string
					return if advisor_value() == AUTO
						then ui.t("settings.tools.advisor.automatic_description"):get()
						else ui.t("settings.tools.advisor.model_description"):get()
				end,
				control = advisor_model(),
			},
		},
	})
end

function M.view(): Node
	visits.once("tools", load)
	return ds.Settings.Page {
		title = ui.t("settings.tools.title"),
		description = ui.t("settings.tools.description"),
		ui.show(function(): boolean
			return failed:get() ~= nil
		end, ds.Callout {
			tone = "warning",
			title = ui.t("settings.tools.unread"),
			body = function(): string
				return failed:get() or ""
			end,
			action = {
				label = ui.t("common.retry") :: any,
				on_click = function()
					visits.again("tools", load)
				end,
			},
		}),
		ui.show(function(): boolean
			return groups:get() == nil and failed:get() == nil
		end, ui.text { ui.t("settings.compaction.loading"), px = ds.Settings.inset(), color = "$text.secondary", text_size = "$font.size.sm" }),
		ui.show(function(): boolean
			return groups:get() ~= nil
		end, ui.column {
			w_full = true,
			gap = "$space.6",
			status_card(),
			ds.Settings.Section {
				title = ui.t("settings.tools.groups"),
				search.anchor("tools_groups", ds.Settings.Group {
					ui.each(ui.computed(function(): { any }
						return groups:get() or {}
					end), function(g: any, i: number): Node
						return ui.column {
							w_full = true,
							if i > 1 then ds.Settings.Rule() else nil,
							group_row(g),
						}
					end, { key = function(g: any): string
						return g.group
					end }),
				}),
			},
			advisor_section(),
		}),
	}
end

return M
