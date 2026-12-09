-- Where a new chat works, as the shipping app's new-chat location picker has it (crates/ui pickers.rs, composer.rs; crates/proto view.rs `checkout_plan`): the dev

local sessions = require("@account/sessions")
local cloud = require("@account/cloud")
local route = require("@app/screens/shell/route")
local cloud_projects = require("@app/screens/shell/cloud_projects")
local store = require("@app/screens/chat/store")

local M = {}

M.NO_PROJECT = "none"
M.CLOUD = "cloud"
-- (Git refuses ":" in a ref name, so no branch can be called this.)
M.HERE_CHECKOUT = ":here"
local ONLINE_WINDOW = 70

M.remembered = ui.persist("chat_where", {
	device = nil :: string?,
	projects = {} :: { [string]: string },
})

export type Choices = {
	device: State<string?>,
	project: State<string?>,
	checkout: State<string?>,
	branch: State<string?>,
	active: () -> boolean,
	slot: string?,
	remember: boolean?,
	sends: boolean?,
}

export type Send = { device: string, name: string, project: string, branch: string?, clones: boolean }
export type Plan = {
	project: string?,
	device: string?,
	branch: string?,
	cwd: string?,
	worktree: boolean,
	cloud: boolean?,
	send: Send?,
	chat: string?,
}

local function ago(seconds: number): string
	local s = math.max(0, math.floor(seconds))
	local function near(unit: number): number
		return math.max(1, math.floor(s / unit + 0.5))
	end
	if s < 60 then
		return ui.t("chat.where.ago.just_now"):get()
	elseif s < 3570 then
		return ui.t("chat.where.ago.minutes", { n = near(60) }):get()
	elseif s < 84600 then
		return ui.t("chat.where.ago.hours", { n = near(3600) }):get()
	end
	return ui.t("chat.where.ago.days", { n = near(86400) }):get()
end

type Refs = { key: string, state: "idle" | "loading" | "ready" | "error" | "away", list: { store.Ref } }

