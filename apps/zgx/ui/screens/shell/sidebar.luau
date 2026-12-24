-- The main window's sidebar: the design system's (ds.Sidebar) on the engine's sessions (@account/sessions).

local ds = require("@ds")
local ContextMenu = require("@ds/context_menu")
local sessions = require("@account/sessions")
local bots = require("@app/screens/bots/store")
local bots_panel = require("@app/screens/bots/panel")
local project_calls = require("@account/projects")
local project_editor_used = ui.state("shell_project_editor_used", false)
local function project_editor(): any
	return require("@app/screens/shell/project_editor")
end
local auth = require("@account/auth")
local status = require("@ds/status")
local route = require("@app/screens/shell/route")
local rail = require("@app/screens/shell/rail")
local view = require("@app/screens/shell/view")
local fit = require("@app/screens/shell/fit")
local boundary = require("@app/screens/shell/boundary")
local top_bar = require("@app/screens/shell/top_bar")
local locale = require("@ds/locale")
local ds_session_row = require("@ds/session_row")
local activity = require("@app/screens/shell/activity")
local delegates = require("@app/screens/shell/delegates")

export type Props = {
	collapsed: State<boolean>,
	limit: (() -> number)?,
	direct: (() -> boolean)?,
	island: boolean?,
	top: (number | () -> number)?,
	card: boolean?,
}

local shared = {
	inbox = ui.persist("shell_sidebar_inbox", false),
	active_first = ui.persist("shell_sidebar_active_first", false),
	-- How it groups what stands in none of your groups, as levels in order
	-- (`{ "project", "device" }`: by project, then device; none, one list,
	-- until chosen). Kept as one choice before ("project"): read and kept as
	-- its levels from now (below).
	organize = ui.persist("shell_sidebar_organize", {} :: any),
	organize_order = ui.persist("shell_sidebar_organize_order", { "project", "device" }),
	sort = ui.persist("shell_sidebar_sort", "updated"),
	width = ui.persist("shell_sidebar_width", fit.SIDEBAR_DEFAULT),
	details = {
		-- (Zeron's "Show archived": off until asked for.)
		archived = ui.persist("shell_sidebar_show_archived", true),
		-- (Zeron's project filter over the list: off until asked for.)
		project_filter = ui.persist("shell_sidebar_show_project_filter", true),
		working = ui.persist("shell_sidebar_show_working", true),
		pr = ui.persist("shell_sidebar_show_pr", false),
		-- The projects with none but archived sessions, folded into one row
		-- at the projects' end: listed there (closed until it's opened), or
		-- not at all (until asked for).
		empty_projects = ui.persist("shell_sidebar_show_empty_projects", false),
		keep_active = ui.persist("shell_sidebar_keep_active", false),
	},
	expanded = ui.state("shell_sidebar_expanded", {} :: { [string]: boolean }),
	project = ui.persist("shell_sidebar_project", nil :: string?),
	places = ui.state("shell_places", { pinned = {}, sections = {} } :: sessions.Places),
	selected = ui.state("shell_selected", nil :: string?),
	marked = ui.state("shell_sidebar_marked", {} :: { [string]: boolean }),
	offset = ui.state("shell_sidebar_offset", 0),
	folded = ui.persist("shell_sidebar_folded", { ["group:inbox:settled"] = true } :: { [string]: boolean }),
}

local function same(a: any, b: any): boolean
	if type(a) ~= "table" or type(b) ~= "table" then
		return a == b
	end
	for k, v in a do
		if not same(v, b[k]) then
			return false
		end
	end
	for k in b do
		if a[k] == nil then
			return false
		end
	end
	return true
end

local function plain(p: sessions.Places): sessions.Places
	local sections = {}
	for _, s in p.sections do
		table.insert(sections, { id = s.id, name = s.name, sessions = table.clone(s.sessions), pinned = s.pinned == true })
	end
	return { pinned = table.clone(p.pinned), sections = sections }
end

local heard: sessions.Places? = nil
local sent: sessions.Places? = nil
local sent_at = 0
local ANSWER_MS = 5000
ui.effect(function()
	local theirs = plain(sessions.places:get())
	if heard and same(theirs, heard) then
		return
	end
	heard = theirs
	if sent then
		if same(theirs, sent) then
			sent = nil
		elseif ui.now() - sent_at < ANSWER_MS then
			return
		else
			sent = nil
			ds.toast.show { title = locale.s("shell.sidebar.notice.unconfirmed"), tone = "danger" }
		end
	end
	if not same(theirs, plain(shared.places:peek())) then
		shared.places:set(theirs)
	end
end)
local last_placed: sessions.Places? = nil
ui.effect(function()
	local mine = plain(shared.places:get())
	if sessions.now:peek().state ~= "ready" then
		return
	end
	if (heard and same(mine, heard)) or (last_placed and same(mine, last_placed)) then
		return
	end
	sent, sent_at, last_placed = mine, ui.now(), mine
	sessions.place(mine)
end)
local place_failures = 0
ui.effect(function()
	local failed = (sessions.now:get() :: any).place_failed
	if type(failed) == "table" and failed.n ~= place_failures then
		place_failures = failed.n
		ds.toast.show { title = locale.s("shell.sidebar.notice.not_saved", { why = failed.words }), tone = "danger" }
	end
end)
-- Your sections' folds are the engine's, on every device: what it says
-- folds them here, and folding one here tells it.
ui.effect(function()
	local sections = sessions.places:get().sections
	local mine = shared.folded:peek()
	local next: { [string]: boolean }? = nil
	for _, s in sections do
		local folded = s.collapsed == true
		if (mine[s.id] == true) ~= folded then
			next = next or table.clone(mine)
			;(next :: any)[s.id] = if folded then true else nil
		end
	end
	if next then
		shared.folded:set(next)
	end
end)
ui.effect(function()
	local mine = shared.folded:get()
	for _, s in sessions.now:peek().places.sections do
		local folded = mine[s.id] == true
		if folded ~= (s.collapsed == true) then
			sessions.collapse(s.id, folded)
		end
	end
end)
local made = false
ui.effect(function()
	local id = shared.selected:get()
	if not made then
		made = true
		return
	end
	if id and id ~= route.chat:peek().session then
		route.open_session(id)
	end
end)
ui.effect(function()
	local s = route.chat:get().session
	if shared.selected:peek() ~= s then
		shared.selected:set(s)
	end
end)

local sent_loaded = false
ui.effect(function()
	if sent_loaded or sessions.state:get() ~= "ready" then
		return
	end
	sent_loaded = true
	sessions.load_sent()
end)

local settled = false
ui.effect(function()
	route.current:get()
	if settled and next(shared.marked:peek()) ~= nil then
		shared.marked:set({})
	end
	settled = true
end)

local function devices(): ({ [string]: string }, string?)
	local names: { [string]: string } = {}
	local here: string? = nil
	local here_id = sessions.here:get()
	for _, d in sessions.devices:get() do
		names[d.id] = d.name
		if d.here or d.id == here_id then
			here = d.name
		end
	end
	return names, here
end

-- A device's look by its name (ds/device_mark's): this device's is its glyph,
-- quiet, for its group's header and a chat's card.
local function device_look(name: string): { name: string, icon: string, ink: string, offline: boolean? }?
	local here_id = sessions.here:get()
	for _, d in sessions.devices:get() do
		if d.name == name then
			if d.here or d.id == here_id then
				return { name = d.name, icon = sessions.device_icon(d.platform), ink = "$text.secondary" }
			end
			return sessions.device_look(d.id) :: any
		end
	end
	return nil
end

local function device_named(name: string, project: string?): string?
	local now = sessions.now:peek()
	local own: string? = nil
	for _, p in now.projects do
		if p.id == project then
			own = p.device
		end
	end
	local first, cloud = nil :: string?, nil :: string?
	for _, d in now.devices do
		if d.name == name then
			if d.id == own then
				return d.id
			elseif d.cloud then
				cloud = cloud or d.id
			else
				first = first or d.id
			end
		end
	end
	return first or cloud
end

local NO_PROJECT = "none"
local asks = ui.shared("chat.asks", {} :: { [string]: string })
local ASKED: { [string]: string } = { approval = "approval", question = "input" }
local function asked_under(c: sessions.Chat, asked: { [string]: string }): string?
	if next(asked) == nil then
		return nil
	end
	local found: string? = nil
	for _, child in sessions.children(c.id) do
		local ask = asked[child.id]
		if child.child_kind == "subagent" and ask then
			if ask == "approval" then
				return "approval"
			elseif c.status == nil or c.status == "done" or c.status == "waiting" then
				found = "input"
			end
		end
	end
	return found
end

local KNOWN = { working = true, waiting = true, input = true, approval = true, failed = true, done = true, woke = true, idle = true }
local filter = ui.shared("sidebar.filter", nil :: any)
local filter_by = ui.shared("sidebar.filter_by", nil :: any)
type Narrow = { statuses: { [string]: boolean }, words: { string }, by: string }
local narrow = ui.computed(function(): Narrow?
	local f = filter:get()
	if type(f) ~= "table" or type(f.statuses) ~= "table" then
		return nil
	end
	local statuses: { [string]: boolean } = {}
	local words: { string } = {}
	for _, w in f.statuses do
		if type(w) == "string" and KNOWN[w] and not statuses[w] then
			statuses[w] = true
			table.insert(words, w)
		end
	end
	if #words == 0 then
		return nil
	end
	local named = filter_by:get()
	local by = if type(named) == "string" and named ~= "" then string.sub(named, 1, 40) else locale.s("shell.sidebar.filter.a_plugin")
	return { statuses = statuses, words = words, by = by }
end)
local function say(word: string): string
	return locale.s(`shell.sidebar.filter.state.{word}`)
