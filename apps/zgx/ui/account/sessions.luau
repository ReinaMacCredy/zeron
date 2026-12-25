-- The sessions behind the main window, as the host keeps them
-- (src/sessions.rs): the chats, the projects they work in, the devices
-- they run on, each chat's state, and where sessions are put by hand.
-- Screens read `sessions.now` and ask for what changes it. Every item
-- carries an `id`, so a page keys its rows by it and they update in place.
--
--   sessions.now:get()     { state = "loading" | "ready", here?, devices,
--                            projects, chats, archived, places, places_ready }
--   sessions.create(req)   a new chat: a promise of its id
--                          ({ project?, device?, config?, branch?, cwd?, title?,
--                          parent? }: with `parent`, a side chat of it, where it is;
--                          with `cloud`, on a Cloud machine of its own: a
--                          promise of { id, cwd }, or why not in words)
--   sessions.fork(source, parent?, id?)  a side chat starting as a copy of
--                          `source` (Fork chat): a promise of its id, or the
--                          engine's words for why not
--   sessions.fork_from(source, entry, id?)  a new chat beside `source` holding
--                          it through its reply `entry`: a promise of its id,
--                          or the engine's words for why not
--   sessions.rewind(chat, entry)  `chat` without its prompt `entry` and all
--                          after it: a promise of { prompt, removed }, or the
--                          engine's words
--   sessions.branching(harness, device?)  whether that agent can fork or
--                          rewind: a promise of true, false or nil (unknown)
--   sessions.children(id)  a chat's side chats, newest first (tracked)
--   sessions.archive(id), sessions.unarchive(id)
--   sessions.rename(id, title)
--   sessions.rename_project(id, name)
--   sessions.set_project_icon(id, icon)  its picture, whole, everywhere: a
--                          promise ({ emoji?, image?, hue? }; nil, its
--                          default tile again)
--   sessions.rename_device(id, name)  a promise (Settings → Devices)
--   sessions.remove_device(id)  another of your devices off the account, on
--                          every device: a promise, refused "here" (this
--                          one), "online" (it's on now), "cloud", "outdated"
--                          or "offline"; its sessions and projects stay
--   sessions.rename_project_or_say(id, name)  rename_project, as a promise
--   sessions.delete(id)    gone for good: a promise
--   sessions.deleted_with(id)  what its delete takes with it: a promise of
--                          { subagents, sides } (theirs in turn; archived too)
--   sessions.link(id)      its Zeron conversation link: a promise
--   sessions.collapse(id, folded)  a section of yours folded, everywhere
--   sessions.seen(id)      its finished state seen, on every device
--   sessions.settle(id, settled)  off the Inbox, or back on it
--   sessions.sleep(id, until?)  asleep until `until` (Unix seconds), on every
--                          device; none, awake (its host wakes it early when
--                          it asks for you)
--   sessions.stop(id)      its turn stopped, wherever it runs: a promise
--   sessions.stop_waiting(id)  what its agent said it waits on no longer
--                          holds it
--   sessions.stop_delegated(id)  the children it waits on stopped
--   sessions.place(places) where sessions are put by hand, as the sidebar
--                          has them now ({ pinned, sections })
--
-- A chat: { id, title, project?, device, branch?, cwd?, status?, updated,
-- created, harness?, agent?, model? }: `status` the sidebar's state
-- ("working", "waiting" on background work that will wake it, "input",
-- "failed", "done"), nil idle; `updated` and `created`
-- Unix seconds; `agent` ds.Mark's name for its harness. A project: { id,
-- name, device, path, git, github? }. A device: { id, name, platform, here }.

local M = {}