function M.bind(c: Choices)
	local clock = ui.state("chat_where_clock", ui.now() / 1000)
	ui.effect(function()
		if not c.active() then
			return
		end
		clock:set(ui.now() / 1000)
		ui.every(15000, function()
			clock:set(ui.now() / 1000)
		end)
	end)
	local function online(d: sessions.Device): boolean
		if d.here then
			return true
		end
		if d.seen then
			return clock:get() - d.seen <= ONLINE_WINDOW
		end
		return d.online == true
	end

	local function computers(): { sessions.Device }
		return sessions.computers(sessions.devices:get())
	end
	local function device_row(id: string?): sessions.Device?
		for _, d in computers() do
			if d.id == id then
				return d
			end
		end
		return nil
	end
	local function project_row(id: string?): sessions.Project?
		if id == nil or id == M.NO_PROJECT then
			return nil
		end
		for _, p in sessions.projects:get() do
			if p.id == id then
				return p
			end
		end
		return nil
	end
	local function lives_on_cloud(p: sessions.Project?): boolean
		return p ~= nil and string.sub(p.device, 1, 6) == "cloud-"
	end
	local function cloud_repo(p: sessions.Project?): cloud.Repo?
		if not p then
			return nil
		end
		local found = cloud.reaches(p.github)
		if not found and lives_on_cloud(p) and p.github and cloud.on() then
			return { name = p.github :: string, private = false, pushed = 0 }
		end
		return found
	end
	local function on_cloud(): boolean
		return c.device:get() == M.CLOUD
	end
	local function on_device(device: string?): { sessions.Project }
		local out = {}
		for _, p in sessions.projects:get() do
			if if device == M.CLOUD then cloud_repo(p) ~= nil else p.device == device then
				table.insert(out, p)
			end
		end
		return out
	end
	local function cloud_offered(): boolean
		if not cloud.on() then
			return false
		end
		return #on_device(M.CLOUD) > 0
	end
	local function same_repo(p: sessions.Project, q: sessions.Project): boolean
		if p.repository and p.repository == q.repository then
			return true
		end
		return p.github ~= nil and q.github ~= nil and string.lower(p.github) == string.lower(q.github)
	end
	local function copy_on(p: sessions.Project, device: string): sessions.Project?
		for _, q in sessions.projects:get() do
			if q.device == device and q.id ~= p.id and q.git and same_repo(p, q) then
				return q
			end
		end
		return nil
	end
	local function own(id: string?): sessions.Project?
		local p = project_row(id)
		return if c.sends and p and p.git and p.device == sessions.here:get() then p else nil
	end
	local function takes(d: sessions.Device?): boolean
		return c.sends == true and d ~= nil and not d.here and d.work == true and d.work_off ~= true and online(d)
	end
	local function sends_to(): (sessions.Project?, sessions.Device?)
		local p = own(c.project:get())
		local d = device_row(c.device:get())
		if p and d and takes(d) then
			return p, d
		end
		return nil, nil
	end

	local devices = ui.computed(function(): { any }
		local out = {}
		local mine = own(c.project:get())
		for _, d in computers() do
			local up = online(d)
			local state: string? = nil
			if mine and up and not d.here then
				state = if d.work_off then "off" elseif copy_on(mine, d.id) then "has" elseif not d.work then "old" else "clones"
			end
			table.insert(out, {
				value = d.id,
				label = d.name,
				you = d.here or nil,
				offline = not up or nil,
				disabled = (not up or state == "off") or nil,
				state = state,
				note = if state and mine then ui.t(`chat.where.device.{state}`, { project = mine.name }):get() else nil,
				description = if up
					then nil
					elseif d.seen then ui.t("chat.where.device.offline_seen", { ago = ago(clock:get() - d.seen) }):get()
					else ui.t("chat.where.device.offline"):get(),
			})
		end
		if cloud_offered() then
			table.insert(out, { value = M.CLOUD, label = "Cloud", cloud = true })
		end
		return out
	end)

	local projects = ui.computed(function(): { any }
		local out = {}
		local chosen = c.project:get()
		local list = on_device(c.device:get())
		if takes(device_row(c.device:get())) then
			local sendable: { sessions.Project } = {}
			for _, p in on_device(sessions.here:get()) do
				if p.git then
					table.insert(sendable, p)
				end
			end
			for _, p in list do
				local copied = false
				for _, q in sendable do
					if q.device ~= p.device and same_repo(q, p) then
						copied = true
					end
				end
				if not copied then
					table.insert(sendable, p)
				end
			end
			list = sendable
		end
		local copies: { [string]: { sessions.Project } } = {}
		if c.device:get() == M.CLOUD then
			for _, p in list do
				if lives_on_cloud(p) then
					local key = cloud_projects.key(p)
					copies[key] = copies[key] or {}
					table.insert(copies[key], p)
				end
			end
		end
		local listed: { [string]: boolean } = {}
		for _, p in list do
			local key = if lives_on_cloud(p) then cloud_projects.key(p) else nil
			local group = if key then copies[key] else nil
			if group then
				if listed[key :: string] then
					continue
				end
				listed[key :: string] = true
				local lead = cloud_projects.lead(group)
				local value = lead.id
				for _, q in group do
					if q.id == chosen then
						value = q.id
					end
				end
				local l = route.look(lead.id) or { hue = route.hue(lead.id) }
				table.insert(out, { value = value, label = lead.name, hue = l.hue, src = l.src, emoji = l.emoji, project = lead.id, plain = not lead.git or nil })
				continue
			end
			local l = route.look(p.id) or { hue = route.hue(p.id) }
			table.insert(out, { value = p.id, label = p.name, hue = l.hue, src = l.src, emoji = l.emoji, project = p.id, plain = not p.git or nil })
		end
		if chosen and chosen ~= M.NO_PROJECT then
			local found = false
			for _, p in out do
				if p.value == chosen then
					found = true
				end
			end
			if not found then
				local p = project_row(chosen)
				table.insert(out, {
					value = chosen,
					label = if p then p.name else ui.t("chat.where.project.missing"):get(),
					warn = true,
					disabled = true,
					description = if p then ui.t("chat.where.project.elsewhere"):get() else ui.t("chat.where.project.gone"):get(),
				})
			end
		end
		return out
	end)

	ui.effect(function()
		if not c.active() then
			return
		end
		local p = project_row(c.project:get())
		if lives_on_cloud(p) then
			if cloud_repo(p) and c.device:peek() ~= M.CLOUD then
				c.device:set(M.CLOUD)
			end
			return
		end
		if c.device:peek() == M.CLOUD and cloud_repo(p) then
			return
		end
		if p and p.device ~= c.device:peek() and device_row(p.device) then
			if own(p.id) and takes(device_row(c.device:peek())) then
				return
			end
			c.device:set(p.device)
		end
	end)
	ui.effect(function()
		if not c.active() or not on_cloud() or cloud.now:get().phase ~= "ready" then
			return
		end
		if not cloud_offered() then
			local p = project_row(c.project:peek())
			c.device:set(if p and device_row(p.device) then p.device else sessions.now:peek().here)
		end
	end)
	ui.effect(function()
		if not c.active() then
			return
		end
		local d = c.device:get()
		if d and (device_row(d) or d == M.CLOUD) then
			return
		end
		local last = M.remembered:peek().device
		local pick = if last and device_row(last) then last else sessions.here:get()
		if pick and pick ~= d then
			c.device:set(pick)
		end
	end)
	local arrived = false
	ui.effect(function()
		local on = c.active()
		if on and not arrived then
			local mine, d = sends_to()
			if mine and d then
				c.device:set(mine.device)
			end
		end
		arrived = on
	end)
	local device_was: string? = c.device:peek()
	ui.effect(function()
		local d = c.device:get()
		if not c.active() or d == device_was then
			device_was = d
			return
		end
		device_was = d
		local chosen = c.project:peek()
		local here = on_device(d)
		local function there(id: string?): boolean
			if id == M.NO_PROJECT then
				return d ~= M.CLOUD
			end
			for _, p in here do
				if p.id == id then
					return true
				end
			end
			return false
		end
		if chosen ~= nil and there(chosen) then
			return
		end
		local mine = own(chosen)
		local row = device_row(d)
		if mine and row then
			if takes(row) then
				return
			end
			local copy = copy_on(mine, row.id)
			if copy then
				c.project:set(copy.id)
				return
			end
		end
		local last = if d then M.remembered:peek().projects[d] else nil
		local pick = if last and there(last) then last elseif here[1] then here[1].id else M.NO_PROJECT
		c.project:set(pick)
	end)
	ui.effect(function()
		local d = c.device:get()
		if not c.active() or c.project:get() ~= nil or not d or sessions.state:get() ~= "ready" then
			return
		end
		local here = on_device(d)
		local last = M.remembered:peek().projects[d]
		local pick = M.NO_PROJECT
		if last == M.NO_PROJECT then
			pick = last
		elseif last then
			for _, p in here do
				if p.id == last then
					pick = last
				end
			end
		end
		if pick == M.NO_PROJECT and last ~= M.NO_PROJECT and here[1] then
			pick = here[1].id
		end
		c.project:set(pick)
	end)
	ui.effect(function()
		if not c.active() or c.remember == false then
			return
		end
		local d, p = c.device:get(), c.project:get()
		if not d or sessions.state:get() ~= "ready" then
			return
		end
		local r = M.remembered:peek()
		if d == M.CLOUD then
			if p and p ~= M.NO_PROJECT and project_row(p) and r.projects[M.CLOUD] ~= p then
				local next = table.clone(r.projects)
				next[M.CLOUD] = p
				M.remembered:set { device = r.device, projects = next }
			end
			return
		end
		if not device_row(d) then
			return
		end
		local projects = r.projects
		local keep_project = p ~= nil and (p == M.NO_PROJECT or project_row(p) ~= nil)
		if r.device == d and (not keep_project or projects[d] == p) then
			return
		end
		local next = table.clone(projects)
		if keep_project then
			next[d] = p :: string
		end
		M.remembered:set { device = d, projects = next }
	end)

	local refs = ui.state(if c.slot then `chat_where_refs.{c.slot}` else "chat_where_refs", { key = "", state = "idle", list = {} } :: Refs)
	local project_was: string? = c.project:peek()
	local asked: string? = nil
	ui.effect(function()
		local id = c.project:get()
		if not c.active() then
			return
		end
		if id ~= project_was then
			local had = project_was
			project_was = id
			if had ~= nil and c.branch:peek() ~= nil then
				c.branch:set(nil)
			end
		end
		local p = project_row(id)
		local repo = if on_cloud() then cloud_repo(p) else nil
		if p and repo then
			local key = `cloud|{repo.name}`
			local was = refs:peek()
			if was.key == key and (was.state == "ready" or was.state == "error" or (was.state == "loading" and asked == key)) then
				return
			end
			asked = key
			refs:set { key = key, state = "loading", list = {} }
			cloud.branches(repo.name, repo.branch):after(function(list: any)
				if refs:peek().key == key then
					refs:set { key = key, state = "ready", list = list or {} }
				end
			end, function()
				if refs:peek().key == key then
					refs:set { key = key, state = "error", list = {} }
				end
			end)
			return
		end
		if not p or not p.git then
			if refs:peek().key ~= "" then
				refs:set { key = "", state = "idle", list = {} }
			end
			return
		end
		local d = device_row(p.device)
		local key = `{p.id}|{p.device}|{p.path}`
		if d and not online(d) then
			if refs:peek().key ~= key or refs:peek().state ~= "away" then
				refs:set { key = key, state = "away", list = {} }
			end
			return
		end
		local was = refs:peek()
		if was.key == key and (was.state == "ready" or was.state == "error" or (was.state == "loading" and asked == key)) then
			return
		end
		asked = key
		refs:set { key = key, state = "loading", list = if was.key == key then was.list else {} }
		local here = sessions.now:peek().here
		local ok, answer = pcall(store.refs, p.path, if p.device ~= here then p.device else nil)
		if not ok or answer == nil then
			refs:set { key = key, state = "error", list = {} }
			return
		end
		answer:after(function(list: any)
			if refs:peek().key == key then
				refs:set { key = key, state = "ready", list = list or {} }
			end
		end, function()
			if refs:peek().key == key then
				refs:set { key = key, state = "error", list = {} }
			end
		end)
	end)
	local copy_refs = ui.state(if c.slot then `chat_where_copy_refs.{c.slot}` else "chat_where_copy_refs", { key = "", state = "idle", list = {} } :: Refs)
	ui.effect(function()
		if not c.active() then
			return
		end
		local mine, d = sends_to()
		local copy = if mine and d then copy_on(mine, d.id) else nil
		if not copy then
			if copy_refs:peek().key ~= "" then
				copy_refs:set { key = "", state = "idle", list = {} }
			end
			return
		end
		local key = `{copy.id}|{copy.device}|{copy.path}`
		if copy_refs:peek().key == key then
			return
		end
		copy_refs:set { key = key, state = "loading", list = {} }
		local ok, answer = pcall(store.refs, copy.path, copy.device)
		if not ok or answer == nil then
			copy_refs:set { key = key, state = "error", list = {} }
			return
		end
		answer:after(function(list: any)
			if copy_refs:peek().key == key then
				copy_refs:set { key = key, state = "ready", list = list or {} }
			end
		end, function()
			if copy_refs:peek().key == key then
				copy_refs:set { key = key, state = "error", list = {} }
			end
		end)
	end)
	local function here_branch(): string?
		for _, ref in refs:get().list do
			if ref.current then
				return ref.name
			end
		end
		return nil
	end
	local sent_to: string? = nil
	ui.effect(function()
		if not c.active() then
			return
		end
		local mine, d = sends_to()
		local copies = copy_refs:get().list
		local key = if mine and d then `{mine.id}|{d.id}` else nil
		local fresh = key ~= sent_to
		sent_to = key
		local chosen = c.branch:peek()
		if not key or chosen == M.HERE_CHECKOUT then
			return
		end
		if not fresh then
			for _, ref in copies do
				if ref.name == chosen then
					return
				end
			end
		end
		c.branch:set(M.HERE_CHECKOUT)
	end)
	ui.effect(function()
		local r = refs:get()
		if not c.active() or r.state ~= "ready" or #r.list == 0 or sends_to() then
			return
		end
		local chosen = c.branch:peek()
		for _, ref in r.list do
			if ref.name == chosen then
				return
			end
		end
		local pick = r.list[1]
		for _, ref in r.list do
			if ref.current then
				pick = ref
			end
		end
		c.branch:set(pick.name)
	end)

	local branches = ui.computed(function(): { any }
		local out = {}
		local seen: { [string]: boolean } = {}
		local mine, d = sends_to()
		if mine and d then
			table.insert(out, {
				value = M.HERE_CHECKOUT,
				label = here_branch() or mine.name,
				icon = "monitor",
				tag = ui.t("chat.where.branch.from_here"):get(),
			})
			local first = true
			for _, ref in copy_refs:get().list do
				if type(ref) == "table" and ref.name ~= nil and not seen[ref.name] then
					seen[ref.name] = true
					table.insert(out, {
						value = ref.name,
						label = ref.name,
						icon = "git-branch",
						heading = if first then ui.t("chat.where.branch.on_device", { device = d.name }):get() else nil,
						tag = if ref.current
							then ui.t("chat.where.branch.current"):get()
							elseif ref.worktree then ui.t("chat.where.branch.worktree"):get()
							else nil,
					})
					first = false
				end
			end
			return out
		end
		for _, ref in refs:get().list do
			if type(ref) == "table" and ref.name ~= nil and not seen[ref.name] then
				seen[ref.name] = true
				table.insert(out, {
					value = ref.name,
					label = ref.name,
					icon = "git-branch",
					tag = if ref.current
						then ui.t(if on_cloud() then "chat.where.branch.default" else "chat.where.branch.current"):get()
						elseif ref.worktree then ui.t("chat.where.branch.worktree"):get()
						else nil,
				})
			end
		end
		return out
	end)
	local function branches_empty(query: string): any
		local r = refs:peek()
		if query ~= "" then
			return { title = ui.t("chat.where.branches_empty.no_matches"), hint = ui.t("chat.where.branches_empty.no_matches_hint", { query = query }) }
		elseif r.state == "loading" then
			return { title = ui.t("chat.where.branches_empty.loading") }
		elseif r.state == "away" then
			return { title = ui.t("chat.where.branches_empty.offline"), hint = ui.t("chat.where.branches_empty.offline_hint") }
		elseif r.state == "error" then
			if on_cloud() then
				return { title = ui.t("chat.where.branches_empty.error"), hint = ui.t("chat.where.branches_empty.error_cloud_hint") }
			end
			return { title = ui.t("chat.where.branches_empty.error"), hint = ui.t("chat.where.branches_empty.error_hint") }
		end
		return { title = ui.t("chat.where.branches_empty.none"), hint = ui.t("chat.where.branches_empty.none_hint") }
	end

	local blocked = ui.computed(function(): string?
		if not c.active() then
			return nil
		end
		local id = c.project:get()
		if id and id ~= M.NO_PROJECT then
			local p = project_row(id)
			if not p then
				return ui.t("chat.where.blocked.project_gone"):get()
			end
		end
		if on_cloud() and (id == nil or id == M.NO_PROJECT) then
			return ui.t("chat.where.blocked.cloud_needs_project"):get()
		end
		return nil
	end)
	local landed: Plan? = nil
	local function plan(): Plan
		if landed then
			return landed
		end
		local p = project_row(c.project:peek())
		if not p then
			return { project = nil, device = c.device:peek(), branch = nil, cwd = nil, worktree = false }
		end
		local name = c.branch:peek()
		local mine, d = sends_to()
		if mine and d then
			local copy = copy_on(mine, d.id)
			if name == M.HERE_CHECKOUT or name == nil or not copy then
				local branch = here_branch()
				return {
					project = mine.id,
					device = d.id,
					branch = branch,
					cwd = mine.path,
					worktree = false,
					send = { device = d.id, name = d.name, project = mine.name, branch = branch, clones = copy == nil },
				}
			end
			if c.checkout:peek() == "worktree" then
				return { project = copy.id, device = copy.device, branch = name, cwd = copy.path, worktree = true }
			end
			for _, ref in copy_refs:peek().list do
				if ref.name == name and ref.worktree then
					return { project = copy.id, device = copy.device, branch = name, cwd = ref.worktree, worktree = false }
				end
			end
			return { project = copy.id, device = copy.device, branch = name, cwd = copy.path, worktree = false }
		end
		if c.device:peek() == M.CLOUD and cloud_repo(p) then
			return { project = p.id, device = nil, branch = name, cwd = nil, worktree = false, cloud = true }
		end
		if c.checkout:peek() == "worktree" and p.git then
			return { project = p.id, device = p.device, branch = name, cwd = p.path, worktree = true }
		end
		for _, ref in refs:peek().list do
			if ref.name == name and ref.worktree then
				return { project = p.id, device = p.device, branch = name, cwd = ref.worktree, worktree = false }
			end
		end
		return { project = p.id, device = p.device, branch = name, cwd = p.path, worktree = false }
	end

	local function sending_here(): boolean
		local mine, d = sends_to()
		local b = c.branch:get()
		return c.active() and mine ~= nil and d ~= nil and (b == nil or b == M.HERE_CHECKOUT)
	end
	local function note(): { text: string, clones: boolean }?
		local mine, d = sends_to()
		if not mine or not d or not sending_here() then
			return nil
		end
		if copy_on(mine, d.id) then
			return { text = ui.t("chat.where.send.goes", { branch = here_branch() or mine.name, device = d.name }):get(), clones = false }
		end
		return { text = ui.t("chat.where.send.clones", { device = d.name, project = mine.name }):get(), clones = true }
	end
	local function devices_foot(): string?
		if not c.active() or not own(c.project:get()) then
			return nil
		end
		for _, d in computers() do
			if not d.here then
				return ui.t("chat.where.device.foot"):get()
			end
		end
		return nil
	end
	local profiles = ui.state(if c.slot then `chat_where_profiles.{c.slot}` else "chat_where_profiles", {} :: { [string]: any })
	local function set_profile(id: string, p: any)
		local next = table.clone(profiles:peek())
		next[id] = p
		profiles:set(next)
	end
	local profile = {
		get = function(id: string): any?
			local p = profiles:get()[id]
			return if type(p) == "table" then p else nil
		end,
		want = function(id: string)
			local d = device_row(id)
			if profiles:peek()[id] ~= nil or not d or d.here or not online(d) then
				return
			end
			set_profile(id, "asked")
			sessions.device_profile(id):after(function(p: any)
				set_profile(id, if type(p) == "table" then p else false)
			end, function()
				set_profile(id, false)
			end)
		end,
	}

	return {
		devices = devices,
		projects = projects,
		branches = branches,
		branches_empty = branches_empty,
		blocked = blocked,
		plan = plan,
		refs = refs,
		note = note,
		sending_here = sending_here,
		devices_foot = devices_foot,
		profile = profile,
		land = function(p: Plan?)
			landed = p
		end,
	}
end

return M