end

local function only_project(): string?
	if not shared.details.project_filter:get() then
		return nil
	end
	local id = shared.project:get()
	if not id then
		return nil
	end
	for _, p in sessions.projects:get() do
		if p.id == id then
			return id
		end
	end
	return nil
end
ui.effect(function()
	if not shared.details.project_filter:get() and shared.project:peek() ~= nil then
		shared.project:set(nil)
	end
end)

local made_rows: { [string]: { [string]: any } } = {}
local function kept(row: { [string]: any }): { [string]: any }
	local was = made_rows[row.id]
	if was then
		local same = true
		for k, v in row do
			if was[k] ~= v then
				same = false
				break
			end
		end
		if same then
			for k in was do
				if row[k] == nil then
					same = false
					break
				end
			end
		end
		if same then
			return was
		end
	end
	made_rows[row.id] = row
	return row
end

local function checkouts_of(p: any, all: { any }): { any }
	local out: { any } = {}
	for _, q in all do
		if q.id == p.id or (p.repository and q.repository == p.repository) then
			table.insert(out, q)
		end
	end
	table.sort(out, function(a: any, b: any): boolean
		local x, y = a.created or math.huge, b.created or math.huge
		if x ~= y then
			return x < y
		end
		return a.id < b.id
	end)
	return out
end
local function oldest_checkout(p: any, all: { any }): any
	return checkouts_of(p, all)[1]
end
-- Whether `project` falls under the filter on `just`: a repository's checkouts are one.
local function in_filter(project: string?, just: string): boolean
	local all = sessions.now:peek().projects
	local mine, theirs = nil :: any, nil :: any
	for _, p in all do
		if p.id == project then
			mine = oldest_checkout(p, all)
		end
		if p.id == just then
			theirs = oldest_checkout(p, all)
		end
	end
	return mine ~= nil and theirs ~= nil and mine.id == theirs.id
end
-- Where a new chat in project `id`'s repository starts: its clone on this device,
-- else `id`.
local function checkout_here(id: string?): string?
	local now = sessions.now:peek()
	for _, p in now.projects do
		if p.id == id then
			for _, q in checkouts_of(p, now.projects) do
				if q.device == now.here then
					return q.id
				end
			end
		end
	end
	return id
end

