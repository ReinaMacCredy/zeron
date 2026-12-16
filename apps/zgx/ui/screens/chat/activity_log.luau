--!strict
-- The Workspace card's Activity: what this chat and the agents it started did,
-- as ds/agent_log's rows. Milestones only: each prompt of the person's heads
-- a group; under it the files an agent changed, the tests it ran and how they
-- came out, the threads and subagents it started (each in a lane of its own,
-- joined back when it reports), and the question it is waiting on.
local AgentLog = require("@ds/agent_log")
local locale = require("@ds/locale")
local store = require("@app/screens/chat/store")
local Pills = require("@app/screens/chat/pills")

local M = {}

type Item = AgentLog.Item

-- How many rows it shows, the latest: every row is mounted (the rail is drawn
-- from all their heights), and a long chat's hundreds took over 100 ms to mount.
local ROWS = 100
local GROUP_CHARS = 80
local NAMES: { [string]: string } = { ["claude-code"] = "Claude", codex = "Codex", grok = "Grok", cursor = "Cursor", opencode = "OpenCode", mock = "Mock" }

local function first_line(text: string): string
	local line = string.match(text, "^%s*([^\n]+)") or ""
	if #line > GROUP_CHARS then
		line = string.sub(line, 1, GROUP_CHARS - 1) .. "…"
	end
	return line
end

local function base(path: string): string
	return string.match(path, "([^/\\]+)$") or path
end

local function delta(added: number?, removed: number?): string?
	local a, r = added or 0, removed or 0
	if a == 0 and r == 0 then
		return nil
	end
	local out = {}
	if a > 0 then
		table.insert(out, `+{a}`)
	end
	if r > 0 then
		table.insert(out, `−{r}`)
	end
	return table.concat(out, " ")
end

-- A session's ask holds one question or a list of them; the row shows the first.
local function question_of(ask: any): any
	local q = ask.question
	if type(q) == "table" and q.text == nil and q[1] then
		return q[1]
	end
	return q
end

-- The question the chat waits on, as a row that answers it.
local function ask_row(session: any, lane_name: string, answered: any): Item?
	local ask = session.ask
	if not ask then
		return nil
	end
	local q = question_of(ask)
	local said = answered:get()[ask.request]
	if ask.kind == "question" and type(q) == "table" and type(q.options) == "table" and #q.options > 0 and not q.multi then
		local labels: { string } = {}
		for _, o in q.options do
			table.insert(labels, o.label or o.value)
		end
		local row: Item = {
			id = `ask:{ask.request}`,
			lane = 0,
			who = lane_name,
			action = locale.s("chat.activity.asks"),
			quote = q.text,
			ask = if said then nil else { options = labels, ref = ask.request },
			answer = if said then locale.s("chat.activity.you_chose", { answer = said }) else nil,
		}
		return row
	end
	return {
		id = `ask:{ask.request}`,
		lane = 0,
		who = lane_name,
		action = locale.s(if ask.kind == "approval" then "chat.activity.needs_approval" else "chat.activity.asks"),
		quote = if type(q) == "table" then q.text else nil,
	}
end