export type Chat = {
	id: string,
	title: string,
	continued: boolean?,
	project: string?,
	device: string,
	branch: string?,
	cwd: string?,
	work_path: string?,
	live_branch: string?,
	head: string?,
	status: string?,
	updated: number,
	created: number,
	harness: string?,
	agent: string?,
	model: string?,
	harness_session: string?,
	profile: string?,
	preview: string?,
	tree: { kind: string, commits: number, dirty: number }?,
	-- Its subagents streaming now (the sidebar's pill), and its side chats:
	-- how many, and how many are working.
	running_subagents: number?,
	side_chats: number?,
	working_side_chats: number?,
	waiting: { WaitingOn }?,
	waiting_since: number?,
	working_since: number?,
	sleep_until: number?,
	woke: number?,
	turn: string?,
	turn_fresh: boolean?,
	goal: Goal?,
}
export type Goal = { condition: string, turns: number, last_reason: string?, paused: string?, running: boolean? }
-- ("agent" and "process": its own runtime's; "chat": a child chat it
-- delegated to, with which, where, on what agent, and since when.)
export type WaitingOn = { id: string, kind: string, label: string, chat: string?, device: string?, harness_name: string?, since: number? }
export type Child = {
	id: string,
	parent: string,
	title: string,
	device: string,
	status: string?,
	updated: number,
	created: number,
	harness: string?,
	agent: string?,
	kind: string?,
	expires: number?,
	-- Started by a Zeron chat (through Zeron's tools), as a subagent or a
	-- side chat: "subagent" | "side"; nil for one the person started.
	child_kind: string?,
	harness_name: string?,
	model: string?,
	since: number?,
	goal: Goal?,
}
export type ProjectIcon = { emoji: string?, image: string?, hue: string? }
export type Project = { id: string, name: string, device: string, path: string, git: boolean, github: string?, repository: string?, created: number?, icon: ProjectIcon? }
export type Device = { id: string, name: string, platform: string, here: boolean, online: boolean?, seen: number?, version: string?, cloud: boolean?, work: boolean?, work_off: boolean? }
export type Section = { id: string, name: string, sessions: { string }, collapsed: boolean?, pinned: boolean? }
export type Places = { pinned: { string }, sections: { Section } }
export type Now = {
	state: string,
	here: string?,
	home: string?,
	devices: { Device },
	projects: { Project },
	chats: { Chat },
	archived: { Chat },
	clients: { { id: string, title: string, hidden: boolean } }?,
	children: { [string]: { Child } }?,
	places: Places,
	places_ready: boolean,
	connection: string?,
}

M.now = ui.shared("sessions", {
	state = "loading",
	devices = {},
	projects = {},
	chats = {},
	archived = {},
	places = { pinned = {}, sections = {} },
	places_ready = false,
	live = false,
} :: Now)

M.projects = ui.computed(function(): { Project }
	return M.now:get().projects
end)
M.devices = ui.computed(function(): { Device }
	return M.now:get().devices
end)
M.places = ui.computed(function(): Places
	return M.now:get().places
end)
M.here = ui.computed(function(): string?
	return M.now:get().here
end)
M.state = ui.computed(function(): string
	return M.now:get().state
end)
M.archived = ui.computed(function(): { Chat }
	return M.now:get().archived or {}
end)
M.connection = ui.computed(function(): string?
	return M.now:get().connection
end)

local function quietly(): (any) -> ()
	return function() end
end

function M.create(req: { [string]: any }): any
	return ui.call("sessions.create", req)
end

function M.fork(source: string, parent: string?, id: string?): any
	return ui.call("sessions.fork", { source = source, parent = parent, id = id })
end

function M.move_targets(chat: string): any
	return ui.call("sessions.move_targets", { chat = chat })
end

function M.move(chat: string, device: string): any
	return ui.call("sessions.move", { chat = chat, device = device })
end

function M.cancel_move(chat: string): any
	return ui.call("sessions.cancel_move", { chat = chat })
end

function M.send_work(req: { device: string, cwd: string, chat: string, harness: string? }): any
	return ui.call("sessions.send_work", req)
end

function M.work_progress(chat: string): any
	return ui.call("sessions.work_progress", { chat = chat })
end

function M.start_compare(req: { owner: string, text: string, agents: { { harness: string, model: string } }, request: string }): any
	return ui.call("sessions.start_compare", req)
end

function M.keep_compare(chat: string, without_merge: boolean?): any
	return ui.call("sessions.keep_compare", { chat = chat, without_merge = without_merge })
end

function M.undo_keep(chat: string): any
	return ui.call("sessions.undo_keep", { chat = chat })
end

function M.retry_compare(chat: string): any
	return ui.call("sessions.retry_compare", { chat = chat })
end

function M.compare_answer(owner: string, chat: string): any
	return ui.call("sessions.compare_answer", { owner = owner, chat = chat })
end

function M.fetch_work(key: string, release: boolean?): any
	return ui.call("sessions.fetch_work", { key = key, release = release })
end

function M.device_profile(device: string): any
	return ui.call("sessions.device_profile", { device = device })
end

function M.set_accept_work(accept: boolean): any
	return ui.call("sessions.set_accept_work", { accept = accept })
end

function M.forget_project(project: string): any
	return ui.call("sessions.forget_project", { project = project })
end

function M.work_words(err: any): string
	local word = if type(err) == "string" then err elseif type(err) == "table" or type(err) == "userdata" then err.message else nil
	if word == "offline" or word == "closed" then
		return ui.t("settings.engine.offline"):get()
	elseif type(word) ~= "string" or word == "" then
		return ui.t("settings.devices.try_later"):get()
	end
	return word
end

export type Sent = { key: string, device: string?, back: string? }
M.sent = ui.state("sessions_sent_work", {} :: { [string]: Sent })

function M.load_sent()
	local ok, asked = pcall(ui.call, "sessions.sent_work", {})
	if not ok then
		return
	end
	asked:after(function(list: any)
		local by: { [string]: Sent } = {}
		for _, s in list or {} do
			by[s.key] = s
		end
		M.sent:set(by)
	end, quietly())
end

export type Work = { chat: string, settled: boolean?, branch: string?, commit: string?, base: string?, error: string? }
M.work = ui.state("sessions_delegated_work", {} :: { [string]: Work })

function M.ask_work(parent: string): any
	return ui.call("sessions.delegated_work", { chat = parent })
end

-- A child's chat reads settled before its task does: the task waits on the reply and on fetching the work back (up to minutes).
local WORK_WAITS = { 2, 4, 8, 15, 30, 30, 30, 30, 30, 30, 30, 30, 30, 30 }
-- The children each parent is still asked about: a new table takes over the waits, so a child that joins gets all of them.
local work_left: { [string]: { [string]: boolean } } = {}

local function ask_for(parent: string, left: { [string]: boolean }, tries: number)
	local function done()
		if work_left[parent] == left then
			work_left[parent] = nil
		end
	end
	local function again()
		local wait = WORK_WAITS[tries + 1]
		if not wait then
			return done()
		elseif work_left[parent] == left then
			ui.after(wait * 1000, function()
				if work_left[parent] == left then
					ask_for(parent, left, tries + 1)
				end
			end)
		end
	end
	local ok, asked = pcall(M.ask_work, parent)
	if not ok then
		return done()
	end
	asked:after(function(list: any)
		local by = table.clone(M.work:peek())
		local open: { [string]: boolean } = {}
		for _, w in list or {} do
			if w.branch or w.commit or w.error then
				by[w.chat] = w
			end
			open[w.chat] = not w.settled
		end
		for child in left do
			left[child] = open[child] or nil
		end
		M.work:set(by)
		if next(left) then
			again()
		else
			done()
		end
	end, again)
end

function M.load_work(parent: string, children: string | { string })
	local left = table.clone(work_left[parent] or {})
	for _, child in if type(children) == "table" then children else { children } do
		left[child] = true
	end
	work_left[parent] = left
	ask_for(parent, left, 0)
end

function M.fork_from(source: string, entry: string, id: string?): any
	return ui.call("sessions.fork_from", { source = source, entry = entry, id = id })
end

function M.rewind(chat: string, entry: string): any
	return ui.call("sessions.rewind", { chat = chat, entry = entry })
end

function M.branching(harness: string, device: string?): any
	return ui.call("sessions.branching", { harness = harness, device = device })
end

function M.children(id: string?): { Child }
	if id == nil then
		return {}
	end
	return (M.now:get().children or {})[id] or {}
end

function M.find(now: Now, id: string): any
	for _, c in now.chats do
		if c.id == id then
			return c
		end
	end
	for _, c in now.archived do
		if c.id == id then
			return c
		end
	end
	for _, list in now.children or {} do
		for _, c in list do
			if c.id == id then
				return c
			end
		end
	end
	return nil
end

function M.child(id: string): Child?
	for _, list in M.now:get().children or {} do
		for _, c in list do
			if c.id == id then
				return c
			end
		end
	end
	return nil
end

-- What a chat runs on, in words: its agent, and its device where that isn't
-- the one it was started from ("Codex · Build box"). Nil with nothing to say.
function M.away(c: { [string]: any }): Device?
	local now = M.now:get()
	local home: string? = nil
	if c.parent then
		for _, p in now.chats do
			if p.id == c.parent then
				home = p.device
				break
			end
		end
	end
	for _, d in now.devices or {} do
		if d.id == c.device then
			local away = if home then home ~= d.id else not d.here
			return if away and d.name and d.name ~= "" then d else nil
		end
	end
	return nil
end

function M.device_icon(platform: string): any
	if platform == "windows" or platform == "linux" then
		return "monitor"
	elseif platform == "cloud" then
		return "cloud"
	elseif platform == "ios" or platform == "android" then
		return "smartphone"
	end
	return "laptop"
end

-- A device's hue, the same on every device that lists it: from its id, so a
-- device joining doesn't recolour the rest. A Cloud machine's is violet.
local HUES = { "pink", "teal", "fuchsia" }
function M.device_ink(d: Device): string
	if d.cloud or d.platform == "cloud" then
		return "$zeron.device.violet"
	end
	local h = 0
	for i = 1, #d.id do
		h = (h * 31 + string.byte(d.id, i)) % 2147483647
	end
	return `$zeron.device.{HUES[h % #HUES + 1]}`
end

-- How a device shows beside what runs there (ds/device_mark's Look): nil for
-- this device, which is never marked, or one not known.
function M.device_look(id: string?): { name: string, icon: string, ink: string, offline: boolean }?
	for _, d in M.now:get().devices or {} do
		if d.id == id then
			if d.here or not d.name or d.name == "" then
				return nil
			end
			return { name = d.name, icon = M.device_icon(d.platform), ink = M.device_ink(d), offline = d.online == false and not d.cloud }
		end
	end
	return nil
end

function M.ran_on(c: { [string]: any }): string?
	local said: { string } = {}
	if c.harness_name and c.harness_name ~= "" then
		table.insert(said, c.harness_name)
	end
	local d = M.away(c)
	if d then
		table.insert(said, d.name)
	end
	return if #said > 0 then table.concat(said, " · ") else nil
end

function M.archive(id: string)
	ui.call("sessions.archive", id):after(function() end, quietly())
end

function M.unarchive(id: string)
	ui.call("sessions.unarchive", id):after(function() end, quietly())
end

function M.rename(id: string, title: string)
	ui.call("sessions.rename", { id = id, title = title }):after(function() end, quietly())
end

function M.rename_project(id: string, name: string)
	ui.call("sessions.rename_project", { id = id, name = name }):after(function() end, quietly())
end

function M.set_project_icon(id: string, icon: ProjectIcon?): any
	local i = icon or {}
	return ui.call("sessions.set_project_icon", { id = id, emoji = i.emoji, image = i.image, hue = i.hue })
end

function M.rename_device(id: string, name: string): any
	return ui.call("sessions.rename_device", { id = id, name = name })
end

function M.remove_device(id: string): any
	return ui.call("sessions.remove_device", id)
end

function M.rename_project_or_say(id: string, name: string): any
	return ui.call("sessions.rename_project", { id = id, name = name })
end

function M.link(id: string): any
	return ui.call("sessions.link", id)
end
function M.delete(id: string): any
	return ui.call("sessions.delete", id)
end

function M.deleted_with(id: string): any
	return ui.call("sessions.deleted_with", id)
end

function M.collapse(id: string, folded: boolean)
	ui.invoke("sessions.collapse", { id = id, collapsed = folded })
end

-- What clearing one of your sections, or `settled` off their shelf, puts away: `idle` without what still works, `stop` what to stop before `all` goes.
export type Load = { n: number, chats: { string }, sections: { string } }
export type Clearing = { main: string?, all: Load, idle: Load, stop: { string } }
function M.clear_out(of: { group: string?, settled: { string }? }): Clearing?
	local ok, out = pcall(ui.call_sync, "sessions.clear_out", of)
	return if ok then out else nil
end

function M.put_away(load: Load, archived: boolean): any
	return ui.call("sessions.put_away", { chats = load.chats, sections = load.sections, archived = archived })
end

function M.archive_all(ids: { string }, failed: (n: number) -> ())
	local left, lost = #ids, 0
	local function settled()
		left -= 1
		if left == 0 and lost > 0 then
			failed(lost)
		end
	end
	for _, id in ids do
		ui.call("sessions.archive", id):after(settled, function()
			lost += 1
			settled()
		end)
	end
end

function M.warm(id: string)
	ui.invoke("sessions.warm", id)
end

function M.settle(id: string, settled: boolean): any
	return ui.call("sessions.settle", { id = id, settled = settled })
end

function M.seen(id: string)
	ui.invoke("sessions.seen", id)
end

function M.sleep(id: string, until_at: number?): any
	return ui.call("sessions.sleep", { id = id, ["until"] = until_at })
end

function M.stop(id: string): any
	return ui.call("chat.interrupt", id)
end

function M.stop_waiting(id: string): any
	return ui.call("chat.stop_waiting", id)
end

function M.stop_delegated(id: string): any
	return ui.call("chat.stop_delegated", id)
end

function M.clear_goal(id: string): any
	return ui.call("chat.clear_goal", id)
end

function M.goal_waits(c: any): boolean
	return c.status == "done" and c.goal ~= nil and c.goal.paused == "cap"
end

function M.place(places: Places)
	ui.invoke("sessions.places", places)
end

function M.computers(devices: { Device }?, computers_only: boolean?): { Device }
	local out: { Device } = {}
	for _, d in devices or {} do
		local phone = d.platform == "ios" or d.platform == "android"
		if not d.cloud and d.platform ~= "cloud" and not (computers_only and phone) then
			table.insert(out, if d.here then 1 else #out + 1, d)
		end
	end
	return out
end

return M
