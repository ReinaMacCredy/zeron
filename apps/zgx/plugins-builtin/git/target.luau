--!strict

-- The checkout the Git page shows: a project's own folder, or a worktree a chat of it works in.
export type Checkout = { key: string, device: string?, cwd: string, chat: string?, main: boolean }
export type Project = { id: string, name: string, checkouts: { Checkout } }

return function(zeron: any)
	local M = {}
	local kept = zeron.store("page", nil)

	local function key_of(device: string?, cwd: string): string
		return `{device or ""}|{(string.gsub(cwd, "(.)/+$", "%1"))}`
	end
	M.key_of = key_of

	-- One for each repository, whichever devices have it; this one's folder first.
	M.projects = ui.computed(function(): { Project }
		local by: { [string]: { any } } = {}
		local group_of: { [string]: string } = {}
		for id, p in zeron.projects() do
			if type(p.path) == "string" and p.path ~= "" then
				local group = p.repository or `project:{id}`
				group_of[id] = group
				by[group] = by[group] or {}
				table.insert(by[group], { id = id, p = p })
			end
		end
		local chats: { [string]: { any } } = {}
		for id, s in zeron.sessions() do
			local group = s.project and group_of[s.project]
			if group and type(s.cwd) == "string" and s.cwd ~= "" then
				chats[group] = chats[group] or {}
				table.insert(chats[group], { id = id, s = s })
			end
		end
		local out: { Project } = {}
		for group, members in by do
			table.sort(members, function(a, b)
				if (a.p.here == true) ~= (b.p.here == true) then
					return a.p.here == true
				end
				return a.id < b.id
			end)
			local checkouts: { Checkout } = {}
			local seen: { [string]: boolean } = {}
			for _, m in members do
				local key = key_of(m.p.device, m.p.path)
				if not seen[key] then
					seen[key] = true
					table.insert(checkouts, { key = key, device = m.p.device, cwd = m.p.path, main = true })
				end
			end
			local list = chats[group] or {}
			table.sort(list, function(a, b)
				return (tonumber(a.s.updated) or 0) > (tonumber(b.s.updated) or 0)
			end)
			for _, c in list do
				local key = key_of(c.s.device, c.s.cwd)
				if not seen[key] then
					seen[key] = true
					table.insert(checkouts, { key = key, device = c.s.device, cwd = c.s.cwd, chat = c.id, main = false })
				end
			end
			table.insert(out, { id = members[1].id, name = members[1].p.name or members[1].id, checkouts = checkouts })
		end
		table.sort(out, function(a, b)
			return string.lower(a.name) < string.lower(b.name)
		end)
		return out
	end)

	local function holding(key: string): (Project?, Checkout?)
		for _, p in M.projects:get() do
			for _, c in p.checkouts do
				if c.key == key then
					return p, c
				end
			end
		end
		return nil, nil
	end

	-- What was chosen, while it is there; else the project last worked in.
	function M.now(): (Project?, Checkout?)
		local v = kept:get()
		if type(v) == "table" and type(v.cwd) == "string" then
			local p, c = holding(key_of(v.device, v.cwd))
			if p then
				return p, c
			end
			for _, project in M.projects:get() do
				if project.id == v.project then
					return project, project.checkouts[1]
				end
			end
		end
		local latest: any = nil
		for _, s in zeron.sessions() do
			if type(s.cwd) == "string" and (not latest or (tonumber(s.updated) or 0) > (tonumber(latest.updated) or 0)) then
				latest = s
			end
		end
		if latest then
			local p = holding(key_of(latest.device, latest.cwd))
			if p then
				return p, p.checkouts[1]
			end
		end
		local first = M.projects:get()[1]
		return first, if first then first.checkouts[1] else nil
	end

	function M.choose(device: string?, cwd: string)
		local p = holding(key_of(device, cwd))
		kept:set({ device = device, cwd = cwd, project = if p then p.id else nil })
	end

	function M.open(device: string?, cwd: string)
		M.choose(device, cwd)
		zeron.open({ plugin = "git", page = "git" })
	end

	-- The chat that worked in a folder last.
	function M.chat_in(device: string?, cwd: string): string?
		local key, found, at = key_of(device, cwd), nil :: string?, -1
		for id, s in zeron.sessions() do
			local updated = tonumber(s.updated) or 0
			if type(s.cwd) == "string" and updated > at and key_of(s.device, s.cwd) == key then
				found, at = id, updated
			end
		end
		return found
	end

	return M
end
