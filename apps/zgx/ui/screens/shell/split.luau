-- Split chats: chats laid out together in the page, side by side and above one another, one of them focused.

local route = require("@app/screens/shell/route")
local sessions = require("@account/sessions")
local delegates = require("@app/screens/shell/delegates")

local motion = require("@ds/motion")

local M = {}

M.MAX = 6
M.NEW = "new-chat"
-- The window's gap between the chats (`zeron.inset.gap`, ds/tokens).
M.GAP = (ui.theme.get("zeron.inset.gap") :: number?) or 4

export type Node = { kind: string, id: string?, children: { Node }?, shares: { number }?, key: string? }
export type Edge = { p: number, q: number }
export type Box = { left: Edge, right: Edge, top: Edge, bottom: Edge }

local trees = ui.persist("inset_split_trees", {} :: { Node })
do
	local open_tabs: { Node } = {}
	for _, t in trees:peek() do
		if not (t :: any).closed then
			table.insert(open_tabs, t)
		end
	end
	if #open_tabs ~= #trees:peek() then
		trees:set(open_tabs)
	end
end
local new_draft = ui.persist("split_new_draft", "")
-- (The tabs' order before a tab was a thing of its own: `trees` held only splits.)
local old_order = ui.persist("shell_session_tabs", {} :: { string })

M.dragging = ui.shared("split.dragging", false)
M.carried = ui.shared("split.carried", "")

M.grouped = ui.shared("split.grouped", {} :: { string })

local function leaf(id: string): Node
	return { kind = "leaf", id = id }
end

local function leaves(node: Node?, out: { string }?): { string }
	local list = out or {}
	if not node then
		return list
	end
	if node.kind == "leaf" then
		table.insert(list, node.id :: string)
	else
		for _, c in node.children or {} do
			leaves(c, list)
		end
	end
	return list
end

local function normalize(node: Node?): Node?
	if not node then
		return nil
	end
	if node.kind == "leaf" then
		return node
	end
	local kids: { Node } = {}
	for _, c in node.children or {} do
		local n = normalize(c)
		if n then
			if n.kind == node.kind then
				for _, g in n.children or {} do
					table.insert(kids, g)
				end
			else
				table.insert(kids, n)
			end
		end
	end
	if #kids == 0 then
		return nil
	elseif #kids == 1 then
		return kids[1]
	end
	local shares = node.shares
	return { kind = node.kind, children = kids, shares = if shares and #shares == #kids then shares else nil }
end

local function without(node: Node?, id: string): Node?
	if not node then
		return nil
	end
	if node.kind == "leaf" then
		return if node.id == id then nil else node
	end
	local kids: { Node } = {}
	for _, c in node.children or {} do
		local n = without(c, id)
		if n then
			table.insert(kids, n)
		end
	end
	return normalize({ kind = node.kind, children = kids, shares = node.shares })
end

local function insert(node: Node, target: string, id: string, side: string): Node?
	local want = if side == "left" or side == "right" then "row" else "col"
	local before = side == "left" or side == "top"
	local function walk(n: Node): Node
		if n.kind == "leaf" then
			if n.id == target then
				return { kind = want, children = if before then { leaf(id), n } else { n, leaf(id) } }
			end
			return n
		end
		if n.kind == want then
			for i, c in n.children or {} do
				if c.kind == "leaf" and c.id == target then
					local kids = table.clone(n.children :: { Node })
					table.insert(kids, if before then i else i + 1, leaf(id))
					return { kind = n.kind, children = kids }
				end
			end
		end
		local kids: { Node } = {}
		for _, c in n.children or {} do
			table.insert(kids, walk(c))
		end
		return { kind = n.kind, children = kids, shares = n.shares }
	end
	return normalize(walk(node))
end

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

local function steady<T>(f: () -> T): any
	local last: any = nil
	return ui.computed(function(): T
		local next = f()
		if last ~= nil and same(last, next) then
			return last
		end
		last = next
		return next
	end)
end

local function edge(p: number, q: number): Edge
	return { p = p, q = q }
end
M.WHOLE = { left = edge(0, 0), right = edge(1, 0), top = edge(0, 0), bottom = edge(1, 0) } :: Box

export type Divider = Box & { id: string, axis: string, length: Edge, path: { number }, at: number }

local function arrange(tree: Node?, gap: number): ({ [string]: Box }, { Divider })
	local out: { [string]: Box } = {}
	local dividers: { Divider } = {}
	local function place(n: Node, box: Box, path: { number })
		if n.kind == "leaf" then
			out[n.id :: string] = box
			return
		end
		local kids = n.children or {}
		local count = #kids
		local row = n.kind == "row"
		local first = if row then box.left else box.top
		local last = if row then box.right else box.bottom
		local p = last.p - first.p
		local q = last.q - first.q - (count - 1) * gap
		local function along(from: Edge, to: Edge): Box
			return if row
				then { left = from, right = to, top = box.top, bottom = box.bottom }
				else { left = box.left, right = box.right, top = from, bottom = to }
		end
		local shares = n.shares
		local so_far = 0
		for i, c in kids do
			local share = if shares and #shares == count then shares[i] else 1 / count
			local from = edge(first.p + p * so_far, first.q + q * so_far + gap * (i - 1))
			so_far += share
			local to = edge(first.p + p * so_far, first.q + q * so_far + gap * (i - 1))
			local deeper = table.clone(path)
			table.insert(deeper, i)
			place(c, along(from, to), deeper)
			if i < count then
				local d: any = along(to, edge(to.p, to.q + gap))
				d.id = `{n.kind}:{table.concat(path, ".")}/{i}`
				d.axis = if row then "row" else "col"
				d.length = edge(p, q)
				d.path = path
				d.at = i
				table.insert(dividers, d)
			end
		end
	end
	if tree then
		place(tree, M.WHOLE, {})
	end
	return out, dividers
end
local function frames_of(tree: Node?, gap: number): { [string]: Box }
	local out = arrange(tree, gap)
	return out
end

local WHY = "a split's edge: a share of the page, plus points"
function M.place(props: { [any]: any }, box: () -> Box)
	local function percent(p: number): string
		return `{p * 100}%`
	end
	props.absolute = true
	props.snap = true
	props.left = function(): string
		return percent(box().left.p)
	end
	props.ml = function(): number
		return ui.raw(box().left.q, WHY)
	end
	props.right = function(): string
		return percent(1 - box().right.p)
	end
	props.mr = function(): number
		return ui.raw(-box().right.q, WHY)
	end
	props.top = function(): string
		return percent(box().top.p)
	end
	props.mt = function(): number
		return ui.raw(box().top.q, WHY)
	end
	props.bottom = function(): string
		return percent(1 - box().bottom.p)
	end
	props.mb = function(): number
		return ui.raw(-box().bottom.q, WHY)
	end
end

function M.top_left(box: Box): boolean
	return box.top.p == 0 and box.top.q == 0 and box.left.p == 0 and box.left.q == 0
end
function M.top_right(box: Box): boolean
	return box.top.p == 0 and box.top.q == 0 and box.right.p == 1 and box.right.q == 0
end

local function across_of(node: Node?): number
	if not node or node.kind == "leaf" then
		return 1
	end
	local most = 1
	for _, c in node.children or {} do
		most = math.max(most, across_of(c))
	end
	return if node.kind == "row" then most * #(node.children or {}) else most
end

M.tree = { leaf = leaf, leaves = leaves, normalize = normalize, without = without, insert = insert, frames = frames_of, steady = steady }

local known = steady(function(): { [string]: boolean }?
	local now = sessions.now:get()
	if now.state ~= "ready" then
		return nil
	end
	local out: { [string]: boolean } = {}
	for _, c in now.chats do
		out[c.id] = true
	end
	for _, c in now.archived or {} do
		out[c.id] = true
	end
	return out
end)

local function key_of(t: Node): string
	return t.key or leaves(t)[1] or ""
end

local function holds(t: Node, id: string): boolean
	return table.find(leaves(t), id) ~= nil
end

local function tab_with_key(list: { Node }, key: string?): Node?
	for _, t in list do
		if key_of(t) == key then
			return t
		end
	end
	return nil
end

local function fresh_key(first: string, list: { Node }): string
	local key, n = first, 1
	while tab_with_key(list, key) do
		n += 1
		key = `{first}~{n}`
	end
	return key
end

local function renamed(node: Node, from: string, to: string): Node
	if node.kind == "leaf" then
		return if node.id == from then leaf(to) else node
	end
	local kids: { Node } = {}
	for _, c in node.children or {} do
		table.insert(kids, renamed(c, from, to))
	end
	return { kind = node.kind, children = kids, shares = node.shares }
end

-- A tree as a tab, keeping that tab's key.
local function keyed(tree: Node, key: string): Node
	local out = table.clone(tree)
	out.key = key
	return out
end

M.focused = ui.computed(function(): string?
	local c = route.chat:get()
	if c.name == "home" and c.tab then
		local t = tab_with_key(trees:get(), c.tab)
		return if t and holds(t, M.NEW) and #leaves(t) >= 2 then M.NEW else nil
	end
	return if c.name == "session" then c.session else nil
end)

M.new_draft = steady(function(): string?
	for _, t in trees:get() do
		if holds(t, M.NEW) then
			return new_draft:get()
		end
	end
	return nil
end)

-- The tab showing: the one with the chat focused. (Nil until a chat with no tab has
-- one: below.)
M.current = steady(function(): Node?
	local id = M.focused:get()
	if not id then
		return nil
	end
	for _, t in trees:get() do
		if holds(t, id) then
			return t
		end
	end
	return nil
end)

local function taken_out(list: { Node }, id: string, except: string?): { Node }
	local out: { Node } = {}
	for _, t in list do
		local key = key_of(t)
		if key == except or not holds(t, id) then
			table.insert(out, t)
		else
			local rest = without(t, id)
			if rest then
				table.insert(out, keyed(rest, key))
			end
		end
	end
	return out
end

ui.effect(function()
	local old = old_order:get()
	if #old == 0 then
		return
	end
	local kept = trees:peek()
	local list: { Node } = {}
	local placed: { [string]: boolean } = {}
	for _, id in old do
		local inside: Node? = nil
		for _, t in kept do
			if holds(t, id) then
				inside = t
				break
			end
		end
		if not inside then
			table.insert(list, leaf(id))
		elseif not placed[key_of(inside)] then
			placed[key_of(inside)] = true
			table.insert(list, inside)
		end
	end
	for _, t in kept do
		if not placed[key_of(t)] then
			table.insert(list, t)
		end
	end
	trees:set(list)
	old_order:set({})
end)
ui.effect(function()
	local list = trees:get()
	local owner: { [string]: string } = {}
	for _, t in list do
		for _, id in leaves(t) do
			owner[id] = owner[id] or key_of(t)
		end
	end
	local out = list
	local changed = false
	for id, key in owner do
		local count = 0
		for _, t in out do
			if holds(t, id) then
				count += 1
			end
		end
		if count > 1 then
			out = taken_out(out, id, key)
			changed = true
		end
	end
	local real: { Node } = {}
	for _, t in out do
		if #leaves(t) ~= 1 or leaves(t)[1] ~= M.NEW then
			table.insert(real, t)
		end
	end
	if changed or #real ~= #out then
		trees:set(real)
	end
end)
local function replaced(t: Node, from: string, to: string): Node
	return keyed(renamed(t, from, to), key_of(t))
end
local function member_in(t: Node, lead: string, prefer: string?): string?
	local found: string? = nil
	for _, id in leaves(t) do
		if id ~= M.NEW and delegates.group_now(id) == lead then
			if id == prefer then
				return id
			end
			found = if found == nil or found == lead then id else found
		end
	end
	return found
end
-- A lead and its delegates share a tab, which shows the one looked at last. (From a pane of the group's, that pane; else
-- the tab of its own before a split one of them stands in.)
local function in_group_tab(list: { Node }, id: string, from: string?): { Node }?
	local lead = delegates.group_now(id)
	if not lead then
		return nil
	end
	local best, best_rank, gives = nil :: number?, 0, nil :: string?
	for i, t in list do
		local member = member_in(t, lead, from)
		if member then
			local rank = if member == from then 3 elseif #leaves(t) == 1 then 2 else 1
			if rank > best_rank then
				best, best_rank, gives = i, rank, member
			end
		end
	end
	if not best then
		return nil
	end
	local out = table.clone(list)
	out[best] = replaced(list[best], gives :: string, id)
	return out
end

-- (As the focus moves, not as the tabs change: a tab just closed, the focus on its way to another, doesn't come back.)
local focused_before: string? = nil
ui.effect(function()
	local id = M.focused:get()
	local from = focused_before
	focused_before = id
	if not id or M.current:peek() then
		return
	end
	local held = route.home_tab:peek()
	if held and id == route.started then
		for i, t in trees:peek() do
			if key_of(t) == held and holds(t, M.NEW) then
				trees:set_key({ i }, keyed(renamed(t, M.NEW, id), held))
				return
			end
		end
	end
	local shared = in_group_tab(trees:peek(), id, from)
	if shared then
		trees:set(shared)
		return
	end
	local list = table.clone(trees:peek())
	local tab = leaf(id)
	tab.key = fresh_key(id, list)
	table.insert(list, tab)
	trees:set(list)
end)

M.tabs = steady(function(): { string }
	local out: { string } = {}
	local seen: { [string]: boolean } = {}
	for _, t in trees:get() do
		local k = key_of(t)
		if k ~= "" and not seen[k] then
			seen[k] = true
			table.insert(out, k)
		end
	end
	return out
end)

function M.panes(key: string): { string }
	local t = tab_with_key(trees:get(), key)
	return if t then leaves(t) else {}
end

function M.current_key(): string?
	local t = M.current:get()
	return if t then key_of(t) else nil
end

function M.close_tabs(keys: { string })
	local list: { Node } = {}
	for _, t in trees:peek() do
		if not table.find(keys, key_of(t)) then
			table.insert(list, t)
		end
	end
	trees:set(list)
end

function M.add_tabs(ids: { string })
	local list = trees:peek()
	local more = list
	for _, id in ids do
		local has = false
		local lead = delegates.group_now(id)
		for _, t in more do
			has = has or holds(t, id) or (lead ~= nil and member_in(t, lead) ~= nil)
		end
		if not has then
			if more == list then
				more = table.clone(list)
			end
			local tab = leaf(id)
			tab.key = fresh_key(id, more)
			table.insert(more, tab)
		end
	end
	if more ~= list then
		trees:set(more)
	end
end

function M.reconcile(lost: (id: string) -> boolean): boolean
	local function gone(id: string): boolean
		return id ~= M.NEW and lost(id)
	end
	local out: { Node } = {}
	local changed = false
	local focused = M.focused:peek()
	local showing_left: string? = nil
	for _, t in trees:peek() do
		local rest: Node? = t
		for _, id in leaves(t) do
			if gone(id) then
				local lead = delegates.last_lead(id)
				local free = lead ~= nil and not gone(lead)
				for _, other in trees:peek() do
					free = free and not holds(other, lead :: string)
				end
				for _, other in out do
					free = free and not holds(other, lead :: string)
				end
				-- (A delegate put away leaves its tab to its lead.)
				if free and rest and not holds(rest, lead :: string) then
					rest = renamed(rest, id, lead :: string)
				else
					rest = without(rest, id)
				end
				changed = true
			end
		end
		if rest then
			table.insert(out, if rest == t then t else keyed(rest, key_of(t)))
			if focused and gone(focused) and holds(t, focused) then
				showing_left = leaves(without(rest, M.NEW))[1]
			end
		end
	end
	if focused and gone(focused) then
		changed = true
		ui.batch(function()
			if showing_left then
				route.open_session(showing_left)
			else
				route.new_chat()
			end
			trees:set(out)
		end)
	elseif changed then
		trees:set(out)
	end
	return changed
end

function M.set_order(keys: { string })
	local list = trees:peek()
	local out: { Node } = {}
	for _, key in keys do
		local t = tab_with_key(list, key)
		if t then
			table.insert(out, t)
		end
	end
	for _, t in list do
		if not table.find(keys, key_of(t)) then
			table.insert(out, t)
		end
	end
	trees:set(out)
end

local pinned = ui.persist("shell_session_tabs_pinned", {} :: { string })
M.pinned = pinned

function M.is_pinned(key: string): boolean
	return table.find(pinned:get(), key) ~= nil
end

function M.can_pin(key: string): boolean
	local t = tab_with_key(trees:peek(), key)
	return t ~= nil and #leaves(t) == 1
end

function M.pin(key: string, on: boolean)
	local was = table.find(pinned:peek(), key) ~= nil
	if was == on or (on and not M.can_pin(key)) then
		return
	end
	local marks: { string } = {}
	for _, k in pinned:peek() do
		if k ~= key then
			table.insert(marks, k)
		end
	end
	local head: { Node }, tail: { Node } = {}, {}
	local moved: Node? = nil
	for _, t in trees:peek() do
		local k = key_of(t)
		if k == key then
			moved = t
		elseif table.find(marks, k) then
			table.insert(head, t)
		else
			table.insert(tail, t)
		end
	end
	if not moved then
		return
	end
	if on then
		table.insert(marks, key)
	end
	table.insert(head, moved)
	table.move(tail, 1, #tail, #head + 1, head)
	ui.batch(function()
		pinned:set(marks)
		trees:set(head)
	end)
end

ui.effect(function()
	local list = trees:get()
	local marks = pinned:get()
	if #marks == 0 then
		return
	end
	local kept: { string } = {}
	local head: { Node }, tail: { Node } = {}, {}
	for _, t in list do
		local key = key_of(t)
		if table.find(marks, key) and #leaves(t) == 1 then
			table.insert(kept, key)
			table.insert(head, t)
		else
			table.insert(tail, t)
		end
	end
	local ordered = true
	for i, t in head do
		ordered = ordered and list[i] == t
	end
	ui.batch(function()
		if #kept ~= #marks then
			pinned:set(kept)
		end
		if not ordered then
			table.move(tail, 1, #tail, #head + 1, head)
			trees:set(head)
		end
	end)
end)

-- Tabs from before that hold one group's chats each, or that another device had, made one.
ui.effect(function()
	local list = trees:get()
	local groups = delegates.groups:get()
	if next(groups) == nil then
		return
	end
	local focused = M.focused:peek()
	local marks = pinned:get()
	local first: { [string]: { at: number, rank: number, place: number } } = {}
	local shows: { [string]: string } = {}
	local extra = false
	local function alone(t: Node): string?
		return if t.kind == "leaf" and t.id ~= M.NEW then delegates.group_now(t.id :: string) else nil
	end
	for i, t in list do
		local lead = alone(t)
		if lead then
			local rank = if table.find(marks, key_of(t)) then 2 elseif t.id == focused then 1 else 0
			local was = first[lead]
			extra = extra or was ~= nil
			if not was or rank > was.rank then
				first[lead] = { at = i, rank = rank, place = if was then was.place else i }
			end
			if t.id == focused then
				shows[lead] = t.id :: string
			end
		end
	end
	if not extra then
		return
	end
	local out: { Node } = {}
	for i, t in list do
		local lead = alone(t)
		if not lead then
			table.insert(out, t)
		elseif first[lead].place == i then
			local keeps = list[first[lead].at]
			table.insert(out, replaced(keeps, keeps.id :: string, shows[lead] or keeps.id :: string))
		elseif table.find(marks, key_of(t)) and first[lead].at ~= i then
			table.insert(out, t)
		end
	end
	if #out ~= #list then
		trees:set(out)
	end
end)

-- A tab moved to where another stands: among the pinned, or among the rest.
function M.move_tab(key: string, onto: string)
	if M.is_pinned(key) ~= M.is_pinned(onto) then
		return
	end
	local list = table.clone(trees:peek())
	local from, to
	for i, t in list do
		local k = key_of(t)
		if k == key then
			from = i
		elseif k == onto then
			to = i
		end
	end
	if not from or not to then
		return
	end
	local moved = table.remove(list, from)
	table.insert(list, to, moved :: Node)
	trees:set(list)
end

M.shown = steady(function(): Node?
	local id = M.focused:get()
	local current = M.current:get()
	if not id or not current then
		return nil
	end
	local t: Node? = current
	local there = known:get()
	if there then
		for _, member in leaves(t) do
			if member ~= id and member ~= M.NEW and not there[member] then
				t = without(t, member)
			end
		end
	end
	return if t and #leaves(t) >= 2 then t else nil
end)

M.members = steady(function(): { string }
	return leaves(M.shown:get())
end)

M.frames = ui.computed(function(): { [string]: Box }
	return frames_of(M.shown:get(), M.GAP)
end)
M.dividers = ui.computed(function(): { Divider }
	local _, list = arrange(M.shown:get(), M.GAP)
	return list
end)

local function at_path(node: Node, path: { number }, depth: number, change: (n: Node) -> Node): Node
	if depth > #path then
		return change(node)
	end
	local kids = table.clone(node.children or {})
	kids[path[depth]] = at_path(kids[path[depth]], path, depth + 1, change)
	return { kind = node.kind, children = kids, shares = node.shares }
end

local function set_shares(path: { number }, change: (n: Node) -> { number })
	local current = M.current:peek()
	if not current then
		return
	end
	local key = key_of(current)
	local tree = at_path(current, path, 1, function(n: Node): Node
		return { kind = n.kind, children = n.children, shares = change(n) }
	end)
	local list: { Node } = {}
	for _, t in trees:peek() do
		table.insert(list, if key_of(t) == key then keyed(tree, key) else t)
	end
	trees:set(list)
end
function M.bounds(start: { number }, at: number, least: number): (number, number)
	local both = start[at] + start[at + 1]
	return math.min(least, both / 2), math.max(both - least, both / 2)
end
function M.resize(path: { number }, at: number, start: { number }, moved: number, least: number, over: number?)
	set_shares(path, function(): { number }
		local shares = table.clone(start)
		local both = shares[at] + shares[at + 1]
		local lo, hi = M.bounds(start, at, least)
		local first = math.clamp(shares[at] + moved, lo, hi) + (over or 0)
		shares[at], shares[at + 1] = first, both - first
		return shares
	end)
end
function M.shares_at(path: { number }): { number }
	local current = M.current:peek()
	local n = current
	for _, i in path do
		n = if n and n.children then n.children[i] else nil
	end
	local count = if n and n.children then #n.children else 0
	if n and n.shares and #n.shares == count then
		return table.clone(n.shares)
	end
	local out: { number } = {}
	for _ = 1, count do
		table.insert(out, 1 / count)
	end
	return out
end

local function shape_of(t: Node?): string
	if not t then
		return ""
	end
	if t.kind == "leaf" then
		return t.id or ""
	end
	local parts: { string } = {}
	for _, c in t.children or {} do
		table.insert(parts, shape_of(c))
	end
	return `{t.kind}({table.concat(parts, ",")})`
end
M.shape = ui.computed(function(): string
	local current = M.current:get()
	return `{if current then key_of(current) else ""}#{shape_of(M.shown:get())}`
end)
local area_element: any = nil
function M.set_area(element: any)
	area_element = element
end
function M.area(): { w: number, h: number }
	local el = area_element
	return { w = if el then el.width or 0 else 0, h = if el then el.height or 0 else 0 }
end
local settle = ui.state("split.settle", 1)
local SETTLE_MS, SETTLE_EASE = 280, "outQuint"
local settle_from: { [string]: Box } = {}
local settle_new: { [string]: boolean } = {}
local settling: any = nil
local function mix(a: Box, b: Box, t: number): Box
	local function at(x: Edge, y: Edge): Edge
		return edge(x.p + (y.p - x.p) * t, x.q + (y.q - x.q) * t)
	end
	return { left = at(a.left, b.left), right = at(a.right, b.right), top = at(a.top, b.top), bottom = at(a.bottom, b.bottom) }
end
local function with_new_shut(node: Node, old: { [string]: Box }): (Node, boolean)
	if node.kind == "leaf" then
		return node, old[node.id :: string] == nil
	end
	local kids: { Node } = {}
	local shut: { boolean } = {}
	local all_new = true
	local kept = 0
	local count = #(node.children or {})
	for i, c in node.children or {} do
		local kid, new = with_new_shut(c, old)
		kids[i], shut[i] = kid, new
		all_new = all_new and new
		if not new then
			kept += if node.shares and #node.shares == count then node.shares[i] else 1 / count
		end
	end
	local shares: { number } = {}
	for i = 1, count do
		local share = if node.shares and #node.shares == count then node.shares[i] else 1 / count
		shares[i] = if shut[i] or kept <= 0 then 0 else share / kept
	end
	return { kind = node.kind, children = kids, shares = shares }, all_new
end
M.shown_frames = ui.computed(function(): { [string]: Box }
	local to = M.frames:get()
	local t = settle:get()
	if t >= 1 then
		return to
	end
	local out: { [string]: Box } = {}
	for id, b in to do
		local from = settle_from[id]
		out[id] = if from then mix(from, b, t) else b
	end
	return out
end)
local seen_frames = M.frames:peek()
local seen_shape = M.shape:peek()
local function lone_of(tree: Node?): string?
	local ids = leaves(tree)
	return if #ids == 1 then ids[1] else nil
end
local seen_lone = lone_of(M.current:peek())
ui.effect(function()
	local to, shape = M.frames:get(), M.shape:get()
	local was, was_shape, was_lone = seen_frames, seen_shape, seen_lone
	seen_frames, seen_shape, seen_lone = to, shape, lone_of(M.current:peek())
	if was_shape == shape then
		return
	end
	if next(was) == nil and was_lone then
		was = frames_of(leaf(was_lone), M.GAP)
	end
	if settling then
		settling:cancel()
		settling = nil
	end
	local any_stays = false
	for id in to do
		any_stays = any_stays or was[id] ~= nil
	end
	if string.match(was_shape, "^[^#]*") ~= string.match(shape, "^[^#]*") or motion.reduced_now() or (next(to) ~= nil and not any_stays) then
		settle:set(1)
		return
	end
	local t = settle:peek()
	local from: { [string]: Box } = {}
	for id, b in was do
		local start = settle_from[id]
		from[id] = if t < 1 and start then mix(start, b, t) else b
	end
	-- (A group's pane turned to another of its chats stands where it stood.)
	for id, b in to do
		if not from[id] then
			for old, at in was do
				if not to[old] and same(at, b) then
					from[id] = at
				end
			end
		end
	end
	-- (A New chat's chat started stands where it stood.)
	if from[M.NEW] and not to[M.NEW] then
		for id in to do
			if not from[id] then
				from[id] = from[M.NEW]
			end
		end
	end
	-- A pane just added: from the gap it comes in at.
	local tree = M.shown:peek()
	local shut = if tree then frames_of((with_new_shut(tree, was)), M.GAP) else {}
	settle_new = {}
	for id in to do
		if not from[id] then
			from[id] = shut[id]
			settle_new[id] = true
		end
	end
	settle_from = from
	settle:set(0)
	settling = anime.animate(settle, { value = 1, duration = SETTLE_MS, ease = SETTLE_EASE })
end)

function M.even(path: { number })
	local count = #M.shares_at(path)
	if count < 2 then
		return
	end
	local from = M.shown_frames:peek()
	set_shares(path, function(): { number }
		local shares: { number } = {}
		for i = 1, count do
			shares[i] = 1 / count
		end
		return shares
	end)
	if motion.reduced_now() then
		return
	end
	if settling then
		settling:cancel()
	end
	settle_from, settle_new = from, {}
	settle:set(0)
	settling = anime.animate(settle, { value = 1, duration = SETTLE_MS, ease = SETTLE_EASE })
end

function M.opening_size(id: string): { w: number, h: number }?
	if settle:get() >= 1 or not settle_new[id] then
		return nil
	end
	local b = M.frames:peek()[id]
	local area = M.area()
	if not b then
		return nil
	end
	return {
		w = (b.right.p - b.left.p) * area.w + b.right.q - b.left.q,
		h = (b.bottom.p - b.top.p) * area.h + b.bottom.q - b.top.q,
	}
end

function M.just_added(id: string): boolean
	return settle:peek() < 1 and settle_new[id] == true and settle_from[id] ~= nil
end

M.across = ui.computed(function(): number
	return across_of(M.shown:get())
end)

ui.effect(function()
	local shown = table.clone(M.members:get())
	local at = table.find(shown, M.NEW)
	if at then
		table.remove(shown, at)
	end
	if not same(shown, M.grouped:peek()) then
		M.grouped:set(shown)
	end
end)

function M.can_take(id: string): boolean
	local focused = M.focused:peek()
	if not focused then
		return false
	end
	local members = M.members:peek()
	if #members == 0 then
		members = { focused }
	end
	return table.find(members, id) ~= nil or #members < M.MAX
end

function M.drop(id: string, target: string, side: string, focus: boolean)
	if id == target then
		if id == M.focused:peek() and #M.members:peek() == 0 then
			local current = M.current:peek()
			local key = if current then key_of(current) else id
			ui.batch(function()
				M.drop(M.NEW, id, if side == "left" then "right" else "left", false)
				new_draft:set(route.new_chat_in(key))
			end)
		end
		return
	end
	local focused = M.focused:peek()
	if not focused or not M.can_take(id) then
		return
	end
	local base = without(M.shown:peek() or leaf(focused), id)
	if not base or not table.find(leaves(base), target) then
		return
	end
	local tree = insert(base, target, id, side)
	if not tree then
		return
	end
	local current = M.current:peek()
	local key = if current then key_of(current) else focused
	local list: { Node } = {}
	local replaced = false
	for _, t in taken_out(trees:peek(), id, key) do
		if key_of(t) == key then
			table.insert(list, keyed(tree, key))
			replaced = true
		else
			table.insert(list, t)
		end
	end
	if not replaced then
		table.insert(list, keyed(tree, key))
	end
	trees:set(list)
	if focus then
		M.focus(id)
	end
end

function M.can_join(id: string, key: string): boolean
	local t = tab_with_key(trees:peek(), key)
	return t ~= nil and not holds(t, id) and #leaves(t) < M.MAX and table.find(pinned:peek(), key) == nil
end

function M.join_tab(id: string, key: string)
	if not M.can_join(id, key) then
		return
	end
	local list = taken_out(trees:peek(), id, key)
	local out: { Node } = {}
	for _, t in list do
		if key_of(t) == key then
			local panes = leaves(t)
			local tree = insert(t, panes[#panes], id, "right")
			table.insert(out, keyed(tree or t, key))
		else
			table.insert(out, t)
		end
	end
	trees:set(out)
	route.open_session(id)
end

function M.close(id: string)
	local tab: Node? = nil
	for _, t in trees:peek() do
		if holds(t, id) then
			tab = t
			break
		end
	end
	if not tab then
		return
	end
	local key = key_of(tab)
	local current, shown = M.current:peek(), M.shown:peek()
	local order = leaves(if shown and current and key_of(current) == key then shown else tab)
	local at = table.find(order, id)
	if #order < 2 or not at then
		return
	end
	local focused = M.focused:peek()
	-- This tab less the pane. (Its chat goes on, in the sidebar.)
	local rest = without(tab, id)
	local list: { Node } = {}
	for _, t in trees:peek() do
		if key_of(t) ~= key then
			table.insert(list, t)
		elseif rest then
			table.insert(list, keyed(rest, key))
		end
	end
	trees:set(list)
	if focused == id then
		local next_id = order[at + 1] or order[at - 1]
		if next_id then
			M.focus(next_id)
		end
	end
end

function M.focus(id: string)
	if id ~= M.NEW then
		route.open_session(id)
		return
	end
	for _, t in trees:peek() do
		if holds(t, M.NEW) then
			route.open_draft(new_draft:peek(), key_of(t))
			return
		end
	end
end

function M.chat(id: string): any
	return steady(function(): { title: string, agent: string? }
		local now = sessions.now:get()
		for _, list in { now.chats, now.archived or {} } do
			for _, c in list do
				if c.id == id then
					return { title = c.title, agent = c.agent }
				end
			end
		end
		local child = sessions.child(id)
		if child then
			return { title = child.title, agent = child.agent }
		end
		return { title = "", agent = nil }
	end)
end

export type Layout = { tabs: { Node }, pinned: { string } }

-- (Which of a group's chats a tab shows is this device's own: the others are told of the lead.)
local function by_lead(t: Node?): Node?
	local out = t
	for _, id in leaves(t) do
		local lead = delegates.group(id)
		if out and lead and lead ~= id and not holds(out, lead) then
			out = renamed(out, id, lead)
		end
	end
	return out
end
local function layout_of(list: { Node }, marks: { string }): Layout
	local tabs: { Node } = {}
	local keys: { [string]: boolean } = {}
	for _, t in list do
		local rest = by_lead(without(t, M.NEW))
		if rest then
			local key = key_of(t)
			table.insert(tabs, keyed(rest, key))
			keys[key] = true
		end
	end
	local kept: { string } = {}
	for _, key in marks do
		if keys[key] then
			table.insert(kept, key)
		end
	end
	return { tabs = tabs, pinned = kept }
end

M.layout = steady(function(): Layout
	return layout_of(trees:get(), pinned:get())
end)

function M.layout_now(): Layout
	return layout_of(trees:peek(), pinned:peek())
end

local function sane(node: any, depth: number): Node?
	if type(node) ~= "table" or depth > 8 then
		return nil
	end
	if node.kind == "leaf" then
		return if type(node.id) == "string" and node.id ~= "" and node.id ~= M.NEW then leaf(node.id) else nil
	end
	if (node.kind ~= "row" and node.kind ~= "col") or type(node.children) ~= "table" then
		return nil
	end
	local kids: { Node } = {}
	for _, c in node.children do
		local n = sane(c, depth + 1)
		if n then
			table.insert(kids, n)
		end
	end
	local shares: { number }? = nil
	if type(node.shares) == "table" and #node.shares == #kids then
		local list: { number } = {}
		for _, s in node.shares do
			if type(s) == "number" then
				table.insert(list, s)
			end
		end
		shares = if #list == #kids then list else nil
	end
	return normalize({ kind = node.kind, children = kids, shares = shares })
end

local function same_chats(a: { string }, b: { string }): boolean
	if #a ~= #b then
		return false
	end
	for _, id in a do
		if not table.find(b, id) then
			return false
		end
	end
	return true
end

function M.adopt(layout: any, known: (id: string) -> boolean, merge: boolean): { string }
	local theirs: { Node } = {}
	local missing: { string } = {}
	local keys: { [string]: boolean } = {}
	local taken: { [string]: boolean } = {}
	local function free(tree: Node, key: string): boolean
		if keys[key] then
			return false
		end
		for _, id in leaves(tree) do
			if taken[id] then
				return false
			end
		end
		return true
	end
	local function take(tree: Node, key: string)
		keys[key] = true
		for _, id in leaves(tree) do
			taken[id] = true
		end
	end
	local given = if type(layout) == "table" and type(layout.tabs) == "table" then layout.tabs else {}
	for _, t in given do
		local tree = sane(t, 0)
		for _, id in leaves(tree) do
			if not known(id) then
				tree = without(tree, id)
				table.insert(missing, id)
			end
		end
		if tree then
			local key = if type(t.key) == "string" and t.key ~= "" then t.key else key_of(tree)
			for _, id in leaves(tree) do
				local lead = delegates.group_now(id)
				if lead then
					for _, mine in trees:peek() do
						local here = member_in(mine, lead, M.focused:peek())
						if here and not holds(tree :: Node, here) and not taken[here] and not holds(mine, id) then
							tree = renamed(tree :: Node, id, here)
							break
						end
					end
				end
			end
			if free(tree, key) then
				take(tree, key)
				table.insert(theirs, keyed(tree, key))
			end
		end
	end
	local marks: { string } = {}
	if type(layout) == "table" and type(layout.pinned) == "table" then
		for _, key in layout.pinned do
			if type(key) == "string" and keys[key] and not table.find(marks, key) then
				table.insert(marks, key)
			end
		end
	end
	local mine = trees:peek()
	local list: { Node } = {}
	for _, t in theirs do
		local here = tab_with_key(mine, key_of(t))
		if here and holds(here, M.NEW) and same_chats(leaves(without(here, M.NEW)), leaves(t)) then
			table.insert(list, here)
		else
			table.insert(list, t)
		end
	end
	local was_pinned = pinned:peek()
	for _, t in mine do
		local rest = without(t, M.NEW)
		local key = key_of(t)
		if not rest then
			table.insert(list, t)
		elseif merge and free(rest, key) then
			take(rest, key)
			table.insert(list, t)
			if table.find(was_pinned, key) then
				table.insert(marks, key)
			end
		end
	end
	local head: { Node }, tail: { Node } = {}, {}
	local kept: { string } = {}
	for _, t in list do
		local key = key_of(t)
		if table.find(marks, key) and #leaves(t) == 1 then
			table.insert(kept, key)
			table.insert(head, t)
		else
			table.insert(tail, t)
		end
	end
	table.move(tail, 1, #tail, #head + 1, head)
	ui.batch(function()
		pinned:set(kept)
		trees:set(head)
	end)
	return missing
end

function M.dragged(payload: any): string?
	if type(payload) ~= "table" then
		return nil
	end
	if type(payload.split_pane) == "string" then
		return payload.split_pane
	end
	if type(payload.session) == "string" then
		return payload.session
	end
	return nil
end

return M
