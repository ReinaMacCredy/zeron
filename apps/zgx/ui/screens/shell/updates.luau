-- What there is to update, wherever: listed in Settings → About & updates (`M.List`), a dot on the rail's Settings and that page's row while something waits (`M.waiting`)

local ds = require("@ds")
local sessions = require("@account/sessions")
local locale = require("@ds/locale")
local toast = require("@ds/toast")
local status = require("@ds/status")
local route = require("@app/screens/shell/route")
local host = require("@app/screens/settings/host")
local boundary = require("@app/screens/shell/boundary")
local motion = require("@ds/motion")

local M = {}

local MARK, ACTION_H = 28, 26
local ROW_H = 52
local EDGE_FADE = 20
local REVIEW_ROW_H, REVIEW_MARK = 40, 24
local REVIEW_LIST_H = 6 * REVIEW_ROW_H
local DIALOG_GONE_MS = 150
local DOT = 7

local agents = ui.shared("updates", { rows = {} })
local about = ui.shared("about", { app_version = "", available = false })

local restarted_from = ui.persist("shell_update_restarted_from", nil :: string?)
local asked_this_run = false
ui.effect(function()
	local from = restarted_from:get()
	local a: any = about:get()
	local have = if a then a.app_version else ""
	if from == nil or asked_this_run or have == nil or have == "" then
		return
	end
	restarted_from:set(nil)
	if have == from then
		toast.show { title = locale.s("shell.updates.not_applied"), body = locale.s("shell.updates.not_applied_body"), tone = "danger" }
	end
end)

local skipped = ui.persist("shell_updates_skipped", {} :: { [string]: string })

local function skip_token(r: any): string?
	if r.active or (r.phase ~= "available" and r.phase ~= "failed") then
		return nil
	end
	return r.latest or r.message or r.phase
end

toast.action("updates.unskip", function(ids: { string })
	local now = table.clone(skipped:peek())
	for _, id in ids do
		now[id] = nil
	end
	skipped:set(now)
end)