-- `rows` are store.activity's: each a prompt, a handback (`wake`), or a reply
-- with the calls it lists.
function M.build(session: any, rows: { any }, runs: { any }, answered: any): { Item }
	local items: { Item } = {}
	local lead: string = NAMES[session.harness or ""] or session.model_label or locale.s("chat.activity.agent")
	local run_of: { [string]: any } = {}
	for _, r in runs do
		run_of[r.doc or r.id] = r
		if r.chat_id then
			run_of[r.chat_id] = r
		end
	end
	-- A thread's lane is open from the row that starts it to the row it
	-- reports back in; a merged lane is free for the next thread.
	local open: { [string]: { lane: number, key: string, title: string } } = {}
	local busy: { [number]: boolean } = {}
	-- Where each thread last reports back: one that is done and reports no
	-- more lets its lane go at once, or a long chat's lanes pile up past the card.
	local reported: { [string]: number } = {}
	for i, m in rows do
		if m.role == "wake" then
			for _, r in m.reports or {} do
				reported[r.chat] = i
			end
			for _, ref in m.wake or {} do
				reported[ref] = i
			end
		end
	end
	local function child(ref: string, title: string?, key: string): { lane: number, key: string, title: string }
		local now = open[ref]
		if now then
			return now
		end
		local lane = 1
		while busy[lane] do
			lane += 1
		end
		busy[lane] = true
		now = { lane = lane, key = key, title = title or locale.s("chat.activity.thread") }
		open[ref] = now
		return now
	end
	local function back(ref: string, at: number?, note: string?)
		local now = open[ref]
		if not now then
			return
		end
		open[ref] = nil
		busy[now.lane] = nil
		table.insert(items, {
			id = `m:{now.key}`,
			lane = 0,
			who = lead,
			action = locale.s("chat.activity.got_back", { title = now.title }),
			quote = note,
			at = at,
			merge = { now.lane },
		})
	end
	for i, m in rows do
		if m.role == "wake" then
			for _, r in m.reports or {} do
				back(r.chat, m.created, r.note)
			end
			for _, ref in m.wake or {} do
				back(ref, m.created, nil)
			end
		elseif m.role == "user" then
			table.insert(items, { id = `g:{m.id}`, group = first_line(m.text) })
		elseif m.role == "assistant" then
			local files: { [string]: { row: Item, added: number, removed: number } } = {}
			for _, t in m.tools do
				local link = t.link
				if t.kind == "edit" or t.kind == "write" then
					local key: string = t.path or t.target
					local seen = files[key]
					if seen then
						seen.added += t.added or 0
						seen.removed += t.removed or 0
						seen.row.after = delta(seen.added, seen.removed)
						seen.row.running = seen.row.running or t.live == true
						seen.row.failed = seen.row.failed or t.failed == true
					else
						local row: Item = {
							id = `e:{m.id}:{key}`,
							lane = 0,
							who = lead,
							action = locale.s(if t.kind == "write" then "chat.activity.wrote" else "chat.activity.edited"),
							chip = { icon = "document", label = base(t.target) },
							after = delta(t.added, t.removed),
							at = t.called,
							running = t.live == true,
							failed = t.failed == true,
						}
						files[key] = { row = row, added = t.added or 0, removed = t.removed or 0 }
						table.insert(items, row)
					end
				elseif t.kind == "answered" then
					local first = (t.answers or {})[1]
					if first and not first.skipped then
						table.insert(items, {
							id = `q:{m.id}:{t.id}`,
							lane = 0,
							who = lead,
							action = locale.s("chat.activity.asks"),
							quote = t.question or first.label,
							answer = locale.s("chat.activity.you_chose", { answer = first.answer }),
							at = t.called,
						})
					end
				elseif t.kind == "test" then
					local failed = t.failed == true
					table.insert(items, {
						id = `x:{m.id}:{t.id}`,
						lane = 0,
						who = lead,
						action = locale.s("chat.activity.ran_tests"),
						badge = if t.live then nil else { text = locale.s(if failed then "chat.activity.failed" else "chat.activity.passed"), failed = failed },
						at = t.called,
						running = t.live == true,
						failed = failed and not t.live,
					})
				elseif link then
					local ref = link.ref
					local title = link.title or t.target
					local key = `{m.id}:{t.id}`
					local branch = child(ref, title, key)
					local r = run_of[ref]
					local opens = t.kind ~= "agent"
					table.insert(items, {
						id = `f:{key}`,
						lane = 0,
						who = lead,
						action = locale.s(if t.kind == "agent" then "chat.activity.sent" else "chat.activity.started"),
						chip = { icon = if t.kind == "agent" then "lucide-bot" else "chat-round-line", label = branch.title, ref = if opens then ref else nil },
						at = t.called,
						fork = { branch.lane },
					})
					local state = if r then r.state else (if link.status == "running" then "working" elseif link.status == "failed" then "failed" elseif link.status then "completed" else nil)
					local working = state == "working"
					local ends = t.kind ~= "agent" and not working and (reported[ref] or 0) < i
					table.insert(items, {
						id = `c:{key}`,
						lane = branch.lane,
						who = branch.title,
						action = locale.s(if working then (if r and r.asking then "chat.activity.child_asking" else "chat.activity.child_working") elseif state == "failed" then "chat.activity.child_failed" elseif state == "stopped" then "chat.activity.child_stopped" else "chat.activity.child_done"),
						at = if r then r.started else t.called,
						running = working and not (r and r.asking),
						failed = state == "failed",
						ends = ends or nil,
					})
					if t.kind == "agent" and state and not working then
						back(ref, nil, nil)
					elseif ends then
						open[ref] = nil
						busy[branch.lane] = nil
					end
				end
			end
		end
	end
	local ask = ask_row(session, lead, answered)
	if ask then
		table.insert(items, ask)
	end
	-- A group left with no rows under it says nothing, and an id the
	-- transcript gave twice keeps its first row (the list is keyed by id).
	local out: { Item } = {}
	local ids: { [string]: boolean } = {}
	for i, it in items do
		local next = items[i + 1]
		if not (it.group and (next == nil or next.group)) and not ids[it.id] then
			ids[it.id] = true
			table.insert(out, it)
		end
	end
	local rows = 0
	for i = #out, 1, -1 do
		if not out[i].group then
			rows += 1
			if rows > ROWS then
				-- The rows kept start under the heading of the prompt they belong to.
				local heading: Item? = nil
				for j = i, 1, -1 do
					if out[j].group then
						heading = out[j]
						break
					end
				end
				local kept = table.move(out, i + 1, #out, 1, {})
				if heading and not kept[1].group then
					table.insert(kept, 1, heading)
				end
				return kept
			end
		end
	end
	return out
end

-- The open chat's rows, as a state ds/agent_log reads; what its question
-- buttons call; and whether the rows are that chat's yet.
function M.use(session_id: () -> string?, active: () -> boolean): (any, (ref: string, i: number) -> (), () -> boolean)
	local answered = ui.use_state({} :: { [string]: string })
	local function pick(ref: string, i: number)
		local s = store.session:peek()
		local ask = if s then s.ask else nil
		if not s or not ask or ask.request ~= ref then
			return
		end
		local q = question_of(ask)
		local o = q and q.options and q.options[i]
		if not o then
			return
		end
		answered:set_key({ ref }, o.label or o.value)
		store.answer(s.id, ref, { values = { o.value }, text = o.label or o.value })
	end
	return ui.computed(function(): { Item }
		if not active() then
			return {}
		end
		local s = store.session:get()
		if not s or s.id ~= session_id() then
			return {}
		end
		return M.build(s, store.activity:get(), Pills.window_runs().listed, answered)
	end), pick, function(): boolean
		local s = store.session:get()
		return s ~= nil and s.id == session_id()
	end
end

return M