local composers = ui.shared("chat.composer.drafts", {} :: { [string]: any })
local unsent_ids = ui.computed(function(): { [string]: boolean }
	local out: { [string]: boolean } = {}
	for id, d in composers:get() do
		if id ~= "" and type(d) == "table" and ((type(d.text) == "string" and d.text ~= "") or (type(d.cargo) == "table" and #d.cargo > 0)) then
			out[id] = true
		end
	end
	return out
end)

local function settled_at(c: any, status: string?, days: number, at: number): number?
	if status == "working" or status == "input" or status == "approval" then
		return nil
	end
	local activity = c.last_message
	local settle = c.settle
	if settle and (activity == nil or activity <= settle.at) then
		return if settle.settled then settle.at else nil
	end
	return if activity and activity < at - days * 86400 then activity else nil
end
-- Marked done by hand, and nothing said there since.
local function put_down(c: any): boolean
	local settle = c.settle
	return settle ~= nil and settle.settled == true and (c.last_message == nil or c.last_message <= settle.at)
end
local inbox_marks: { [string]: { working: boolean, since: number? } } = {}
local function inbox_place(c: any, status: string?, days: number, working_shelf: boolean, at: number): (string, number)
	local working = status == "working" or status == "waiting"
	local mark = inbox_marks[c.id]
	if not mark then
		mark = { working = working, since = nil }
		inbox_marks[c.id] = mark
	elseif mark.working ~= working then
		mark.working = working
		mark.since = at
	end
	local settled = settled_at(c, status, days, at)
	if settled then
		return "settled", settled
	end
	local anchor = math.max(c.created or 0, c.unsettled or 0)
	if not working_shelf then
		return "inbox", anchor
	end
	local base = math.max(c.last_message or anchor, anchor)
	if working then
		return "working", c.started or mark.since or base
	end
	return "inbox", math.max(mark.since or base, base)
end
local function work_words(tasks: any): string?
	if tasks == nil then
		return nil
	end
	local parts: { string } = {}
	if tasks.agents > 0 then
		table.insert(parts, locale.s("ds.sidebar.work.subagents", { n = tasks.agents }))
	end
	if tasks.shells > 0 then
		table.insert(parts, locale.s("ds.sidebar.work.shells", { n = tasks.shells }))
	end
	if tasks.others > 0 then
		table.insert(parts, locale.s("ds.sidebar.work.tasks", { n = tasks.others }))
	end
	return table.concat(parts, " · ")
end

-- peeked, not tracked: read from a shortcut or a click, never a computed
route.narrowed_project(function(): string?
	if not shared.details.project_filter:peek() then
		return nil
	end
	local id = shared.project:peek()
	for _, p in sessions.now:peek().projects do
		if p.id == id then
			return checkout_here(id)
		end
	end
	return nil
end)

type Groups = { list: { ds.SidebarProject }, of: { [string]: string } }
local groups = ui.computed(function(): Groups
	local all = sessions.now:get().projects
	local out: Groups = { list = {}, of = {} }
	local seen: { [string]: boolean } = {}
	for _, p in all do
		local first = oldest_checkout(p, all)
		out.of[p.id] = first.id
		if not seen[first.id] then
			seen[first.id] = true
			local l = route.look(first.id) or { hue = route.hue(first.id) }
			table.insert(out.list, { id = first.id, name = first.name, hue = l.hue, src = l.src, emoji = l.emoji, mono = (first :: any).icon == nil and l.src == nil and l.emoji == nil, seed = first.path, sessions = {} })
		end
	end
	table.insert(out.list, { id = NO_PROJECT, name = locale.s("shell.sidebar.chats"), icon = "side-chat", mono = true, mono_name = "Home", seed = "home", sessions = {} })
	return out
end)

local shelf = ui.computed(function(): { any }
	local names = devices()
	local of = groups:get().of
	local out = {}
	for _, c in sessions.archived:get() do
		table.insert(out, {
			id = c.id,
			title = c.title,
			time = c.updated,
			created = c.created,
			agent = c.agent,
			harness = c.harness,
			agent_icon = c.agent_icon,
			device = names[c.device] or locale.s("shell.sidebar.unknown_device"),
			branch = c.branch,
			project = (c.project and of[c.project]) or NO_PROJECT,
		})
	end
	return out
end)

local projects = ui.computed(function(): { ds.SidebarProject }
	local now = sessions.now:get()
	local asked = asks:get()
	local only = narrow:get()
	local just = only_project()
	local names = devices()
	local unsent = unsent_ids:get()
	local in_inbox = shared.inbox:get()
	local working_shelf = shared.details.working:get()
	local days = if (now :: any).settle_after_days and (now :: any).settle_after_days > 0 then (now :: any).settle_after_days else 3
	local at = os.time()
	local paths: { [string]: any } = {}
	for _, p in now.projects do
		paths[p.id] = p
	end
	local out: { ds.SidebarProject } = {}
	local by: { [string]: ds.SidebarProject } = {}
	local made: { [string]: ds.SidebarProject } = {}
	local all = groups:get()
	for _, g in all.list do
		local group = table.clone(g)
		group.sessions = {}
		made[g.id] = group
		if g.id ~= NO_PROJECT then
			table.insert(out, group)
		end
	end
	for id, group in all.of do
		by[id] = made[group]
	end
	local loose = made[NO_PROJECT]
	local just_group = if just then by[just] else nil
	local listed: { [any]: boolean } = {}
	for _, c in now.chats do
		local group = if c.project and not c.continued then by[c.project] else nil
		if group then
			listed[group] = true
		end
	end
	local archived: { [any]: boolean } = {}
	for _, c in now.archived or {} do
		local group = if c.project then by[c.project] else nil
		if group then
			archived[group] = true
			if not listed[group] and group ~= just_group then
				group.empty = true
			end
		end
	end
	for _, group in out do
		if not listed[group] and not archived[group] and group ~= just_group then
			group.unused = true
		end
	end
	for _, c in now.chats do
		if bots.of_chat(c.id) or c.continued then
			continue
		end
		if just and not (just_group and c.project and by[c.project] == just_group) then
			continue
		end
		local group = (c.project and by[c.project]) or loose
		-- (Waiting on you beats working: an approval, then a question.)
		local asking = ASKED[asked[c.id] or ""] or asked_under(c, asked)
		local goal_waits = asking == nil and sessions.goal_waits(c)
		local status = asking or (if goal_waits then "input" else c.status)
		-- (The Activity view's: woken from sleep and not looked at since, the
		-- alarm, unless it's asking for you or under way. Which shelf it's
		-- on, and its place; asleep, its corner says when it wakes. Off, none
		-- of it.)
		local act = activity.on:get()
		if act and c.woke and (status == nil or status == "done") then
			status = "woke"
		end
		if only and not only.statuses[status or "idle"] then
			continue
		end
		local room = c :: any
		local on_shelf = activity.shelf(c, status)
		local shelf: string?, rank: number? = on_shelf, nil
		if act then
			rank = activity.rank(c, on_shelf)
		elseif in_inbox then
			shelf, rank = inbox_place(room, status, days, working_shelf, at)
		end
		local tasks = room.tasks
		local project = if c.project then paths[c.project] else nil
		table.insert(group.sessions, kept({
			id = c.id,
			title = c.title,
			status = status :: any,
			time = if on_shelf == "asleep" and c.sleep_until then activity.wakes_in(c.sleep_until) else c.updated,
			created = c.created,
			agent = c.agent :: any,
			harness = room.harness,
			agent_icon = room.agent_icon,
			device = names[c.device] or locale.s("shell.sidebar.unknown_device"),
			branch = c.branch,
			base = if room.tree then room.source_branch else nil,
			-- (Its side chats working count as its subagents do, as its
			-- lanes' badge counts them: screens/chat/lanes.)
			subagents = (c.running_subagents or 0) + (c.working_side_chats or 0),
			started = room.started,
			ring = if tasks and (tasks.held and status == "working" or status == nil or status == "done" or goal_waits) then tasks.agents + tasks.shells + tasks.others else nil,
			work_label = if tasks and tasks.held and status == "working" then work_words(tasks) else nil,
			ask_label = if goal_waits then locale.s("ds.sidebar.goal_paused") else nil,
			ask_icon = if goal_waits then "target" else nil,
			marks = if room.marks and #room.marks > 0 then table.concat(room.marks, ",") else nil,
			tree_kind = if room.tree then room.tree.kind else nil,
			tree_commits = if room.tree then room.tree.commits else nil,
			tree_dirty = if room.tree then room.tree.dirty else nil,
			worktree = project ~= nil and project.git == true and room.cwd ~= nil and room.cwd ~= project.path,
			remote = now.here ~= nil and c.device ~= now.here,
			created_by = room.created_by,
			delegated = if delegates.is(c.id) then true else nil,
			lead = if delegates.group(c.id) ~= c.id then delegates.group(c.id) else nil,
			settled = if put_down(room) then true else nil,
			over = if asking == nil and delegates.over(c) then true else nil,
			unsent = unsent[c.id] == true,
			shelf = shelf :: any,
			rank = rank,
		}) :: any)
	end
	if #loose.sessions > 0 then
		table.insert(out, loose)
	end
	if only then
		local kept: { ds.SidebarProject } = {}
		for _, g in out do
			if #g.sessions > 0 then
				table.insert(kept, g)
			end
		end
		return kept
	end
	return out
end)

local ALL = "::all"
local function add_a_project()
	local add: any = boundary.load("@app/screens/shell/add_project")
	if add then
		add.open()
	end
end
local function offline(p: any): boolean
	local now = sessions.now:get()
	for _, d in now.devices do
		if d.id == p.device then
			return not d.online
		end
	end
	return true
end
local project_menu_of: (id: string) -> { any }? = function()
	return nil
end
local function project_filter(): Node
	local chosen = ui.computed(function(): string
		return only_project() or ALL
	end)
	local value = {
		get = function(_): string
			return chosen:get()
		end,
		peek = function(_): string
			return chosen:peek()
		end,
		set = function(_, v: string)
			shared.project:set(if v == ALL then nil else v)
		end,
	}
	return ui.show(
		function(): boolean
			return shared.details.project_filter:get()
		end,
		ui.div {
			id = "sidebar-project-filter",
			shrink = 0,
			ds.Dropdown {
				value = value :: any,
				icon = "folder",
				width = 280,
				wrap_item = function(item: any, row: Node): Node
					if item.value == ALL then
						return row
					end
					return ContextMenu {
						label = locale.t("ds.sidebar.session_actions"),
						w_full = true,
						items = function()
							return project_menu_of(item.value) or {}
						end,
						row,
					}
				end,
				trigger = function(m: any): Node
					local function says(): string
						local id = only_project()
						for _, p in sessions.now:peek().projects do
							if p.id == id then
								return locale.s("ds.sidebar.filter_is", { name = p.name })
							end
						end
						return locale.s("ds.sidebar.filter_by")
					end
					return ui.presence(says, function(tip: string): Node
						return ds.IconButton {
							icon = "lucide-list-filter",
							label = tip,
							tooltip = tip,
							tone = "quiet",
							lit = function(): boolean
								return m.open:get() or only_project() ~= nil
							end,
							on_click = m.toggle,
						}
					end)
				end,
				search = function(): string
					return locale.s("shell.sidebar.project_filter.search")
				end,
				actions = {
					{
						label = ui.t("shell.sidebar.project_filter.new_project") :: any,
						icon = "plus",
						on_click = add_a_project,
					},
				},
				items = function(): { any }
					local out: { any } = { { value = ALL, label = locale.s("shell.sidebar.project_filter.all_projects"), icon = "folder-with-files" } }
					local all = sessions.projects:get()
					local seen: { [string]: boolean } = {}
					for _, p in all do
						local first = oldest_checkout(p, all)
						if not seen[first.id] then
							seen[first.id] = true
							local l = route.look(first.id) or { hue = route.hue(first.id) }
							table.insert(out, {
								value = first.id,
								label = first.name,
								hue = l.hue,
								src = l.src,
								emoji = l.emoji,
								warn = offline(first),
								project = first.id,
							})
						end
					end
					return out
				end,
			},
		}
	)
end

local function filter_notice(): Node
	local function says(): string
		local only = narrow:get()
		if not only then
			return ""
		end
		local names: { string } = {}
		for _, w in only.words do
			table.insert(names, say(w))
		end
		local list = if #names == 1
			then names[1]
			else locale.s("shell.sidebar.filter.list_last", {
				rest = table.concat(names, locale.s("shell.sidebar.filter.list_sep"), 1, #names - 1),
				last = names[#names],
			})
		return locale.s("shell.sidebar.filter.notice", { by = only.by, list = list })
	end
	return ui.show(
		function(): boolean
			return narrow:get() ~= nil
		end,
		ui.row {
			id = "sidebar-filter",
			w_full = true,
			shrink = 0,
			px = "$space.2",
			gap = "$space.2",
			items = "start",
			ui.text { says, grow = 1, min_w = 0, wrap = true, text_size = "$font.size.xs", color = "$text.tertiary" },
			ds.Link {
				ui.t("shell.sidebar.filter.show_all") :: any,
				tone = "quiet",
				size = "sm",
				on_click = function()
					filter:set(nil)
				end,
			},
		}
	)
end

-- What the connection line says (production's connection pill: no
-- surface, a faint caption; the amber dot when offline or a change wasn't
-- saved, the working ring while reconnecting). Healthy: nothing.
local CONNECTION: { [string]: string } = {
	unsaved = "shell.sidebar.connection.unsaved",
	offline = "shell.sidebar.connection.offline",
	reconnecting = "shell.sidebar.connection.reconnecting",
}
local function connection(): string?
	local c: any = sessions.connection:get()
	return if type(c) == "string" and CONNECTION[c] then c else nil
end
local function connection_line(): Node
	return ui.show(
		function(): boolean
			return connection() ~= nil
		end,
		ui.row {
			id = "connection-line",
			w_full = true,
			shrink = 0,
			px = "$space.2",
			pb = "$space.2",
			gap = "$zeron.space.tight",
			items = "center",
			ui.row {
				shrink = 0,
				w = 12,
				items = "center",
				ui.presence(function(): string
					return if connection() == "reconnecting" then "ring" else "dot"
				end, function(glyph: string): Node
					if glyph == "ring" then
						return ui.div { shrink = 0, status.StatusIcon { kind = "connecting", size = 10 } }
					end
					return ui.div { shrink = 0, w = 5, h = 5, rounded = "$radius.full", bg = "$warning" }
				end),
			},
			ds.FadeText {
				function(): string
					local key = CONNECTION[connection() or ""]
					return if key then locale.s(key) else ""
				end,
				grow = 1,
				text_size = "$font.size.xs",
				color = "$text.tertiary",
			},
		}
	)
end

-- An engine too old for this interface: why the app can't work, and the way
-- back to Stable. The rail's Update entry has the rest.
local function foot_notes(): Node
	return ui.column {
		w_full = true,
		shrink = 0,
		require("@app/screens/shell/whats_new").Card(),
		connection_line(),
		boundary.screen(boundary.named("shell.boundary.screen.update_notice"), "@app/screens/engine/update", function(update): Node
			return update.Notice()
		end, { pass = true }),
	}
end

-- Renaming a session: which, and the name being typed.
local renaming = ui.state("shell_renaming", nil :: string?)
local rename_open = ui.state("shell_rename_open", false)
local renaming_row = ui.state("shell_renaming_row", nil :: string?)
local deleting = ui.state("shell_deleting_ids", {} :: { string })
local delete_open = ui.state("shell_delete_open", false)
local delete_of = ui.state("shell_delete_of", 1)
local delete_subagents = ui.state("shell_delete_subagents", 0)
local delete_sides = ui.state("shell_delete_sides", 0)
local sleep_custom = ui.state("shell_sleep_custom_ids", {} :: { string })
local sleep_custom_at = ui.state("shell_sleep_custom_at", nil :: number?)
local sleep_custom_open = ui.state("shell_sleep_custom_open", false)
local moving = ui.state("shell_moving", nil :: string?)
local move_targets = ui.state("shell_move_targets", {} :: { any })
local move_to = ui.state("shell_move_to", nil :: string?)
local move_open = ui.state("shell_move_open", false)
local new_title = ui.state("shell_rename_title", "")

local function chat(id: string): sessions.Chat?
	local now = sessions.now:peek()
	for _, c in now.chats do
		if c.id == id then
			return c
		end
	end
	for _, list in (now :: any).children or {} do
		for _, c in list do
			if c.id == id then
				return c :: any
			end
		end
	end
	return nil
end

local function is_side(id: string): boolean
	for _, c in sessions.now:peek().chats do
		if c.id == id then
			return false
		end
	end
	return chat(id) ~= nil
end

local function put(ids: { string }, where: string?)
	local p = plain(shared.places:peek())
	local function after(list: { string }, here: boolean): { string }
		local out: { string } = {}
		for _, id in list do
			if here or not table.find(ids, id) then
				table.insert(out, id)
			end
		end
		for _, id in if here then ids else {} do
			if not table.find(out, id) then
				table.insert(out, id)
			end
		end
		return out
	end
	local was_pinned = false
	for _, id in ids do
		was_pinned = was_pinned or table.find(p.pinned, id) ~= nil
	end
	p.pinned = after(p.pinned, where == "pinned")
	for _, s in p.sections do
		s.sessions = after(s.sessions, where == s.id)
		if where == s.id and was_pinned then
			s.pinned = true
		end
	end
	shared.places:set(p)
end
local function all_in(ids: { string }, list: { string }): boolean
	for _, id in ids do
		if not table.find(list, id) then
			return false
		end
	end
	return true
end

local M = {}

-- The view options, kept across launches (how it's grouped, sorted, …).
M.options = shared
M.device_look = device_look
local sidebar_view = ui.shared("sidebar.view", {} :: { [string]: any })
ui.effect(function()
	local v = shared.organize:get()
	if type(v) ~= "table" then
		shared.organize:set(ds_session_row.levels(v))
	end
end)
ui.effect(function()
	local details: { [string]: any } = {}
	for name, st in shared.details :: any do
		details[name] = (st :: any):get()
	end
	local v = {
		organize = ds_session_row.levels(shared.organize:get()),
		sort = shared.sort:get(),
		details = details,
	}
	if not same(v, sidebar_view:peek()) then
		sidebar_view:set(v)
	end
end)
M.order = ui.state("shell_sidebar_order", {} :: { string })
local held = ui.modifiers
local mac = string.find(ui.shortcut_text("cmd"), "⌘", 1, true) ~= nil
local primary = if mac then held.meta else held.control
local other = if mac then held.control else held.meta
local pressed = ui.state("shell_jump_hints_pressed", false)
ui.effect(function()
	local _ = { held.meta:get(), held.shift:get(), held.control:get(), held.alt:get() }
	if pressed:peek() then
		pressed:set(false)
	end
end)
function M.key_pressed(digit: boolean?)
	if primary:peek() and not digit and not pressed:peek() then
		pressed:set(true)
	end
end
M.jump_hints = ui.state("shell_jump_hints", false)
ui.effect(function()
	local alone = primary:get() and not (held.shift:get() or other:get() or held.alt:get())
	local show = alone
		and not pressed:get()
		and ui.window.active:get() ~= false
		and not view.palette:get()
	if not show then
		if M.jump_hints:peek() then
			M.jump_hints:set(false)
		end
		return
	end
	if not M.jump_hints:peek() then
		M.jump_hints:set(true)
	end
end)
export type Card = { id: string, x: number, y: number, w: number, h: number }
M.card = ui.state("shell_session_card", nil :: Card?)
fit.sidebar_width(function(): number
	return shared.width:get()
end)

function M.archive(id: string)
	if route.current:peek().session == id then
		route.new_chat()
	end
	sessions.archive(id)
end

-- The chat showing, when it is one of `ids`: it gives way to `main`, else to its lead.
local function leave(ids: { string }, main: string?): string?
	local open = route.current:peek().session
	if not open or not table.find(ids, open) then
		return nil
	end
	local lead = main or delegates.lead(open)
	if lead ~= open and not table.find(ids, lead) then
		route.open_session(lead)
	else
		route.new_chat()
	end
	return open
end
-- A group's finished chats put away; Undo brings them back.
function M.archive_done(ids: { string })
	if #ids == 0 then
		return
	end
	local back = leave(ids)
	sessions.archive_all(ids, function(n: number)
		ds.toast.show { title = locale.s("shell.sidebar.notice.archive_failed", { n = n }), tone = "danger" }
	end)
	ds.toast.show {
		title = locale.s("shell.sidebar.notice.archived", { n = #ids }),
		duration = 6000,
		action = { label = locale.s("shell.updates.undo"), run = "sidebar.unarchive", value = { ids = ids, back = back } },
	}
end
ds.toast.action("sidebar.unarchive", function(was: { ids: { string }, back: string? })
	for _, id in was.ids do
		sessions.unarchive(id)
	end
	if was.back then
		route.open_session(was.back)
	end
end)

local clear_open = ui.state("shell_clear_open", false)
local clearing = ui.state("shell_clearing", nil :: { group: string, n: number, left: number, main: boolean }?)
local function put_away(load: sessions.Load, main: string?, left: number?)
	if load.n == 0 then
		return
	end
	local back = leave(load.chats, main)
	sessions.put_away(load, true):after(function() end, function()
		ds.toast.show { title = locale.s("shell.sidebar.notice.archive_failed", { n = load.n }), tone = "danger" }
	end)
	ds.toast.show {
		title = if left and left > 0 then locale.s("shell.sidebar.clear.part", { n = load.n, left = left }) else locale.s("shell.sidebar.clear.done", { n = load.n }),
		duration = 9000,
		action = { label = locale.s("shell.updates.undo"), run = "sidebar.put_back", value = { load = load, back = back } },
	}
end
ds.toast.action("sidebar.put_back", function(was: { load: sessions.Load, back: string? })
	sessions.put_away(was.load, false):after(function() end, function()
		ds.toast.show { title = locale.s("shell.sidebar.clear.undo_failed"), tone = "danger" }
	end)
	if was.back then
		route.open_session(was.back)
	end
end)
function M.clears(group: string): (number, boolean)
	local out = sessions.clear_out { group = group }
	if not out then
		return 0, false
	end
	return out.all.n, out.main ~= nil
end
-- A group's chats put away but its main one, and the group with them; asked first while one still works.
function M.clear_group(group: string)
	local out = sessions.clear_out { group = group }
	if not out then
		return
	end
	local left = out.all.n - out.idle.n
	if left == 0 then
		put_away(out.all, out.main)
	else
		clearing:set({ group = group, n = out.all.n, left = left, main = out.main ~= nil })
		clear_open:set(true)
	end
end
function M.clear_settled(ids: { string })
	local out = sessions.clear_out { settled = ids }
	if out then
		put_away(out.idle)
	end
end
local function clear_dialog(): Node
	local function now(): { group: string, n: number, left: number, main: boolean }
		return clearing:get() or { group = "", n = 0, left = 0, main = false }
	end
	-- (Read again as it is answered: what works may have changed since.)
	local function go(all: boolean)
		clear_open:set(false)
		local out = sessions.clear_out { group = now().group }
		if not out then
			return
		end
		if not all then
			put_away(out.idle, out.main, out.all.n - out.idle.n)
			return
		end
		for _, id in out.stop do
			sessions.stop(id):after(function() end, function() end)
		end
		put_away(out.all, out.main)
	end
	-- (The keys start on what stops nothing.)
	local function first(el: Element)
		ui.after(0, function()
			el:focus()
		end)
	end
	return ds.Dialog {
		open = clear_open,
		title = function(): string
			return locale.s("shell.sidebar.clear.title", { n = now().left })
		end,
		body = function(): string
			return locale.s(if now().main then "shell.sidebar.clear.body_main" else "shell.sidebar.clear.body", { n = now().left })
		end,
		size = "sm",
		foot = ui.column {
			w_full = true,
			gap = "$space.2",
			ui.show(function(): boolean
				return now().n > now().left
			end, ds.Button {
				function(): string
					return locale.s("shell.sidebar.clear.keep", { n = now().n - now().left, left = now().left })
				end,
				w_full = true,
				on_mount = first,
				on_click = function()
					go(false)
				end,
			}),
			ds.Button {
				function(): string
					return locale.s("shell.sidebar.clear.stop", { n = now().n, left = now().left })
				end,
				tone = "danger",
				w_full = true,
				on_click = function()
					go(true)
				end,
			},
			ds.Button {
				ui.t("common.cancel") :: any,
				tone = "secondary",
				w_full = true,
				on_mount = function(el: Element)
					if now().n == now().left then
						first(el)
					end
				end,
				on_click = function()
					clear_open:set(false)
				end,
			},
		},
	}
end

local function copy(text: string?, what: string)
	if text then
		ui.clipboard.write(text)
		ds.toast.show { title = locale.s("shell.sidebar.copied", { what = what }), tone = "success" }
	end
end
local function encoded(v: string): string
	return (string.gsub(v, "[^%w%-_%.~]", function(c: string): string
		return string.format("%%%02X", string.byte(c))
	end))
end

local function can_place(what: string): boolean
	local now = sessions.now:peek()
	if now.state ~= "ready" then
		ds.toast.show { title = locale.s("shell.sidebar.notice.not_connected"), tone = "danger" }
		return false
	end
	if auth.signed_in:peek() and not now.places_ready then
		local key = if what == "pinned" then "shell.sidebar.notice.pins_syncing" else "shell.sidebar.notice.syncing"
		ds.toast.show { title = locale.s(key), tone = "danger" }
		return false
	end
	if what == "pinned" and #shared.places:peek().pinned >= 200 then
		ds.toast.show { title = locale.s("shell.sidebar.notice.pin_cap"), tone = "danger" }
		return false
	end
	return true
end
-- The chat a group the engine made ("opened:<chat>") is of: the rest there stand under it, no group of yours.
local function under(section: string): string?
	return string.match(section, "^opened:(.+)$")
end
-- Whether `id` is pinned with section `s`: not one under its lead there.
local function pins_with(s: any, id: string): boolean
	return table.find(s.sessions, id) ~= nil and (under(s.id) or id) == id
end
local function pin_all(ids: { string }, on: boolean)
	local p = plain(shared.places:peek())
	local loose: { string } = {}
	for _, id in ids do
		local held = false
		for _, s in p.sections do
			if pins_with(s, id) then
				held = true
				s.pinned = on
			end
		end
		if not held then
			table.insert(loose, id)
		end
	end
	shared.places:set(p)
	put(loose, if on then "pinned" else nil)
end
local function pinned_in(p: sessions.Places, id: string): boolean
	if table.find(p.pinned, id) then
		return true
	end
	for _, s in p.sections do
		if s.pinned and pins_with(s, id) then
			return true
		end
	end
	return false
end
M.pin = function(id: string)
	local pinned = pinned_in(shared.places:peek(), id)
	if not can_place(if pinned then "section" else "pinned") then
		return
	end
	pin_all({ id }, not pinned)
end
local function is_settled(c: any): boolean
	local now = sessions.now:peek() :: any
	local days = if now.settle_after_days and now.settle_after_days > 0 then now.settle_after_days else 3
	return settled_at(c, c.status, days, os.time()) ~= nil
end
M.is_settled = is_settled
local warmed: string? = nil
ui.effect(function()
	local c = route.chat:get() :: any
	local id = if c.name == "session" then c.session else nil
	if id ~= warmed then
		warmed = id
		if id then
			-- (Not in the load's own turn: a reload brings the scripts back first, the host's or a fixture's actions after.)
			ui.after(0, function()
				sessions.warm(id)
			end)
		end
	end
end)
function M.settle(ids: { string }, settled: boolean)
	if #ids == 0 then
		return
	end
	local told = false
	for _, id in ids do
		sessions.settle(id, settled):after(function() end, function()
			if not told then
				told = true
				ds.toast.show { title = locale.s("shell.sidebar.notice.syncing"), tone = "danger" }
			end
		end)
		local c = chat(id)
		if settled and c and c.status == "done" then
			sessions.seen(id)
		end
	end
	if settled then
		ds.toast.show {
			title = locale.s("shell.sidebar.notice.marked_done", { n = #ids }),
			duration = 6000,
			action = { label = locale.s("shell.updates.undo"), run = "sidebar.unsettle", value = { ids = ids } },
		}
	end
end
ds.toast.action("sidebar.unsettle", function(was: { ids: { string } })
	M.settle(was.ids, false)
end)

local function sections_menu(ids: { string }): { any }
	local into: { any } = { { heading = locale.s("shell.sidebar.menu.sections") } }
	for _, s in shared.places:peek().sections do
		local lead = under(s.id)
		if lead and chat(lead) then
			continue
		end
		local here = all_in(ids, s.sessions)
		table.insert(into, {
			label = s.name,
			icon = "folder",
			checked = function(): boolean
				return here
			end,
			on_select = function()
				if can_place("section") then
					put(ids, if here then nil else s.id)
				end
			end,
		})
	end
	table.insert(into, { separator = true })
	table.insert(into, {
		label = locale.s("shell.sidebar.menu.new_section"),
		icon = "plus",
		on_select = function()
			if not can_place("section") then
				return
			end
			local sid = `section-{os.time()}-{math.random(1, 1e6)}`
			local now = plain(shared.places:peek())
			table.insert(now.sections, { id = sid, name = locale.s("shell.sidebar.menu.new_section"), sessions = {} })
			shared.places:set(now)
			put(ids, sid)
		end,
	})
	return into
end
local function copies_menu(c: sessions.Chat): { any }
	local copies: { any } = {
		{
			label = locale.s("shell.sidebar.menu.path"),
			icon = "folder",
			disabled = if c.cwd then nil else locale.s("shell.sidebar.menu.no_folder"),
			on_select = function()
				copy(c.cwd, locale.s("shell.sidebar.menu.path"))
			end,
		},
	}
	table.insert(copies, {
		label = locale.s("shell.sidebar.menu.zeron_link"),
		icon = "arrow-up-right",
		on_select = function()
			sessions.link(c.id):after(function(link: any)
				copy(if type(link) == "string" then link else nil, locale.s("shell.sidebar.menu.zeron_link"))
			end, function()
				ds.toast.show { title = locale.s("shell.sidebar.menu.link_not_ready"), tone = "danger" }
			end)
		end,
	})
	if c.harness == "codex" and c.harness_session then
		table.insert(copies, {
			label = locale.s("shell.sidebar.menu.codex_link"),
			icon = "arrow-up-right",
			on_select = function()
				copy(`codex://threads/{encoded(c.harness_session :: string)}`, locale.s("shell.sidebar.menu.codex_link"))
			end,
		})
	end
	if c.harness_session then
		table.insert(copies, {
			label = locale.s("shell.sidebar.menu.harness_session_id"),
			icon = "document",
			on_select = function()
				copy(c.harness_session, locale.s("shell.sidebar.menu.harness_session_id"))
			end,
		})
	end
	table.insert(copies, {
		label = locale.s("shell.sidebar.menu.session_id"),
		icon = "document",
		on_select = function()
			copy(c.id, locale.s("shell.sidebar.menu.session_id"))
		end,
	})
	return copies
end
local function sleep_entry(chats: { sessions.Chat }): any
	local ids: { string } = {}
	local awake = false
	for _, c in chats do
		table.insert(ids, c.id)
		awake = awake or not c.sleep_until
	end
	if not awake then
		return {
			label = locale.s("shell.activity.wake"),
			icon = "sun",
			on_select = function()
				for _, id in ids do
					activity.wake(id)
				end
			end,
		}
	end
	local times: { any } = {}
	for _, p in activity.presets() do
		table.insert(times, {
			label = locale.s("shell.activity.sleep.choice", { name = p.label, when = p.detail }),
			on_select = function()
				for _, id in ids do
					activity.sleep(id, p.until_at)
				end
			end,
		})
	end
	table.insert(times, { separator = true })
	table.insert(times, {
		label = locale.s("shell.activity.sleep.custom"),
		on_select = function()
			local d = os.date("*t") :: any
			sleep_custom:set(ids)
			sleep_custom_at:set(activity.local_time({ year = d.year, month = d.month, day = d.day + 1, hour = 9, min = 0, sec = 0 }))
			sleep_custom_open:set(true)
		end,
	})
	return { label = locale.s("shell.activity.sleep.title"), icon = "moon", submenu = times }
end
local function stop_waiting_entry(chats: { sessions.Chat }): any
	local waiting: { string } = {}
	for _, c in chats do
		if c.status == "waiting" then
			for _, w in c.waiting or {} do
				if w.kind == "process" then
					table.insert(waiting, c.id)
					break
				end
			end
		end
	end
	if #waiting == 0 then
		return false
	end
	return {
		label = locale.s("shell.activity.stop_waiting"),
		icon = "close-circle",
		on_select = function()
			for _, id in waiting do
				sessions.stop_waiting(id):after(function() end, function()
					ds.toast.show { title = locale.s("shell.activity.stop_waiting_failed"), tone = "danger" }
				end)
			end
		end,
	}
end
local function stop_delegated_entry(chats: { sessions.Chat }): any
	local waiting: { string } = {}
	for _, c in chats do
		if c.status == "waiting" then
			for _, w in c.waiting or {} do
				if w.kind == "chat" then
					table.insert(waiting, c.id)
					break
				end
			end
		end
	end
	if #waiting == 0 then
		return false
	end
	return {
		label = locale.s("shell.activity.stop_delegated"),
		icon = "stop",
		on_select = function()
			for _, id in waiting do
				sessions.stop_delegated(id):after(function() end, function()
					ds.toast.show { title = locale.s("shell.activity.stop_delegated_failed"), tone = "danger" }
				end)
			end
		end,
	}
end
local function ask_delete(ids: { string })
	local subagents, sides, left = 0, 0, #ids
	local function heard(with: any)
		subagents += tonumber(with and with.subagents) or 0
		sides += tonumber(with and with.sides) or 0
		left -= 1
		if left == 0 then
			delete_subagents:set(subagents)
			delete_sides:set(sides)
			deleting:set(ids)
			delete_of:set(#ids)
			delete_open:set(true)
		end
	end
	for _, id in ids do
		sessions.deleted_with(id):after(heard, function()
			heard(nil)
		end)
	end
end

local function device_online(id: string): boolean
	for _, d in sessions.now:peek().devices do
		if d.id == id then
			return d.online == true
		end
	end
	return false
end
local function ask_move(id: string)
	sessions.move_targets(id):after(function(found: any)
		local targets: { any } = if type(found) == "table" then found else {}
		local first: string? = nil
		for _, t in targets do
			if not first and t.ready and device_online(t.device) then
				first = t.device
			end
		end
		moving:set(id)
		move_targets:set(targets)
		move_to:set(first)
		move_open:set(true)
	end, function(err: any)
		ds.toast.show { title = locale.s("shell.sidebar.move.couldnt_ask"), body = if type(err) == "string" and err ~= "" then err else nil, tone = "danger" }
	end)
end

local function bring_back(id: string)
	local c = chat(id)
	local sent = sessions.sent:peek()[id]
	sessions.fetch_work(id):after(function(got: any)
		local back = if type(got) == "table" then got else {}
		if back.unchanged or not back.branch then
			ds.toast.show { title = locale.s("shell.sidebar.work_back.unchanged", { device = if sent and sent.device then sent.device else "" }) }
			return
		end
		local name = ""
		local in_project = if c then c.project else nil
		for _, p in sessions.projects:peek() do
			if in_project and p.id == in_project then
				name = p.name
				for _, q in sessions.projects:peek() do
					if q.device == sessions.here:peek() and q.repository ~= nil and q.repository == p.repository then
						name = q.name
					end
				end
			end
		end
		local next = table.clone(sessions.sent:peek())
		next[id] = { key = id, device = if sent then sent.device else nil, back = back.branch }
		sessions.sent:set(next)
		ds.toast.show { title = locale.s("shell.sidebar.work_back.done", { branch = back.branch, project = name }), tone = "success" }
	end, function(err: any)
		local why = if type(err) == "table" then err.message elseif err ~= nil then tostring(err) else nil
		if why == "offline" then
			why = locale.s("chat.composer.engine_not_connected")
		end
		ds.toast.show { title = locale.s("shell.sidebar.work_back.failed"), body = if type(why) == "string" and why ~= "" then why else nil, tone = "danger" }
	end)
end

-- A session's menu, as the gallery's (Zeron's sidebar chat menu): rename,
-- pin, copy, move into one of your sections, archive (kept: Settings →
-- Archived lists it), delete (for good, asked once more); then plugins'
-- items, under their names (screens/plugins/menus: the app's registry of
-- them, read as the menu opens).
-- Of several (`wanted`, picked out together), without what is one session's
-- own: rename, copy, plugins' items, and the keys, which act on the one open.
local function menu_of(wanted: { string }): { any }?
	local ids: { string } = {}
	local chats: { sessions.Chat } = {}
	for _, id in wanted do
		local c = chat(id)
		if c then
			table.insert(ids, id)
			table.insert(chats, c)
		end
	end
	if #ids == 0 then
		return nil
	end
	local one = if #ids == 1 then chats[1] else nil
	local side = one ~= nil and is_side(one.id)
	local own_group = `opened:{ids[1]}`
	local under_it = if one then M.clears(own_group) else 0
	local pinned = true
	for _, id in ids do
		pinned = pinned and pinned_in(shared.places:peek(), id)
	end
	local all_down = true
	for _, c in chats do
		all_down = all_down and if shared.inbox:peek() then is_settled(c) else put_down(c)
	end
	local all: { any } = {
		one ~= nil and {
			label = locale.s("common.rename"),
			icon = "pen",
			on_select = function()
				M.rename(ids[1])
			end,
		},
		not side and {
			label = locale.s(if pinned then "shell.sidebar.menu.unpin" else "shell.sidebar.menu.pin"),
			icon = "pin",
			shortcut = if one then "cmd+shift+p" else nil,
			on_select = function()
				if can_place(if pinned then "section" else "pinned") then
					pin_all(ids, not pinned)
				end
			end,
		},
		{
			-- (No key: ⌘⌫ is a text field's, deleting to the line's start.)
			label = locale.s("common.archive"),
			icon = "archive-minimalistic",
			on_select = function()
				for _, id in ids do
					M.archive(id)
				end
			end,
		},
		under_it > 0 and {
			label = locale.s("ds.sidebar.archive_rest"),
			icon = "archive-minimalistic",
			shortcut = tostring(under_it),
			on_select = function()
				M.clear_group(own_group)
			end,
		},
		not side and {
			label = locale.s(if all_down then "shell.sidebar.menu.unsettle" else "shell.sidebar.menu.settle"),
			icon = if all_down then "lucide-undo-2" else "lucide-circle-check",
			on_select = function()
				M.settle(ids, not all_down)
			end,
		},
		one ~= nil and {
			label = locale.s("common.copy"),
			icon = "copy",
			submenu = copies_menu(one),
		},
		not side and not activity.on:peek() and {
			label = locale.s("shell.sidebar.menu.move_to"),
			icon = "folder-with-files",
			submenu = sections_menu(ids),
		},
		one ~= nil and not side and #sessions.now:peek().devices > 1 and {
			label = locale.s("shell.sidebar.menu.continue_on_device"),
			icon = "monitor",
			on_select = function()
				ask_move(ids[1])
			end,
		},
		one ~= nil and sessions.sent:peek()[one.id] ~= nil and {
			label = locale.s("shell.sidebar.menu.bring_back"),
			icon = "git-branch",
			on_select = function()
				bring_back(ids[1])
			end,
		},
		not side and activity.on:peek() and sleep_entry(chats),
		stop_waiting_entry(chats),
		stop_delegated_entry(chats),
		{ separator = true },
		{
			label = locale.s("shell.sidebar.menu.delete"),
			icon = "trash-bin-minimalistic",
			danger = true,
			on_select = function()
				ask_delete(ids)
			end,
		},
	}
	local entries: { any } = {}
	for _, e in all do
		if e then
			table.insert(entries, e)
		end
	end
	local menus: { extend: ((entries: { any }, kind: string, context: { [string]: any }) -> { any })? }? =
		boundary.load("@app/screens/plugins/menus")
	local extend = menus and menus.extend
	if extend and one then
		return extend(entries, "session", { id = one.id })
	end
	return entries
end
local function menu(id: string): { any }?
	return menu_of({ id })
end

M.session_menu = menu

local project_acting = ui.state("shell_project_acting", nil :: string?)
local project_remove_open = ui.state("shell_project_remove_open", false)
local project_remove_chosen = ui.state("shell_project_remove_chosen", {} :: { [string]: boolean })
local function project_of(id: string?): sessions.Project?
	for _, p in sessions.projects:get() do
		if p.id == id then
			return p
		end
	end
	return nil
end
local function project_menu(id: string): { any }?
	local p = project_of(id)
	if not p then
		return nil
	end
	return {
		{
			label = locale.s("shell.sidebar.menu.edit_project"),
			icon = "pen",
			on_select = function()
				M.edit_project(id)
			end,
		},
		{
			label = locale.s("shell.sidebar.menu.remove"),
			icon = "trash-bin-minimalistic",
			danger = true,
			on_select = function()
				local now = sessions.now:peek()
				local chosen: { [string]: boolean } = {}
				for _, q in checkouts_of(p, now.projects) do
					if q.device == now.here then
						chosen[q.id] = true
					end
				end
				project_remove_chosen:set(chosen)
				project_acting:set(id)
				project_remove_open:set(true)
			end,
		},
	}
end
project_menu_of = project_menu
local function project_dialogs(): Node
	local function acting_checkouts(): { any }
		local p = project_of(project_acting:get())
		return if p then checkouts_of(p, sessions.projects:get()) else {}
	end
	local function device_of(q: any): string
		for _, d in sessions.now:peek().devices do
			if d.id == q.device then
				return d.name
			end
		end
		return locale.s("shell.sidebar.project.its_device")
	end
	local function chats_in(id: string): number
		local n = 0
		for _, c in sessions.now:peek().chats do
			if c.project == id then
				n += 1
			end
		end
		return n
	end
	local function removing(): string
		local id = project_acting:get()
		local p = project_of(id)
		local name = if p then p.name else locale.s("shell.sidebar.project.this_project")
		local n = 0
		for _, c in sessions.now:get().chats do
			if c.project == id then
				n += 1
			end
		end
		local device = locale.s("shell.sidebar.project.its_device")
		for _, d in sessions.devices:get() do
			if p and d.id == p.device then
				device = d.name
			end
		end
		return locale.s("shell.sidebar.project.removing", { name = name, n = n, device = device })
	end
	return ui.column {
		ui.presence(function(): string?
			return if project_editor_used:get() then "editor" else nil
		end, function(): Node
			return project_editor().Dialog()
		end),
		ds.Dialog {
			open = project_remove_open,
			title = ui.t("shell.sidebar.project.remove_title") :: any,
			tone = "danger",
			size = "sm",
			confirm = {
				label = ui.t("common.remove") :: any,
				on_click = function()
					local id = project_acting:peek()
					project_acting:set(nil)
					if not id then
						return
					end
					local going: { string } = { id }
					local list = acting_checkouts()
					if #list > 1 then
						going = {}
						for _, q in list do
							if project_remove_chosen:peek()[q.id] then
								table.insert(going, q.id)
							end
						end
					end
					for _, gone in going do
						local shown = route.session:peek()
						if route.chat:peek().project == gone or (shown and shown.project == gone) then
							route.new_chat()
						end
						project_calls.delete(gone):after(function() end, function(err: any)
							ds.toast.show { title = locale.s("shell.sidebar.project.couldnt_remove"), body = if type(err) == "string" then err else nil, tone = "danger" }
						end)
					end
				end,
			},
			ui.presence(function(): string
				return if #acting_checkouts() > 1 then "several" else "one"
			end, function(kind: string): Node
				if kind == "one" then
					return ui.text { removing, w_full = true, wrap = true, text_size = "$font.size.md", line_height = 20, color = "$text.secondary" }
				end
				return ui.column {
					w_full = true,
					gap = "$space.3",
					ui.text {
						function(): string
							local p = project_of(project_acting:get())
							return locale.s("shell.sidebar.project.removing_where", { name = if p then p.name else "" })
						end,
						w_full = true,
						wrap = true,
						text_size = "$font.size.md",
						line_height = 20,
						color = "$text.secondary",
					},
					ui.each(ui.computed(acting_checkouts), function(q: any): Node
						return ds.Checkbox {
							label = device_of(q),
							description = locale.s("shell.sidebar.project.checkout", { n = chats_in(q.id), path = q.path }),
							value = function(): boolean
								return project_remove_chosen:get()[q.id] == true
							end,
							on_change = function(on: boolean)
								local next = table.clone(project_remove_chosen:peek())
								next[q.id] = if on then true else nil
								project_remove_chosen:set(next)
							end,
						}
					end, {
						key = function(q: any): string
							return q.id
						end,
					}),
				}
			end, { w_full = true }),
		},
	}
end

local function title_of(c: sessions.Chat?): string
	return if c and c.title ~= "" then (string.gsub(c.title, "%s+", " ")) else locale.s("shell.sidebar.session.new_session")
end
local function delete_dialog(): Node
	local function says(): string
		local first, of = deleting:get()[1], delete_of:get()
		local c = if first then chat(first) else nil
		local cloud = false
		for _, d in sessions.now:get().devices do
			if c and d.id == c.device and (d :: any).cloud then
				cloud = true
			end
		end
		local will = if of == 1
			then locale.s(if cloud then "shell.sidebar.session.will_delete_cloud" else "shell.sidebar.session.will_delete", { title = title_of(c) })
			else locale.s("shell.sidebar.session.will_delete_some", { n = of })
		local subagents, sides = delete_subagents:get(), delete_sides:get()
		local also = if subagents > 0 and sides > 0
			then locale.s("shell.sidebar.session.also_deletes_both", { of = of, subagents = subagents, sides = sides })
			elseif subagents > 0 then locale.s("shell.sidebar.session.also_deletes_subagents", { of = of, n = subagents })
			elseif sides > 0 then locale.s("shell.sidebar.session.also_deletes_side", { of = of, n = sides })
			else nil
		if not also then
			return will
		end
		return locale.s("shell.sidebar.session.will_delete_with", { will = will, also = also })
	end
	return ds.Dialog {
		open = delete_open,
		title = function(): string
			local of = delete_of:get()
			return if of == 1 then locale.s("shell.sidebar.session.delete_title") else locale.s("shell.sidebar.session.delete_title_some", { n = of })
		end,
		tone = "danger",
		size = "sm",
		confirm = {
			label = ui.t("common.delete") :: any,
			on_click = function()
				local ids = deleting:peek()
				deleting:set({})
				for _, id in ids do
					local title = title_of(chat(id))
					if route.current:peek().session == id then
						route.new_chat()
					end
					sessions.delete(id):after(function() end, function(err: any)
						ds.toast.show {
							title = locale.s("shell.sidebar.session.couldnt_delete", { title = title }),
							body = if type(err) == "string" and err ~= "" then err else nil,
							tone = "warning",
						}
					end)
				end
			end,
		},
		ui.text { says, w_full = true, wrap = true, text_size = "$font.size.md", line_height = 20, color = "$text.secondary" },
	}
end

local function sleep_dialog(): Node
	return ds.Dialog {
		open = sleep_custom_open,
		title = ui.t("shell.activity.sleep.custom_title") :: any,
		body = function(): string
			local at = sleep_custom_at:get()
			if not at then
				return ""
			end
			return locale.s("shell.activity.sleep.until_when", {
				day = locale.weekday(at),
				date = locale.month_day(at),
				time = locale.clock(at),
			})
		end,
		size = "sm",
		confirm = {
			label = ui.t("shell.activity.sleep.title") :: any,
			on_click = function()
				local ids, at = sleep_custom:peek(), sleep_custom_at:peek()
				sleep_custom:set({})
				sleep_custom_open:set(false)
				if at and at > os.time() then
					for _, id in ids do
						activity.sleep(id, at)
					end
				end
			end,
		},
		build = function(): Node
			return ds.DatePicker {
				id = "sleep-custom",
				value = sleep_custom_at,
				min = function(): number
					return os.time() + 60
				end,
				label = ui.t("shell.activity.sleep.custom_title") :: any,
			}
		end,
	}
end

local function move_dialog(): Node
	local function target(): any
		local to = move_to:get()
		for _, t in move_targets:get() do
			if t.device == to then
				return t
			end
		end
		return nil
	end
	return ds.Dialog {
		open = move_open,
		title = ui.t("shell.sidebar.move.title") :: any,
		body = ui.t("shell.sidebar.move.body") :: any,
		size = "sm",
		confirm = {
			label = function(): string
				local t = target()
				return if t then locale.s("shell.sidebar.move.confirm_to", { device = t.name }) else locale.s("shell.sidebar.move.confirm")
			end,
			disabled = function(): boolean
				return target() == nil
			end,
			on_click = function()
				local id, t = moving:peek(), target()
				moving:set(nil)
				if not id or not t then
					return
				end
				ds.toast.show { title = locale.s("shell.sidebar.move.moving", { device = t.name }) }
				sessions.move(id, t.device):after(function(made: any)
					if type(made) == "string" and made ~= "" then
						route.open_session(made)
					end
				end, function(err: any)
					ds.toast.show {
						title = locale.s("shell.sidebar.move.couldnt", { device = t.name }),
						body = if type(err) == "string" and err ~= "" then err else nil,
						tone = "danger",
					}
				end)
			end,
		},
		build = function(): Node
			local options: { any } = {}
			for _, t in move_targets:peek() do
				local online = device_online(t.device)
				table.insert(options, {
					value = t.device,
					label = t.name,
					description = if not t.ready then t.reason elseif not online then locale.s("shell.sidebar.move.offline") else nil,
					disabled = not t.ready or not online,
				})
			end
			if #options == 0 then
				return ui.text { locale.s("shell.sidebar.move.none"), w_full = true, wrap = true, text_size = "$font.size.md", line_height = 20, color = "$text.secondary" }
			end
			return ds.RadioGroup { value = move_to, options = options, label = ui.t("shell.sidebar.move.pick") :: any }
		end,
	}
end

local function rename_dialog(): Node
	local function done()
		local id = renaming:peek()
		local title = string.match(new_title:peek(), "^%s*(.-)%s*$") or ""
		renaming:set(nil)
		rename_open:set(false)
		if id and title ~= "" then
			sessions.rename(id, string.sub(title, 1, 200))
		end
	end
	return ds.Dialog {
		open = rename_open,
		title = ui.t("shell.sidebar.session.rename_title") :: any,
		size = "sm",
		confirm = { label = ui.t("common.rename") :: any, on_click = done },
		ds.TextField { value = new_title, label = ui.t("shell.sidebar.session.name"), placeholder = function(): string
			return locale.s("shell.sidebar.session.name_placeholder")
		end, select_on_focus = true, w_full = true },
	}
end

-- The group each unsent chat was asked for in, by its draft's key: it goes there as it starts.
local draft_groups: { [string]: string? } = {}
M.Sidebar = ui.component(function(props: Props): Node
	if not props.island then
		M.card:set(nil)
	end
	local card = not props.island and props.card ~= false
	local head = if props.island
		then nil
		else project_filter()
	local bar = ds.Sidebar {
		inbox = shared.inbox,
		active_first = shared.active_first,
		on_pin = M.pin,
		on_settle = M.settle,
		on_rename_lost = function(id: string)
			local c = chat(id)
			if c then
				new_title:set(c.title)
				renaming:set(id)
				rename_open:set(true)
			end
		end,
		on_archive = M.archive_done,
		clears = M.clears,
		on_clear = M.clear_group,
		on_clear_settled = M.clear_settled,
		on_threads = function(id: string)
			route.open_session(id)
			-- (The chat brings its own panel, open or shut, as it shows: this after it.)
			ui.after(0, function()
				local panel: any = boundary.load("@app/screens/panel")
				if panel then
					panel.open_threads(id)
				end
			end)
		end,
		on_group_read = function(ids: { string })
			for _, id in ids do
				sessions.seen(id)
			end
		end,
		unseen = function(): boolean
			for _, c in sessions.now:get().chats do
				if c.status == "done" then
					return true
				end
			end
			return false
		end,
		on_mark_read = function()
			for _, c in sessions.now:peek().chats do
				if c.status == "done" then
					sessions.seen(c.id)
				end
			end
		end,
		drafts = M.drafts,
		on_draft = route.open_draft,
		on_discard_draft = M.discard_draft,
		title = function(): string
			local only = only_project()
			for _, p in sessions.now:get().projects do
				if p.id == only then
					return p.name
				end
			end
			return locale.s("ds.sidebar.chats")
		end,
		head = head,
		can_place = can_place,
		dim = if props.island then nil else function(): string?
			local c = route.chat:get()
			if c.name ~= "home" then
				return nil
			end
			return if c.project ~= "none" and route.project:get() then "loose" else "project"
		end,
		organize = shared.organize :: any,
		organize_order = shared.organize_order,
		sort = shared.sort :: any,
		details = shared.details,
		places = shared.places :: any,
		width = shared.width,
		default_width = fit.SIDEBAR_DEFAULT,
		shown = if card then view.sidebar_shown else nil,
		before = if card then 5 else nil,
		on_reset = function()
			view.seam_reset:set(view.seam_reset:peek() + 1)
		end,
		on_fold = if props.island
			then nil
			else function(folded: boolean)
				if view.collapsed:peek() ~= folded then
					fit.toggle_sidebar()
				end
			end,
		collapsed = props.collapsed,
		limit = props.limit,
		direct = props.direct,
		loading = function(): boolean
			return sessions.state:get() ~= "ready"
		end,
		island = props.island,
		selected = shared.selected,
		projects = projects,
		here = function(): string?
			local _, here = devices()
			return here
		end :: any,
		device_look = device_look,
		top = props.top,
		card = card,
		card_x = rail.W + 5,
		options_x = if props.island then nil else top_bar.options_x,
		options_open = if props.island then nil else top_bar.options_open,
		card_bg = function(): string
			local frame: any = boundary.load("@app/screens/shell/frame")
			return if frame and frame.framed:get() then "#00000000" else "$zeron.inset.bg"
		end,
		no_new_row = not props.island,
		-- (A device's "+", inside a project's group: on that device too.)
		on_new = function(project: string?, device: string?, group: string?)
			route.new_chat(if device then project else checkout_here(project), if device then device_named(device, project) else nil)
			draft_groups[route.draft:peek()] = group
		end,
		archived = shelf,
		known = function(): { ds.SidebarProject }
			return groups:get().list
		end :: any,
		activity = activity.on,
		on_unarchive = function(id: string)
			sessions.unarchive(id)
		end,
		pages = rail.sidebar_pages,
		on_page = function(page: any)
			route.plugin_page(page.plugin, page.id)
		end,
		menu = menu,
		marked = if props.island then nil else shared.marked,
		menu_many = menu_of,
		project_menu = project_menu,
		narrowed = function(): boolean
			return narrow:get() ~= nil
		end,
		notice = if props.island then nil else filter_notice(),
		tip = if props.island then nil else foot_notes(),
		offset = if props.island then nil else shared.offset,
		folded = if props.island then nil else shared.folded,
		expanded = if props.island then nil else shared.expanded,
		order =if props.island then nil else M.order,
		jump_hints = if props.island
			then nil
			else function(): boolean
				return M.jump_hints:get()
			end,
		renaming_session = if props.island then nil else renaming_row,
		on_card = if props.island
			then nil
			else function(c: Card?)
				M.card:set(c)
			end,
		on_rename = function(id: string, title: string)
			sessions.rename(id, string.sub(title, 1, 200))
		end,
	}
	if props.island then
		return bar
	end
	local holder: { [any]: any } = {
		id = "shell-sidebar",
		hook = "shell.sidebar",
		h_full = true,
		shrink = 0,
		relative = true,
		require("@app/screens/shell/whats_new").Floating(),
		-- (The window's gap before its card: there as long as the card is,
		-- going only with its last 5 points, so the card's left edge stands
		-- still as it folds and comes back. It once closed on the sidebar's
		-- clock, the whole card sliding 5 points.)
		pl = if card
			then function(): number
				local shown = view.sidebar_shown:get()
				return ui.raw(math.min(5, shown), "the window's gap before its card")
			end
			else nil,
	}
	if card then
		table.insert(holder, ui.div {
			absolute = true,
			left = 0,
			top = 0,
			w = ui.raw(5, "the window's gap"),
			h = function(): number
				return ui.raw(42, "the top bar")
			end,
			window_drag = true,
		})
	end
	-- (Kept under the Bots panel, unseen: the column's width and its fold are the list's.)
	table.insert(holder, ui.div {
		h_full = true,
		opacity = function(): number
			return if bots.mode:get() then 0 else 1
		end,
		pointer_events = function(): string
			return if bots.mode:get() then "none" else "auto"
		end,
		bar,
	})
	table.insert(holder, ui.show(function(): boolean
		return bots.mode:get()
	end, ui.div {
		id = "shell-bots-panel",
		absolute = true,
		left = function(): number
			return if card then math.min(5, view.sidebar_shown:get()) else 0
		end,
		right = 0,
		top = props.top or 0,
		bottom = 5,
		overflow = "hidden",
		rounded = "$zeron.inset.radius",
		bots_panel.Panel {},
	}))
	table.insert(holder, rename_dialog())
	table.insert(holder, delete_dialog())
	table.insert(holder, clear_dialog())
	table.insert(holder, sleep_dialog())
	table.insert(holder, move_dialog())
	table.insert(holder, project_dialogs())
	return ui.div(holder)
end)

function M.edit_project(id: string, start: { [string]: any }?, also: { string }?)
	project_editor().open(id, start, also)
	project_editor_used:set(true)
end

-- Opens the list of the chats under `lead`.
function M.unfold(lead: string)
	shared.expanded:set_key(`kids:{lead}`, true)
end

function M.rename(id: string)
	local just = only_project()
	local listed = false
	for _, c in sessions.now:peek().chats do
		if c.id == id then
			listed = true
			if just and not in_filter(c.project, just) then
				ds.toast.show { title = locale.s("shell.sidebar.notice.clear_filter"), tone = "danger" }
				return
			end
		end
	end
	if listed then
		if view.collapsed:peek() then
			fit.toggle_sidebar()
		end
		renaming_row:set(id)
		return
	end
	local c = chat(id)
	if c then
		new_title:set(c.title)
		renaming:set(id)
		rename_open:set(true)
	end
end
local function draft_key(): any
	return require("@app/screens/chat/shared")
end
local draft_frozen = ui.state("shell_sidebar_draft_frozen", nil :: string?)
-- (A draft not shown keeps where it was left for: the route says only the shown one's.)
local draft_left = ui.state("shell_sidebar_draft_left", {} :: { [string]: { target: string, project: string? } })
local function draft_project(): string?
	local c = route.chat:get()
	local p: any = if c.name ~= "home" or c.project ~= "none" then route.project:get() else nil
	return if p then p.id else nil
end
local function draft_target(): string
	local c = route.chat:get()
	local p = if c.name ~= "home" or c.project ~= "none" then route.project:get() else nil
	local folder = if p then p.name else "~"
	local _, here = devices()
	return if here then `{folder} @ {here}` else folder
end
M.drafts = function(): { any }
	local at_home = route.chat:get().name == "home"
	local active = route.draft:get()
	local just = only_project()
	local left = draft_left:get()
	local keys = draft_key().new_drafts()
	if at_home and not table.find(keys, active) then
		table.insert(keys, active)
		table.sort(keys, draft_key().new_before)
	end
	local out: { any } = {}
	for _, key in keys do
		local open = at_home and key == active
		local prompt = if open then draft_frozen:get() else draft_key().draft_of(key).text
		local was = if open then nil else left[key]
		local project = if was then was.project else draft_project()
		local filtered = just ~= nil and not (project and in_filter(project, just))
		if prompt ~= nil and not filtered then
			table.insert(out, {
				id = key,
				target = if was then was.target else draft_target(),
				prompt = (string.gsub(prompt, "%s+", " ")),
				open = open,
			})
		end
	end
	return out
end
do
	local was_home = route.chat:peek().name == "home"
	local was_key = route.draft:peek()
	local was: { target: string, project: string? }? = nil
	ui.effect(function()
		local at_home = route.chat:get().name == "home"
		local key = route.draft:get()
		local now = if at_home then { target = draft_target(), project = draft_project() } else nil
		if at_home == was_home and key == was_key then
			was = now
			return
		end
		if was_home and was then
			local all = table.clone(draft_left:peek())
			all[was_key] = was
			draft_left:set(all)
			local group, now_open = draft_groups[was_key], route.chat:peek().session
			if group and now_open and route.started == now_open then
				draft_groups[was_key] = nil
				put({ now_open }, group)
			elseif group and not draft_key().has_words(was_key) then
				draft_groups[was_key] = nil
			end
		end
		was_home, was_key, was = at_home, key, now
		if at_home then
			local d = draft_key().draft_peek(key)
			draft_frozen:set(if d.text ~= "" or #d.cargo > 0 then d.text else nil)
		else
			draft_frozen:set(nil)
		end
	end)
end
function M.discard_draft(key: string)
	draft_key().discard_draft_of(key)
	if route.draft:peek() == key then
		draft_frozen:set(nil)
	end
end

-- What a walk with the keys holds on (screens/shell/init `step`): the order, less a split pair's moves.
function M.walk_key(): string
	local parts: { string } = {}
	for _, c in sessions.now:peek().chats do
		table.insert(parts, `{c.id}:{c.updated or ""}`)
	end
	local p = shared.places:peek()
	table.insert(parts, table.concat(p.pinned, ","))
	for _, sec in p.sections do
		table.insert(parts, `{sec.id}{if sec.pinned then "^" else ""}={table.concat(sec.sessions, ",")}`)
	end
	for key in shared.folded:peek() do
		table.insert(parts, key)
	end
	table.sort(parts)
	table.insert(parts, `{shared.sort:peek()}|{table.concat(ds_session_row.levels(shared.organize:peek()), ">")}|{tostring(shared.inbox:peek())}|{tostring(shared.project:peek())}`)
	return table.concat(parts, ";")
end
function M.project_glyph(project: string?, size: number): Node?
	local now = sessions.now:peek()
	for _, p in now.projects do
		if p.id == project then
			local first = oldest_checkout(p, now.projects)
			local l = route.look(first.id) or { hue = route.hue(first.id) }
			if (first :: any).icon == nil and not l.src and not l.emoji then
				return ds_session_row.Monogram {
					name = function(): string
						return first.name
					end,
					seed = first.path or first.id,
					size = size,
				}
			end
			return ds.Tile { label = first.name, hue = l.hue, src = l.src, emoji = l.emoji, size = size }
		end
	end
	return ds_session_row.Monogram {
		name = function(): string
			return "Home"
		end,
		seed = "home",
		size = size,
	}
end
-- Each launch the shelves stand as new: Settled folded, the others open.
local shelves_folded = ui.state("shell_sidebar_shelves_folded", false)
if not shelves_folded:peek() then
	shelves_folded:set(true)
	local f = table.clone(shared.folded:peek())
	f["group:inbox:working"], f["group:inbox:inbox"], f["group:inbox:settled"] = nil, nil, true
	shared.folded:set(f)
end

-- Its width, kept: the settings window's list shares it (screens/shell/
-- settings), so the two sidebars are one width, dragged in either.
M.width = shared.width

return setmetatable(M, {
	__call = function(_, props: Props): Node
		return M.Sidebar(props)
	end,
})