local function skip(list: { any })
	local now = table.clone(skipped:peek())
	local ids: { string } = {}
	for _, r in list do
		local token = skip_token(r)
		if token then
			now[r.id] = token
			table.insert(ids, r.id)
		end
	end
	if #ids == 0 then
		return
	end
	skipped:set(now)
	toast.show {
		title = locale.s("shell.updates.skipped", { n = #ids }),
		body = locale.s("shell.updates.skipped_body"),
		action = { label = locale.s("shell.updates.undo"), run = "updates.unskip", value = ids },
	}
end

local function zeron_here(): any?
	local a: any = about:get()
	if not a then
		return nil
	end
	if a.moved_on_to then
		return {
			id = "here:zeron",
			device = "",
			device_name = "",
			here = true,
			connected = true,
			kind = "zeron",
			installed = a.app_version,
			latest = a.moved_on_to,
			phase = "ready",
			active = false,
			action = "restart",
		}
	end
	if a.self_updating ~= true or a.held ~= nil then
		return nil
	end
	local flow = a.flow or "idle"
	if flow == "installed" or (flow == "idle" and a.available ~= true) then
		return nil
	end
	local row: any = {
		id = "here:zeron",
		device = "",
		device_name = "",
		here = true,
		connected = true,
		kind = "zeron",
		installed = a.app_version,
		latest = a.flow_version or a.latest,
		phase = if flow == "downloading"
			then "downloading"
			elseif flow == "ready" then "ready"
			elseif flow == "failed" then "failed"
			else "available",
		active = flow == "downloading",
		message = a.flow_error,
		action = if flow == "ready"
			then "restart"
			elseif flow == "failed" then "retry"
			elseif flow == "idle" then "update"
			else nil,
	}
	return row
end

local rows = ui.computed(function(): { any }
	local out: { any } = {}
	local passed = skipped:get()
	local function add(r: any)
		local token = skip_token(r)
		if token == nil or passed[r.id] ~= token then
			table.insert(out, r)
		end
	end
	local here = zeron_here()
	if here then
		add(here)
	end
	local given: any = agents:get()
	for _, r in (given and given.rows) or {} do
		add(r)
	end
	return out
end)

-- Zeron here has its own row on the page, unless it only waits to reopen.
local listed = ui.computed(function(): { any }
	local out: { any } = {}
	for _, r in rows:get() do
		if r.id ~= "here:zeron" or (about:get() :: any).moved_on_to ~= nil then
			table.insert(out, r)
		end
	end
	return out
end)

function M.here(): any?
	for _, r in rows:get() do
		if r.id == "here:zeron" then
			return r
		end
	end
	return nil
end

local function mark_of(r: any, size: number): Node
	if r.kind == "zeron" then
		return ui.row {
			w = size,
			h = size,
			shrink = 0,
			items = "center",
			justify = "center",
			rounded = ds.look.corner(function(): any return ui.raw(size * 0.25, "as a mark's tile") end),
			bg = "$zeron.mark.bg",
			border = 1,
			border_color = "$zeron.mark.border",
			shadow = "$shadow.sm",
			ui.svg { src = "assets/icons/zeron-mark.svg", w = size * 0.62, h = size * 0.62, shrink = 0 },
		}
	end
	return ds.AgentMark {
		label = r.name or "",
		mark = r.mark,
		icon = r.agent_icon,
		seed = r.harness,
		size = size,
	}
end

local function name_of(r: any): string
	return if r.kind == "zeron" then "Zeron" else r.name or ""
end

local function running_on(device: string, here: boolean): number
	local n = 0
	for _, c in sessions.now:get().chats or {} do
		if (c.device == device or (here and device == "")) and (c.status == "working" or c.status == "input" or c.status == "waiting") then
			n += 1
		end
	end
	return n
end

local function line_of(r: any): string
	if not r.connected then
		return locale.s("shell.updates.offline")
	end
	local p = r.phase
	if p == "failed" then
		return r.message or locale.s("shell.updates.failed")
	elseif p == "waiting" then
		return r.message or locale.s("shell.updates.waiting")
	elseif p == "preparing" then
		return locale.s("shell.updates.preparing")
	elseif p == "downloading" then
		return r.message or locale.s("shell.updates.downloading")
	elseif p == "installing" then
		return locale.s("shell.updates.installing")
	elseif p == "verifying" then
		return locale.s("shell.updates.verifying")
	elseif p == "ready" then
		local n = running_on("", true)
		if n > 0 then
			return locale.s("shell.updates.stops_chats", { n = n })
		end
		return locale.s("shell.updates.ready", { version = r.latest or "" })
	elseif p == "updated" then
		return if r.installed
			then locale.s("shell.updates.updated_to", { version = r.installed })
			else locale.s("shell.updates.updated")
	end
	local versions = if r.installed and r.latest
		then `{r.installed} → {r.latest}`
		elseif r.latest then locale.s("shell.updates.version", { version = r.latest })
		else locale.s("shell.updates.available")
	if r.kind == "zeron" and not r.here then
		if r.why_not then
			return r.why_not
		end
		if r.action == nil then
			return locale.s("shell.updates.update_there", { versions = versions })
		end
		local n = running_on(r.device, false)
		if n > 0 then
			return locale.s("shell.updates.stops_chats", { n = n })
		end
	end
	return versions
end

local function label_of(r: any): string
	local a = r.action
	if a == "update" then
		if r.kind == "zeron" and not r.here and running_on(r.device, false) > 0 then
			return locale.s("shell.updates.update_anyway")
		end
		return locale.s("shell.updates.update")
	elseif a == "restart" then
		return locale.s("shell.updates.restart")
	elseif a == "steps" then
		return locale.s("shell.updates.view_steps")
	elseif a == "copy" then
		return locale.s("shell.updates.copy_command")
	elseif a == "cancel" then
		return locale.s("common.cancel")
	elseif a == "retry" then
		return locale.s("shell.updates.retry")
	elseif a == "check" then
		return locale.s("shell.updates.check_again")
	end
	return ""
end

local function failed(what: string, err: any)
	toast.show {
		title = locale.s("shell.updates.failed_named", { name = what }),
		body = if type(err) == "string" then err else nil,
		tone = "danger",
	}
end

-- (Kept over the restart: coming back on the same version says so.)
function M.restarting(on: boolean)
	local now: any = about:peek()
	asked_this_run = on
	restarted_from:set(if on and now then now.app_version else nil)
end

function M.apply_here(r: any)
	M.restarting(r.action == "restart")
	host.call("about.apply", {}):after(function() end, function(err: any)
		M.restarting(false)
		failed(name_of(r), err)
	end)
end

-- What pressing its action does.
local function act(r: any)
	local a = r.action
	if a == "copy" then
		ui.clipboard.write(r.manual_command or "")
		toast.show { title = locale.s("shell.updates.copied", { device = r.device_name }) }
		return
	end
	if a == "steps" then
		pcall(ui.invoke, "agents.target", if r.here then nil else r.device)
		route.settings("providers")
		return
	end
	local name = name_of(r)
	if r.kind == "zeron" and r.here then
		M.apply_here(r)
	elseif r.kind == "zeron" then
		ui.call("updates.apply_zeron", { device = r.device }):after(function() end, function(err: any)
			failed(name, err)
		end)
	else
		ui.call("updates.run", { device = r.device, harness = r.harness, action = a }):after(function() end, function(err: any)
			failed(name, err)
		end)
	end
end

local function action_button(r: any): Node
	local primary = r.action == "restart" or (#listed:peek() == 1 and (r.action == "update" or r.action == "retry"))
	local enabled = r.connected or r.action == "steps" or r.action == "copy"
	return ui.button {
		id = `update-action-{r.id}`,
		label = `{label_of(r)} · {name_of(r)}`,
		disabled = not enabled,
		h = ACTION_H,
		px = ui.raw(10, "an action's inset"),
		shrink = 0,
		items = "center",
		justify = "center",
		rounded = "$radius.full",
		bg = if primary then "$text.primary" else "$hover",
		color = if primary then "$background" else "$text.secondary",
		opacity = if enabled then 1 else 0.45,
		hover = if not enabled then nil elseif primary then { opacity = 0.85 } else { color = "$text.primary" },
		cursor = if enabled then "pointer" else nil,
		on_click = function()
			act(r)
		end,
		ui.text { label_of(r), literal = true, text_size = "$font.size.xs", weight = "$font.weight.medium" },
	}
end

local function skip_button(r: any): Node?
	if skip_token(r) == nil then
		return nil
	end
	return ui.button {
		id = `update-skip-{r.id}`,
		label = `{locale.s("shell.updates.skip")} · {name_of(r)}`,
		tooltip = locale.s("shell.updates.skip_hint"),
		h = ACTION_H,
		px = ui.raw(4, "words, close by what's beside them"),
		shrink = 0,
		items = "center",
		bg = "#00000000",
		color = "$text.tertiary",
		hover = { color = "$text.primary", bg = "#00000000" },
		active = { bg = "#00000000" },
		cursor = "pointer",
		on_click = function()
			skip({ r })
		end,
		ui.text { ui.t("shell.updates.skip"), text_size = "$font.size.xs", weight = "$font.weight.medium" },
	}
end

local function row(r: any): Node
	return ui.row {
		id = `update-row-{r.id}`,
		w_full = true,
		min_h = ui.raw(ROW_H, "a row of two lines and its room"),
		px = "$space.4",
		py = "$space.2",
		gap = "$space.3",
		items = "center",
		ui.div { shrink = 0, mark_of(r, MARK) },
		ui.column {
			grow = 1,
			min_w = 0,
			gap = ui.raw(1, "a name and its line, one thing"),
			ds.FadeText { name_of(r), literal = true, w_full = true, text_size = "$font.size.sm", weight = "$font.weight.medium", color = "$text.primary", truncate = true },
			ds.FadeText {
				line_of(r),
				literal = true,
				w_full = true,
				text_size = "$font.size.xs",
				color = if r.phase == "failed" and r.connected then "$danger" else "$text.secondary",
				tabular = true,
			},
		},
		if r.active then ui.div { shrink = 0, status.StatusIcon { kind = "working", size = 14 } } else nil,
		if r.phase == "updated" then ui.div { shrink = 0, color = "$success", ds.Icon { name = "check", size = 14 } } else nil,
		skip_button(r),
		if r.action then action_button(r) else nil,
	}
end

local function by_device(list: { any }): { { name: string, rows: { any } } }
	local out: { { name: string, rows: { any } } } = {}
	local at: { [string]: number } = {}
	for _, r in list do
		local key = if r.here then "" else r.device
		local i = at[key]
		if not i then
			table.insert(out, { name = if r.here then locale.s("shell.updates.this_device") else r.device_name, rows = {} })
			i = #out
			at[key] = i
		end
		table.insert(out[i].rows, r)
	end
	return out
end

local function signature(): string
	local parts: { string } = {}
	for _, r in rows:get() do
		table.insert(parts, table.concat({
			r.id,
			r.phase or "",
			r.action or "",
			r.message or "",
			r.installed or "",
			r.latest or "",
			tostring(r.connected),
			tostring(if r.kind == "zeron" and not r.here then running_on(r.device, false) else 0),
		}, "\0"))
	end
	return table.concat(parts, "\n")
end

local function plan(list: { any }): any
	local out: any = { agents = {}, zerons = {}, here = nil, chats = 0, skipped = {} }
	for _, r in list do
		local go = r.connected and r.action == "update"
		if go and r.kind == "agent" then
			table.insert(out.agents, r)
		elseif go and r.here then
			out.here = r
		elseif go then
			table.insert(out.zerons, r)
			out.chats += running_on(r.device, false)
		elseif r.phase == "available" and not r.connected then
			table.insert(out.skipped, { r = r, why = locale.s("shell.updates.offline") })
		elseif r.phase == "available" and r.action == "steps" then
			table.insert(out.skipped, { r = r, why = locale.s("shell.updates.manual") })
		elseif r.phase == "available" and r.kind == "zeron" and (r.action == nil or r.action == "copy") then
			table.insert(out.skipped, { r = r, why = r.why_not or locale.s("shell.updates.on_that_device") })
		end
	end
	return out
end

local function update_all()
	local p = plan(rows:peek())
	for _, r in p.agents do
		act(r)
	end
	for _, r in p.zerons do
		act(r)
	end
	if p.here then
		act(p.here)
	end
end

local function can_update_all(): boolean
	local p = plan(rows:get())
	return #p.agents + #p.zerons + (if p.here then 1 else 0) > 1
end

local function review_row(r: any, side: string, out: boolean?): Node
	return ui.row {
		w_full = true,
		h = ui.raw(REVIEW_ROW_H, "a line of the list and its room"),
		gap = "$space.3",
		items = "center",
		opacity = if out then 0.55 else 1,
		ui.div { shrink = 0, mark_of(r, REVIEW_MARK) },
		ds.FadeText {
			name_of(r),
			literal = true,
			grow = 1,
			text_size = "$font.size.sm",
			weight = "$font.weight.medium",
			color = "$text.primary",
		},
		ds.FadeText {
			side,
			literal = true,
			shrink = 1,
			max_w = "60%",
			tabular = true,
			text_size = "$font.size.xs",
			color = "$text.secondary",
		},
	}
end

local function review_caption(words: string): Node
	return ds.FadeText {
		words,
		literal = true,
		w_full = true,
		pt = "$space.2",
		pb = "$space.1",
		text_size = "$font.size.xs",
		color = "$text.tertiary",
	}
end

local function going_to(r: any): string
	if r.installed and r.latest then
		return `{r.installed} → {r.latest}`
	end
	return r.latest or ""
end

local function review_list(): Node
	local p = plan(rows:peek())
	local going: { any } = {}
	for _, list in { p.agents, p.zerons } do
		for _, r in list do
			table.insert(going, r)
		end
	end
	if p.here then
		table.insert(going, 1, p.here)
	end
	local groups = by_device(going)
	local parts: { any } = { w_full = true, pb = "$space.1" }
	for _, g in groups do
		if #groups > 1 then
			table.insert(parts, review_caption(g.name))
		end
		for _, r in g.rows do
			table.insert(parts, review_row(r, going_to(r)))
		end
	end
	if #p.skipped > 0 then
		table.insert(parts, review_caption(locale.s("shell.updates.not_included")))
		for _, s in p.skipped do
			local where = if s.r.here or #groups < 2 then s.why else `{s.r.device_name} · {s.why}`
			table.insert(parts, review_row(s.r, where, true))
		end
	end
	local notes: { any } = { w_full = true, gap = "$space.1" }
	local function note(words: string, ink: string?)
		table.insert(notes, ui.text {
			words,
			literal = true,
			wrap = true,
			w_full = true,
			text_size = "$font.size.xs",
			line_height = "$font.line.xs",
			color = ink or "$text.secondary",
		})
	end
	if #p.agents > 0 then
		note(locale.s("shell.updates.plan_agents"))
	end
	if p.chats > 0 then
		note(locale.s("shell.updates.plan_chats", { n = p.chats }), "$text.primary")
	end
	if p.here then
		note(locale.s("shell.updates.plan_here"))
	end
	return ui.column {
		id = "updates-review",
		w_full = true,
		gap = "$space.3",
		ui.scroll {
			w_full = true,
			max_h = ui.raw(REVIEW_LIST_H, "six lines, then it scrolls"),
			fade = { EDGE_FADE, EDGE_FADE },
			fade_overflow = true,
			ui.column(parts),
		},
		if #notes > 0 then ui.column(notes) else nil,
	}
end

local function review(open: any): Node
	return ds.Dialog {
		open = open,
		title = ui.t("shell.updates.all_title"),
		body = function(): string
			local p = plan(rows:get())
			local n = #p.agents + #p.zerons + (if p.here then 1 else 0)
			local devices: { [string]: boolean } = {}
			for _, list in { p.agents, p.zerons } do
				for _, r in list do
					devices[if r.here then "" else r.device] = true
				end
			end
			if p.here then
				devices[""] = true
			end
			local d = 0
			for _ in devices do
				d += 1
			end
			if d > 1 then
				return locale.s("shell.updates.all_count_devices", { n = n, devices = d })
			end
			return locale.s("shell.updates.all_count", { n = n })
		end,
		size = "md",
		build = review_list,
		aside = {
			label = ui.t("shell.updates.skip_all"),
			on_click = function()
				local list = rows:peek()
				ui.after(DIALOG_GONE_MS, function()
					skip(list)
				end)
			end,
		},
		confirm = { label = ui.t("shell.updates.update_all"), on_click = update_all },
	}
end

function M.listed(): boolean
	return #listed:get() > 0
end

M.List = ui.component(function(): Node
	return ds.Settings.Group {
		ui.presence(signature, function(_: string): Node
			local groups = by_device(listed:peek())
			local parts: { any } = { w_full = true, py = "$space.1" }
			for _, g in groups do
				if #groups > 1 then
					table.insert(parts, ds.FadeText {
						g.name,
						literal = true,
						w_full = true,
						px = "$space.4",
						pt = "$space.2",
						text_size = "$font.size.xs",
						color = "$text.tertiary",
					})
				end
				for _, r in g.rows do
					table.insert(parts, row(r))
				end
			end
			return ui.column(parts)
		end, { w_full = true }),
	}
end)

M.All = ui.component(function(): Node
	local reviewing = ui.use_state(false)
	return ui.row {
		shrink = 0,
		ui.show(can_update_all, ds.Button {
			ui.t("shell.updates.update_all"),
			id = "updates-all",
			tone = "secondary",
			size = "sm",
			on_click = function()
				reviewing:set(true)
			end,
		}),
		review(reviewing),
	}
end)

M.SkipHere = ui.component(function(): Node
	return ui.presence(function(): string?
		local r = M.here()
		return if r and skip_token(r) then r.id else nil
	end, function(_: string): Node
		return skip_button(M.here()) or ui.div {}
	end)
end)

function M.engine(): string
	local update: any = boundary.load("@app/screens/engine/update")
	local now = if update then update.which() else ""
	return if now == "ours" or now == "theirs" then now else ""
end

-- The engine this app may restart, or one it may not.
M.Engine = ui.component(function(): Node
	return ui.presence(function(): string?
		local now = M.engine()
		return if now ~= "" then now else nil
	end, function(now: string): Node
		local mine = now == "ours"
		return ds.Settings.Group {
			ds.Settings.Row {
				label = ui.t("engine.update.out_of_date"),
				description = ui.t(if mine then "engine.update.restart_tip" else "engine.update.theirs_tip"),
				control = if mine
					then ds.Button {
						ui.t("engine.update.restart"),
						id = "engine-update-restart",
						tone = "accent",
						size = "sm",
						on_click = function()
							local update: any = boundary.load("@app/screens/engine/update")
							if update then
								update.restart()
							end
						end,
					}
					else nil,
			},
		}
	end, { w_full = true })
end)

local function here_says(): string?
	local r = M.here()
	local a: any = about:get()
	if not r and a and a.blocker ~= nil and a.available == true then
		r = { phase = "available", latest = a.latest }
	end
	if not r then
		return nil
	elseif r.phase == "downloading" then
		return locale.s("shell.updates.downloading")
	elseif r.phase == "ready" then
		return locale.s("shell.updates.ready", { version = r.latest or "" })
	elseif r.phase == "failed" then
		return locale.s("shell.updates.failed")
	end
	return locale.s("shell.updates.version", { version = r.latest or "" })
end

-- What waits, in a few words: this app's own first, then its engine's, then how many more.
function M.waiting(): string?
	local own = here_says()
	if own then
		return own
	end
	local engine = M.engine()
	if engine ~= "" then
		return locale.s(if engine == "ours" then "engine.update.restart" else "engine.update.out_of_date")
	end
	local n = #rows:get()
	return if n > 0 then locale.s("shell.updates.button", { n = n }) else nil
end

function M.Dot(props: { [string]: any }): Node
	return ui.presence(function(): string?
		return if M.waiting() then "dot" else nil
	end, function(_: string): Node
		return ui.div { id = props.id, w = DOT, h = DOT, rounded = "$radius.full", bg = "$accent" }
	end, {
		absolute = props.absolute,
		right = props.right,
		top = props.top,
		pointer_events = "none",
		enter = motion.transition({ opacity = { 0, 1 }, duration = 150 }),
		exit = motion.transition({ opacity = 0, duration = motion.FADE }),
	})
end

return M
