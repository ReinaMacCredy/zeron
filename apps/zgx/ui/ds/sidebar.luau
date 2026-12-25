local Icon = require("@self/icon")
local Mark = require("@self/mark")
local status = require("@self/status")
local FadeText = require("@self/fade_text")
local Figure = require("@self/figure")
local island = require("@self/island")
local TitleBar = require("@self/title_bar")
local Tile = require("@self/tile")
local Tooltip = require("@self/tooltip")
local Surface = require("@self/surface")
local Avatar = require("@self/avatar")
local Glass = require("@self/glass")
local Menu = require("@self/menu")
local icon_button = require("@self/icon_button")
local IconButton = icon_button.IconButton
local ToggleButton = require("@self/toggle_button")
local ContextMenu = require("@self/context_menu")
local motion = require("@self/motion")
local seam = require("@self/seam")
local locale = require("@self/locale")
local SessionRow = require("@self/session_row")
local DeviceMark = require("@self/device_mark")
local EditorMenu = require("@self/editor_menu")
local window_look = require("@self/look")

local split_grouped = ui.shared("split.grouped", {} :: { string })
local split_dragging = ui.shared("split.dragging", false)
local edge_held = ui.shared("sidebar.edge_held", false)
local split_carried = ui.shared("split.carried", "")
local split_grouped_set = ui.computed(function(): { [string]: boolean }
	local out: { [string]: boolean } = {}
	for _, id in split_grouped:get() do
		out[id] = true
	end
	return out
end)
local function in_split(id: string): boolean
	return split_grouped_set:get()[id] == true
end

export type Session = {
	id: string,
	title: string,
	status: status.Kind?,
	time: (number | string)?,
	agent: Mark.Name?,
	device: string?,
	branch: string?,
	-- Subagents and side chats working under it (Zeron's "● N" pill beside
	-- its corner).
	subagents: number?,
	pr: PullRequest?,
	created: (number | string)?,
	marks: string?,
	tree_kind: string?,
	tree_commits: number?,
	tree_dirty: number?,
	base: string?,
	worktree: boolean?,
	remote: boolean?,
	started: number?,
	work_label: string?,
	ask_label: string?,
	ask_icon: string?,
	ring: number?,
	created_by: string?,
	-- Another chat's work (`delegated`), and whether it is finished (`over`), seen or not.
	delegated: boolean?,
	over: boolean?,
	-- The chat it works for in the end: it stands under that one's row.
	lead: string?,
	-- Marked done by hand, until its next message.
	settled: boolean?,
	unsent: boolean?,
	-- The Activity view's (`activity` on): the shelf it's on ("working",
	-- "asleep"; nil, the list itself), and its place there (higher, nearer
	-- the top). The Inbox's: "inbox", "working" or "settled".
	shelf: string?,
	rank: number?,
	project: string?,
}
export type PullRequest = { number: number, state: ("open" | "merged" | "closed" | "draft")?, title: string? }
-- (`src`: its own artwork, a picture chosen for it or its favicon, in place
-- of its initial and hue; `emoji`: a chosen emoji, on a wash of its hue.)
-- (`icon`: a group that is no folder, the chats in none, drawn as that
-- glyph on a quiet wash in place of an initial on a hue.)
-- (`empty`: the caller's word that it has no sessions but archived ones.
-- Grouped by project first, those are listed after the rest, folded into
-- one row of their own ("21 empty projects"), closed until it's opened;
-- `details.empty_projects` off, not listed at all. A project with none at
-- all, just added, isn't: a new chat starts in it. `unused` says so, and it's
-- listed with the rest, until `details.empty_projects` is off.)
export type Project = { id: string, name: string, hue: string?, src: string?, emoji: string?, icon: string?, empty: boolean?, unused: boolean?, mono: boolean?,
	mono_name: string?,
	seed: string?, sessions: { Session } }
-- You: your name, and an id your avatar is drawn from.
export type User = { id: string?, name: string, avatar: string? }
export type Organize = string
export type Details = {
	archived: State<boolean>?,
	project_filter: State<boolean>?,
	empty_projects: State<boolean>?,
	keep_active: State<boolean>?,
	working: State<boolean>?,
	pr: State<boolean>?,
}
export type Sort = "updated" | "created"
export type Section = { id: string, name: string, sessions: { string }, pinned: boolean? }
export type Places = { pinned: { string }, sections: { Section } }
export type Live<T> = T | State<T> | () -> T
export type Props = {
	options_x: (() -> number)?,
	options_open: State<boolean>?,
	-- Its view options (the "…" at its top opens them); each its own by
	-- default. Its rail and it share them when given the same.
	organize: State<any>?,
	organize_order: State<{ string }>?,
	sort: State<Sort>?,
	details: Details?,
	places: State<Places>?,
	inbox: State<boolean>?,
	active_first: State<boolean>?,
	on_pin: ((id: string) -> ())?,
	-- (Done by hand, or no more, until its next message; put away, with the chats under it.)
	on_archive: ((ids: { string }) -> ())?,
	on_group_read: ((ids: { string }) -> ())?,
	-- How many chats clearing a group puts away, and whether its main one stays; the group goes with them.
	clears: ((group: string) -> (number, boolean))?,
	on_clear: ((group: string) -> ())?,
	on_clear_settled: ((ids: { string }) -> ())?,
	on_settle: ((ids: { string }, settled: boolean) -> ())?,
	-- The rest of a lead's chats, where they are all listed.
	on_threads: ((id: string) -> ())?,
	unseen: (() -> boolean)?,
	on_mark_read: (() -> ())?,
	drafts: (() -> { { id: string, target: string, prompt: string, open: boolean } })?,
	on_draft: ((id: string) -> ())?,
	on_discard_draft: ((id: string) -> ())?,
	-- What the list is of, its first word ("Chats"), and what stands beside it.
	title: (() -> string)?,
	head: Node?,
	peek: (() -> boolean)?,
	can_place: ((what: string) -> boolean)?,
	on_rename_lost: ((id: string) -> ())?,
	dim: (() -> string?)?,
	-- This device's name: first among the devices, a laptop (the rest are
	-- remote).
	here: Live<string?>?,
	-- A device's look by its name (ds/device_mark's): another's marks its
	-- chats' tiles and its group's header; this one's, its header only.
	device_look: ((name: string) -> DeviceMark.Look?)?,
	collapsed: State<boolean>,
	limit: (() -> number)?,
	direct: (() -> boolean)?,
	loading: (() -> boolean)?,
	island: boolean?,
	width: State<number>?,
	default_width: number?,
	shown: State<number>?,
	before: number?,
	on_reset: (() -> ())?,
	on_fold: ((folded: boolean) -> ())?,
	selected: State<string?>,
	pinned: Live<{ Session }>?,
	card: boolean?,
	-- Where a card's left edge stands from the window's left (5, the window's gap).
	card_x: number?,
	card_bg: (() -> string)?,
	-- No New chat row at the top: a door to it stands elsewhere (the app rail).
	no_new_row: boolean?,
	projects: Live<{ Project }>,
	user: Live<User>?,
	top: (number | () -> number)?,
	on_new: ((project: string?, device: string?, group: string?) -> ())?,
	pages: State<{ any }>?,
	on_page: ((page: any) -> ())?,
	-- The Activity view: on, one list of what needs you (each session by its
	-- `rank`, those on a `shelf` left out), pinned above it, and at its foot
	-- its shelves, folded until opened: Working, Asleep (as the sessions say)
	-- and Archived (`archived`). How it groups, sorts and sections stands
	-- aside meanwhile.
	activity: State<boolean>?,
	-- You, at its foot, chosen (your profile), and whether your profile is
	-- open (the row shows chosen).
	on_user: (() -> ())?,
	user_open: (() -> boolean)?,
	on_settings: (() -> ())?,
	settings_open: (() -> boolean)?,
	offset: State<number>?,
	folded: State<{ [string]: boolean }>?,
	expanded: State<{ [string]: boolean }>?,
	order: State<{ string }>?,
	jump_hints: (() -> boolean)?,
	archived: Live<{ Session }>?,
	known: Live<{ Project }>?,
	on_unarchive: ((id: string) -> ())?,
	renaming_session: State<string?>?,
	on_rename: ((id: string, title: string) -> ())?,
	on_card: ((card: { id: string, x: number, y: number, w: number, h: number }?) -> ())?,
	narrowed: (() -> boolean)?,
	notice: Node?,
	tip: Node?,
	menu: ((id: string) -> { ContextMenu.Entry }?)?,
	marked: State<{ [string]: boolean }>?,
	menu_many: ((ids: { string }) -> { ContextMenu.Entry }?)?,
	project_menu: ((id: string) -> { ContextMenu.Entry }?)?,
}

local WIDE, PAD, SLOT = 272, 8, 30
-- A chat's row; one under its lead; a lead with something live under it; a label over loose rows.
local ROW, KID, LEAD, LABEL, DROP = 32, 28, 50, 28, 32
-- A group's block: how round, how far its rows sit in from its sides, its foot, and what parts it from the next.
local BLOCK_R, BLOCK_IN, BLOCK_FOOT, BLOCK_GAP = 11, 4, 4, 8
local KID_IN, KID_STEM = 23, 15
local KIDS_FIRST = 4
local OPENED = "^opened:(.+)$"
local function dark(): boolean
	return string.find(ui.theme.kind(), "dark", 1, true) ~= nil
end
-- How far it resizes (Zeron's: 242 to 400).
local MIN_W, MAX_W = 242, 400
local FOLD_AT, FOLD_BACK, FOLD_SHIFT = 2 / 3, 8, 8
local function pulled_in(node: Node, on: boolean, fold: any, limit: (() -> number)?, peeking: () -> boolean): Node
	if not on then
		return node
	end
	local function left(): number
		if fold.shut:get() then
			return if peeking() then 1 else 0
		end
		local least = if limit then math.min(MIN_W, limit()) else MIN_W
		return math.clamp(1 + fold.pull:get() / (least * (1 - FOLD_AT)), 0, 1)
	end
	return ui.div {
		h_full = true,
		opacity = left,
		x = function(): number
			return (left() - 1) * FOLD_SHIFT
		end,
		node,
	}
end
-- A section's title (Pinned, yours, the groups'): a short row over its
-- sessions.
local TITLE = 24
local HEAD = 32
-- How far an icon beside a name sits from its line's middle (down;
-- negative, up). An icon is taller than a name's capitals, so centred it
-- hangs below the baseline and reads low: it sits half a point up.
local OPTICAL = -0.5
local FLY_ROW = WIDE - PAD * 2
local UNKNOWN = "Unknown device"
local FLY_ROOM = 400
local SLIDE = { duration = 260, ease = "out(3)" }
local FADE = { duration = 160 }
-- Rows moving aside for a dragged one, and closing up after it (Zeron's
-- TAB_SLIDE: 150 ms, easing out).
local DRAG_SLIDE = motion.DRAG_SLIDE
-- How many of a group's sessions show before "Show N more" (the session
-- open, and with `keep_active` those in a state, showing past them).
local GROUP_FIRST = 5

local URGENCY: { [string]: number } = {
	approval = 1,
	input = 2,
	failed = 3,
	limited = 4,
	working = 5,
	waiting = 6,
	connecting = 7,
	plan = 8,
	woke = 9,
	done = 10,
}

type Sessions = { Session } | () -> { Session }
local function listed(sessions: Sessions): { Session }
	return if type(sessions) == "function" then sessions() else sessions
end

local function pressing(sessions: { Session }): status.Kind?
	local best: status.Kind? = nil
	for _, s in sessions do
		if s.status and (best == nil or URGENCY[s.status] < URGENCY[best :: string]) then
			best = s.status
		end
	end
	return best
end

-- Nothing to put away yet: it runs, or waits on you or on time.
local LIVE: { [string]: boolean } = { working = true, connecting = true, waiting = true, input = true, approval = true, plan = true, limited = true }
local function is_live(s: Session): boolean
	return s.status ~= nil and LIVE[s.status] == true
end
type Sum = { asks: number, failed: number, working: number, done: number }
local function tally(all: { Session }, into: Sum?, inner: boolean?): Sum
	local out = into or { asks = 0, failed = 0, working = 0, done = 0 }
	for _, s in all do
		local st = s.status
		if st == "input" or st == "approval" then
			out.asks += 1
		elseif st == "failed" then
			if not s.settled then
				out.failed += 1
			end
		elseif not inner and st == "working" then
			out.working += 1
		elseif not inner and st == "done" and not s.settled then
			out.done += 1
		end
	end
	return out
end
local function stirs(kin: { Session }?): boolean
	for _, s in kin or {} do
		local st = s.status
		if st == "working" or st == "input" or st == "approval" or st == "failed" then
			return true
		end
	end
	return false
end

local function list_gap(): number
	return (ui.theme.get("zeron.list.sidebar_gap") :: number?) or 1
end
local function words_inset(): number
	return (ui.theme.get("space.2") :: number?) or 8
end


-- A row's ink as it comes and goes, while its room and its travel take motion.LIST.
local COME, GO = 150, 120
local DWELL, WARM = 150, 400
local QUIET = { bg = "$zeron.secondary.bg", ink = "$text.secondary" }
local UNIT: { [string]: number } = { m = 60, h = 3600, d = 86400, w = 604800 }
local SHELF_FIRST, SHELF_MORE = 10, 25
local EMPTIES = "::empty_projects"
local NONE = 0.001
local SCROLL_BAND, SCROLL_MAX = 48, 12
local REGROUP: PresenceOptions = {
	w_full = true,
	grow = 1,
	min_h = 0,
	enter = { opacity = { 0, 1 }, duration = COME },
	exit = { opacity = 0, duration = GO },
}
local ORGANIZE: { { value: Organize, label: string, icon: Icon.Name } } = {
	{ value = "project", label = "ds.sidebar.view.by_project", icon = "folder" },
	{ value = "device", label = "ds.sidebar.view.by_device", icon = "laptop" },
	{ value = "none", label = "ds.sidebar.view.none", icon = "list" },
}
local SORT: { { value: Sort, label: string, icon: Icon.Name } } = {
	{ value = "updated", label = "ds.sidebar.view.last_updated", icon = "clock-circle" },
	{ value = "created", label = "ds.sidebar.view.created", icon = "calendar" },
}
local line = SessionRow.line
local label = SessionRow.label
local hint = SessionRow.hint

type Index = {
	projects: { Project },
	project_of: { [string]: Project },
	by_project: { [string]: Project },
	by_id: { [string]: Session },
	archived: { [string]: Session },
	pinned_ids: { string },
	everything: { Session },
	devices: { string },
	here: string?,
}
type Drag = { id: string, list: string, index: number, h: number }
type Over = { list: string, index: number }
type Row = {
	lead: Node?,
	words: Node,
	name: string | () -> string,
	h: (() -> number)?,
	leads: (() -> boolean)?,
	indent: (() -> number)?,
	wide: boolean?,
	-- Room kept beside it at its end, in points (the foot's settings
	-- button): its wash stops short of it.
	less: (number | () -> number)?,
	selected: (() -> boolean)?,
	current: (() -> boolean)?,
	hovered: State<boolean>?,
	on_click: ((e: ClickEvent) -> ())?,
	class: string?,
	provide: { [string]: any }?,
	ref: Ref?,
	on_press: ((e: PointerEvent) -> ())?,
}
-- (In the sidebar's list, `list_now`, `kid` (under its lead) and `kin` (the
-- chats under it) follow the row as it moves, the row staying itself.)
type Place = { wide: boolean?, on_pick: (() -> ())?, list: string?, list_now: (() -> string)?, at: (() -> number)?, kid: (() -> boolean)?, kin: (() -> { Session }?)? }
type Group = {
	key: string,
	name: string | () -> string,
	tile: (hidden: () -> boolean, sessions: Sessions?) -> Node,
	sessions: Sessions,
	new_in: boolean?,
	project: string?,
	device: string?,
	project_name: string?,
	shows_tile: (() -> boolean)?,
	-- What follows its name, quieter (a device's "· offline").
	aside: (() -> string)?,
	children: { Group }?,
	empty: boolean?,
	unused: boolean?,
}
-- (`css`: motion.LIST's curve, for rows taking new places; else easing out.)
type Anim = { from: number, to: number, at: number, dur: number, delay: number, on_done: (() -> ())?, css: boolean?, drag: boolean? }
type Fold = { key: string, is_open: () -> boolean, write: (boolean) -> (), h: Anim, o: Anim, present: boolean }
type Gap = { list: string, index: number, h: number, a: Anim, closing: boolean }
type Item = {
	kind: string,
	key: string,
	place: string,
	chain: { Fold },
	base: () -> number,
	s: Session?,
	by: Organize?,
	list: string?,
	index: number?,
	-- The block it is in (a group's, by its key); under a lead (`kid`), the last there (`tail`); the chats under it (`kin`).
	block: string?,
	kid: boolean?,
	tail: boolean?,
	kin: { Session }?,
	g: Group?,
	sec: Section?,
	n: number?,
	title: string?,
	text: string?,
	fold: (() -> Fold)?,
	open: State<boolean>?,
	gap: Gap?,
	grow: Anim?,
	leaving: boolean?,
	pkey: string?,
	gs: { Group }?,
	mark_read: boolean?,
	clears: boolean?,
	page: State<number>?,
	-- What a header counts and acts on: the chats standing in its group.
	own: { Session }?,
	inner: boolean?,
	draft: { id: string, target: string, prompt: string, open: boolean }?,
}
type Shape = { items: { Item }, at: { [string]: number }, counts: { [string]: number } }

local function eased(f: () -> number, how: any): any
	return motion.tween(ui.computed(f), how)
end

local function full_order(v: any): { string }
	local out = SessionRow.levels(v)
	for _, l in { "project", "device" } do
		if not table.find(out, l) then
			table.insert(out, l)
		end
	end
	return out
end

local function follow<T>(v: Live<T>?, empty: T): T
	if v == nil then
		return empty
	elseif type(v) == "function" then
		return (v :: any)()
	elseif type(v) == "userdata" or (type(v) == "table" and getmetatable(v :: any) ~= nil) then
		return (v :: any):get()
	end
	return v :: any
end

local function placed_in(p: Places): { [string]: string }
	local at: { [string]: string } = {}
	for _, id in p.pinned do
		at[id] = "pinned"
	end
	for _, sec in p.sections do
		for _, id in sec.sessions do
			at[id] = sec.id
		end
	end
	return at
end

local function edge_fades(offset: State<number>, over: () -> number, depth: number?): () -> { number }
	local d = depth or 12
	return function(): { number }
		local o = offset:get()
		return { math.min(o, d), math.min(math.max(0, over() - o), d) }
	end
end

local function fades(props: ContainerProps, shown: () -> boolean): ContainerProps
	local el: Element? = nil
	local was = shown()
	ui.effect(function()
		local on = shown()
		if on == was then
			return
		end
		was = on
		if el then
			local opacity: Tween = { to = if on then 1 else 0, duration = if on then COME else GO }
			anime.animate(el, { opacity = opacity })
		end
	end)
	props.opacity = if was then 1 else 0
	props.on_mount = function(e: Element)
		el = e
	end
	return props
end

local function age_at(s: Session, made: boolean?, now: number): number
	local t = if made then s.created or s.time else s.time
	if type(t) == "number" then
		return now - t
	elseif type(t) == "string" then
		local n, unit = string.match(t, "^(%d+)(%a)$")
		local count = if n then tonumber(n) else nil
		local scale = if unit then UNIT[unit] else nil
		if count and scale then
			return count * scale
		end
		return if t == "now" then 0 else math.huge
	end
	return math.huge
end

local function named(key: string, name: string): string
	if key == "all" then
		return locale.s("ds.sidebar.sessions")
	elseif key == `device:{UNKNOWN}` or string.sub(key, -#`/device:{UNKNOWN}`) == `/device:{UNKNOWN}` then
		return locale.s("ds.sidebar.unknown_device")
	end
	return name
end

local function value(a: Anim, t: number): number
	if a.dur <= 0 then
		return a.to
	end
	local p = math.clamp((t - a.at - a.delay) / a.dur, 0, 1)
	p = if a.css then motion.bezier(p, 0.2, 0.8, 0.2, 1) elseif a.drag then motion.bezier(p, 0, 0, 0.58, 1) else 1 - (1 - p) ^ 3
	return a.from + (a.to - a.from) * p
end

local function still(v: number): Anim
	return { from = v, to = v, at = 0, dur = 0, delay = 0 }
end

local function row_ink(it: Item, t: number): number
	local o = if it.grow then value(it.grow, t) else 1
	for _, f in it.chain do
		o *= value(f.o, t)
	end
	return o
end

local function drop_here(key: string): Node
	return ui.row {
		w_full = true,
		h = DROP,
		shrink = 0,
		px = ui.raw(10, "under its group's name"),
		items = "center",
		ui.text { locale.t(key), text_size = "$font.size.sm", color = "$text.tertiary" },
	}
end

local function menu_item(icon: Icon.Name, name: string, pick: () -> (), danger: boolean?, shortcut: string?): Node
	return Menu.Row { icon = icon, label = name, danger = danger, shortcut = shortcut, role = "menuitem", on_click = pick }
end

-- (The menu is built as it opens: its words, read then, are the locale's.
-- Each row's `label` its message's key.)
-- (`off`: out of reach, as what Activity stands aside from is while it's on.)
local function menu_row(icon: Icon.Name, name: string, on: () -> boolean, pick: () -> (), off: boolean?): Node
	return Menu.Row { icon = icon, label = name, checked = on, on_click = pick, disabled = off }
end

local function laid_h(h: number?): number
	local x = h or 0
	return if x > 0 then x else 1
end

return ui.component(function(props: Props): Node
	local collapsed = props.collapsed
	local is_island = props.island == true
	local im = island.metrics()
	local function railed(): boolean
		return is_island
	end
	local wide = props.width or ui.use_state(WIDE)
	local limit = props.limit
	local function room(): number
		return if limit then math.min(wide:get(), limit()) else wide:get()
	end
	local function room_now(): number
		return if limit then math.min(wide:peek(), limit()) else wide:peek()
	end
	local before = props.before or 0
	local function target(): number
		if collapsed:get() then
			return 0
		end
		return room() + before
	end
	local shown_w = ui.use_state(target())
	local function card_w(): number
		return math.max(shown_w:get() - before, 0)
	end
	local resize = {
		active = false,
		dragging = ui.use_state(false),
		over = ui.use_state(false),
		from_x = 0,
		from_w = 0,
		kept = 0,
		pull = ui.use_state(0),
		shut = ui.use_state(false),
		settling = nil :: any,
		-- Its edge's drag: a bounce past its least or most, added to its width.
		drag = seam.drag(),
	}
	do
		local easing: any = nil
		local steps = 0
		local was_folded = collapsed:peek()
		local base = shown_w:peek()
		local step = ui.use_state(0)
		ui.effect(function()
			local to = target()
			local folded_now = collapsed:get()
			local turned = folded_now ~= was_folded
			local showing = base + step:peek() + (if was_folded then 0 else resize.pull:peek())
			was_folded = folded_now
			if turned and resize.active and folded_now ~= resize.shut:peek() then
				resize.active = false
				resize.dragging:set(false)
				edge_held:set(false)
				resize.drag.release()
			end
			-- (Asked every time, so the caller's answer follows what moved.)
			local direct = props.direct ~= nil and props.direct()
			if to == base then
				return
			end
			if turned or not (resize.active or direct) then
				base = to
				if easing then
					easing:cancel()
					easing = nil
				end
				if folded_now then
					if resize.settling then
						resize.settling:cancel()
						resize.settling = nil
					end
					resize.pull:set(0)
				else
					resize.shut:set(false)
				end
				step:set(showing - to - resize.pull:peek())
				local params = motion.column(step:peek(), 0)
				steps += 1
				local this = steps
				params.onComplete = function()
					if steps == this then
						easing = nil
					end
				end
				easing = anime.animate(step, params)
			else
				base = to
			end
			shown_w:set(math.max(base + step:peek() + resize.drag.nudge:peek() + resize.pull:peek(), 0))
		end)
		ui.effect(function()
			local w = math.max(base + step:get() + resize.drag.nudge:get() + resize.pull:get(), 0)
			if shown_w:peek() ~= w then
				shown_w:set(w)
			end
		end)
	end
	if props.shown then
		local told = props.shown
		ui.effect(function()
			local w = shown_w:get()
			if told:peek() ~= w then
				told:set(w)
			end
		end)
	end
	local selected = props.selected
	-- The sessions picked out together (⇧-clicked), where the caller keeps
	-- them; what can be picked, in the order the list shows it; and where the
	-- picking began, the end every ⇧-click keeps.
	local mark: {
		state: State<{ [string]: boolean }>?,
		is: (string) -> boolean,
		any: () -> boolean,
		clear: () -> (),
		through: (string, boolean?) -> (),
		toggle: (string) -> (),
		pickable: { string },
	}
	do
		local marked = props.marked
		local anchor: string? = nil
		local box = {
			state = marked,
			pickable = {} :: { string },
			is = function(id: string): boolean
				return marked ~= nil and marked:get()[id] == true
			end,
			any = function(): boolean
				return marked ~= nil and next(marked:get()) ~= nil
			end,
			clear = function()
				if marked and next(marked:peek()) ~= nil then
					marked:set({})
				end
			end,
			through = function(id: string, keep: boolean?) end,
			toggle = function(id: string) end,
		}
		-- ⇧-click marks the run from the anchor to `id` alone; with ⌘ (Ctrl
		-- elsewhere) held too it adds the run to what's marked, the anchor
		-- staying, as a file manager's.
		box.through = function(id: string, keep: boolean?)
			local pickable = box.pickable
			local to = table.find(pickable, id)
			if not marked or not to then
				return
			end
			-- (Not in the list, a new chat's or one folded away: from here.)
			local from = if next(marked:peek()) ~= nil then anchor else selected:peek()
			local at = (if from then table.find(pickable, from) else nil) or to
			anchor = pickable[at]
			local through: { [string]: boolean } = if keep then table.clone(marked:peek()) else {}
			for i = math.min(at, to), math.max(at, to) do
				through[pickable[i]] = true
			end
			marked:set(through)
		end
		-- ⌘-click (Ctrl elsewhere) adds one session or takes it away, the
		-- open one counted in when nothing is yet; a later ⇧-click runs from
		-- it, as a file manager's.
		box.toggle = function(id: string)
			if not marked or not table.find(box.pickable, id) then
				return
			end
			local now = table.clone(marked:peek())
			if next(now) == nil then
				local open = selected:peek()
				if open and table.find(box.pickable, open) then
					now[open] = true
				end
			end
			now[id] = if now[id] then nil else true
			anchor = id
			marked:set(now)
		end
		mark = box
	end
	local shown_wide = eased(function(): number
		return if collapsed:get() then 0 else 1
	end, FADE)
	local organize: State<any> = props.organize or ui.use_state({ "project" } :: any)
	local organize_order: State<{ string }> = props.organize_order or ui.use_state({ "project", "device" })
	ui.effect(function()
		local on = SessionRow.levels(organize:get())
		if #on == 2 then
			local order = full_order(organize_order:peek())
			if order[1] ~= on[1] then
				organize_order:set(on)
			end
		end
	end)
	-- Its grouping as a key ("project>device"; "none"), followed or read.
	local inbox: State<boolean> = props.inbox or ui.use_state(false)
	local active_first: State<boolean> = props.active_first or ui.use_state(false)
	local function by_now(): Organize
		return if inbox:get() then "inbox" else SessionRow.organize_key(organize:get())
	end
	local function by_peek(): Organize
		return if inbox:peek() then "inbox" else SessionRow.organize_key(organize:peek())
	end
	local function act_now(): boolean
		return props.activity ~= nil and props.activity:get() == true
	end
	local function act_peek(): boolean
		return props.activity ~= nil and props.activity:peek() == true
	end
	local details: Details = props.details or {}
	local sort: State<Sort> = props.sort or ui.use_state("updated" :: Sort)
	local index = ui.computed(function(): Index
		local projects = follow(props.projects, {} :: { Project })
		local here: string? = follow(props.here, nil :: string?)
		local out: Index = { projects = projects, project_of = {}, by_project = {}, by_id = {}, archived = {}, pinned_ids = {}, everything = {}, devices = {}, here = here }
		for _, p in follow(props.known, {} :: { Project }) do
			out.by_project[p.id] = p
		end
		for _, s in follow(props.archived, {} :: { Session }) do
			out.archived[s.id] = s
		end
		for _, p in projects do
			out.by_project[p.id] = p
			for _, s in p.sessions do
				out.project_of[s.id] = p
				out.by_id[s.id] = s
				table.insert(out.everything, s)
			end
		end
		for _, s in follow(props.pinned, {} :: { Session }) do
			out.by_id[s.id] = s
			table.insert(out.pinned_ids, s.id)
		end
		local seen: { [string]: boolean } = {}
		if here then
			for _, s in out.everything do
				if s.device == here then
					table.insert(out.devices, here)
					seen[here] = true
					break
				end
			end
		end
		for _, s in out.everything do
			local d = s.device or UNKNOWN
			if not seen[d] then
				seen[d] = true
				table.insert(out.devices, d)
			end
		end
		return out
	end)
	local function project_of(id: string): Project?
		local all = index:get()
		local stored = all.archived[id]
		return all.project_of[id] or (if stored and stored.project then all.by_project[stored.project] else nil)
	end
	local function look(p: Project): (() -> string?, () -> string?, () -> string?)
		local function now(): Project
			return index:get().by_project[p.id] or p
		end
		return function(): string?
			return now().hue
		end, function(): string?
			return now().src
		end, function(): string?
			return now().emoji
		end
	end
	local places: State<Places>
	places = props.places or ui.use_state({ pinned = index:peek().pinned_ids, sections = {} } :: Places)
	local function sessions_of(ids: { string }): { Session }
		local out: { Session } = {}
		local by_id = index:get().by_id
		for _, id in ids do
			local s = by_id[id]
			if s then
				table.insert(out, s)
			end
		end
		return out
	end
	-- Who stands under whom, and where the rest stand. A chat another one opened or handed work to (its lead, or the
	-- engine's own "opened:<chat>" group) is under that chat's row, wherever that stands, unless it was put in a group
	-- by hand; "opened:<chat>" is a group on screen only once that chat is gone.
	type Family = { kids: { [string]: { Session } }, lead_of: { [string]: string }, placed: { [string]: string }, pinned: { string }, groups: { Section } }
	local family = ui.computed(function(): Family
		local ix, p = index:get(), places:get()
		local by_id = ix.by_id
		local at = placed_in(p)
		local over: { [string]: string } = {}
		local out: Family = { kids = {}, lead_of = {}, placed = {}, pinned = table.clone(p.pinned), groups = {} }
		for _, sec in p.sections do
			local head = string.match(sec.id, OPENED)
			if head and by_id[head] then
				for _, id in sec.sessions do
					if id ~= head then
						over[id] = head
					end
				end
				if sec.pinned and at[head] == sec.id then
					table.insert(out.pinned, head)
				end
			else
				table.insert(out.groups, sec)
			end
		end
		for _, s in ix.everything do
			local lead = s.lead
			if lead and lead ~= s.id and by_id[lead] and not over[s.id] and (at[s.id] == nil or string.match(at[s.id], OPENED)) then
				over[s.id] = lead
			end
		end
		local function root(id: string): string
			local seen: { [string]: boolean } = {}
			while over[id] and not seen[id] do
				seen[id] = true
				id = over[id]
			end
			return id
		end
		for id, list in at do
			local head = string.match(list, OPENED)
			if not head or not by_id[head] then
				out.placed[id] = list
			end
		end
		for _, id in out.pinned do
			out.placed[id] = "pinned"
		end
		for _, s in ix.everything do
			local lead = root(s.id)
			if lead ~= s.id then
				out.kids[lead] = out.kids[lead] or {}
				table.insert(out.kids[lead], s)
				out.lead_of[s.id] = lead
				out.placed[s.id] = "under"
			end
		end
		return out
	end)
	local function place(id: string, list: string?, nth: number?)
		local p = places:peek()
		local by_id = index:peek().by_id
		local function without(ids: { string }): { string }
			local out: { string } = {}
			for _, other in ids do
				if other ~= id then
					table.insert(out, other)
				end
			end
			return out
		end
		-- (`nth`: among those the list shows, where those marked done are last.)
		local function into(ids: { string }): { string }
			local out: { string } = {}
			local done: { string } = {}
			for _, other in ids do
				local s = by_id[other]
				table.insert(if s and s.settled then done else out, other)
			end
			for _, other in done do
				table.insert(out, other)
			end
			local left = nth or math.huge
			for i, other in out do
				if by_id[other] then
					left -= 1
					if left <= 0 then
						table.insert(out, i, id)
						return out
					end
				end
			end
			table.insert(out, id)
			return out
		end
		local was_pinned = table.find(p.pinned, id) ~= nil
		local pinned = without(p.pinned)
		if list == "pinned" then
			pinned = into(pinned)
		end
		local sections: { Section } = {}
		for _, sec in p.sections do
			local ids = without(sec.sessions)
			if list == sec.id then
				ids = into(ids)
			end
			table.insert(sections, { id = sec.id, name = sec.name, sessions = ids, pinned = (sec.pinned and string.match(sec.id, OPENED) ~= id) or (list == sec.id and was_pinned) })
		end
		places:set({ pinned = pinned, sections = sections })
	end
	local function sections_edit(edit: ({ Section }) -> { Section })
		local p = places:peek()
		local copy: { Section } = {}
		for _, sec in p.sections do
			table.insert(copy, { id = sec.id, name = sec.name, sessions = table.clone(sec.sessions), pinned = sec.pinned })
		end
		places:set({ pinned = p.pinned, sections = edit(copy) })
	end
	local dnd: any = {
		drag = ui.use_state(nil :: Drag?),
		over = ui.use_state(nil :: Over?),
		grab_dy = 0,
		drag_y = nil :: number?,
		held = ui.use_state(false),
		zone = nil :: Fold?,
		gaps = {} :: { Gap },
		leaving = still(0),
		gaps_shape = ui.use_state(0),
		slides = {} :: { [string]: Anim },
		slid = ui.use_state(0),
		starting = nil :: Drag?,
	}
	type Lift = { x: number, y: number, gx: number, gy: number, col: number, top: number, w: number, edge: number }
	type Home = { id: string, title: string, x0: number, y0: number, x1: number, y1: number, w: number, h: number }
	local ghost = { lift = ui.use_state(nil :: Lift?), home = ui.use_state(nil :: Home?), t = ui.use_state(0), open = ui.use_state(false) }
	-- (Groups made here since: listed though empty and the list narrowed.)
	local fresh: { [string]: boolean } = {}
	-- A group being renamed in its header (just made, or "Rename" chosen).
	local group_renaming = ui.use_state(nil :: string?)
	-- (The session being renamed in its row: the caller's, else its own.)
	local session_renaming: State<string?> = props.renaming_session or ui.use_state(nil :: string?)
	local folded = props.folded or ui.use_state({} :: { [string]: boolean })
	local expanded = props.expanded or ui.use_state({} :: { [string]: boolean })
	local keep_active: State<boolean> = details.keep_active or ui.use_state(false)
	local slots = ui.use_state({} :: { [string]: number })
	local function hinting(): boolean
		return props.jump_hints ~= nil and props.jump_hints() and not railed()
	end
	local function row_h(kin: { Session }?, kid: boolean?): number
		if kid then
			return KID
		end
		return if stirs(kin) then LEAD else ROW
	end
	local list_offset = props.offset or ui.use_state(0)
	local list_view = ui.ref()
	-- (Its height, kept: asked of the ref while the rows are worked out, it would run them again inside themselves.)
	local view_h = 0
	ui.effect(function()
		view_h = list_view.height or 0
	end)

	local flyout: { state: (State<boolean>) -> State<boolean>, toggle: (State<boolean>) -> () }
	do
		local list: { State<boolean> } = {}
		local function show(open: State<boolean>)
			for _, other in list do
				if other ~= open then
					other:set(false)
				end
			end
			open:set(true)
		end
		flyout = {
			state = function(hovered: State<boolean>): State<boolean>
				local open = ui.use_state(false)
				table.insert(list, open)
				ui.effect(function()
					if not open:get() then
						hovered:set(false)
					end
				end)
				return open
			end,
			toggle = function(open: State<boolean>)
				if open:peek() then
					open:set(false)
				else
					show(open)
				end
			end,
		}
	end

	local function row(r: Row): Node
		local hovered = r.hovered or ui.use_state(false)
		local function less(): number
			local l = r.less
			return if type(l) == "function" then l() else l or 0
		end
		local is_selected = r.selected
		local function narrow(): boolean
			return not r.wide and railed()
		end
		local function indent(): number
			return if r.indent then r.indent() else 0
		end
		local function width(): number
			if r.wide then
				return FLY_ROW
			elseif railed() then
				return im.control
			end
			return room() - PAD * 2 - less()
		end
		local height = if railed() and not r.wide then im.control elseif r.h then eased(r.h, SLIDE) else SLOT
		local slot = if railed() and not r.wide then im.control else SLOT
		local leads = r.leads
		local function slot_w(): number
			if leads and not leads() then
				return words_inset()
			end
			return slot
		end
		local function words(): Node?
			if railed() and not r.wide then
				return nil
			end
			local box: ContainerProps = {
				w = function(): number
					return (if r.wide then FLY_ROW else room() - PAD * 2 - indent() - less()) - slot_w()
				end,
				h_full = true,
				shrink = 0,
				r.words,
			}
			if not r.wide then
				fades(box, function(): boolean
					return not narrow()
				end)
			end
			return ui.div(box)
		end
		local content = {
			ui.div {
				w = if leads then eased(slot_w, SLIDE) else slot,
				h = slot,
				shrink = 0,
				items = "center",
				justify = "center",
				overflow = if leads then "hidden" else nil,
				color = "$text.secondary",
				ui.div {
					y = if railed() and not r.wide then 0 else OPTICAL,
					if leads
						then ui.div(fades({ r.lead }, leads))
						else r.lead,
				},
			},
			words(),
		}
		if r.indent then
			table.insert(content, 1, ui.div {
				w = function(): number
					return indent()
				end,
				hidden = function(): boolean
					return indent() <= 0
				end,
				shrink = 0,
			})
		end
		local body: Node
		if r.wide then
			body = ui.row {
				label = r.name,
				w = width,
				h = height,
				shrink = 0,
				items = "start",
				overflow = "hidden",
				rounded = "$radius.sm",
				cursor = "pointer",
				bg = function()
					if is_selected and is_selected() then
						return "$zeron.menu.selected"
					end
					return if hovered:get() then "$hover" else "#00000000"
				end,
				active = { bg = "$pressed" },
				on_hover = function(inside: boolean)
					hovered:set(inside)
				end,
				on_click = r.on_click,
				table.unpack(content),
			}
		else
			body = Surface {
				depth = "flat",
				selected = function(): boolean
					return is_selected ~= nil and is_selected()
				end,
				current = r.current,

				on_click = r.on_click,
				on_hover = function(inside: boolean)
					hovered:set(inside)
				end,
				label = r.name,
				w = width,
				h = height,
				shrink = 0,
				border = 0,
				rounded = if railed() then "$radius.md" else nil,
				overflow = if railed() then "visible" else "hidden",
				ui.row {
					w = function(): number
						return if railed() then im.control else room() - PAD * 2 - less()
					end,
					h_full = true,
					shrink = 0,
					items = "start",
					table.unpack(content),
				},
			}
		end
		local function tip(name: string): Node
			return ui.div {
				absolute = true,
				left = 0,
				top = 0,
				w = SLOT,
				h = SLOT,
				tooltip = name,
				tooltip_delay = 150,
				pointer_events = "none",
			}
		end
		local name = r.name
		return ui.div {
			class = r.class,
			provide = r.provide,
			relative = true,
			shrink = 0,
			ref = r.ref,
			on_press = r.on_press,
			body,
			ui.show(narrow, if type(name) == "function" then ui.presence(name, tip) else tip(name)),
		}
	end

	local function now_of(s: Session): () -> Session
		local last = s
		local row = ui.computed(function(): Session
			local all = index:get()
			last = all.by_id[s.id] or all.archived[s.id] or last
			return last
		end)
		return function(): Session
			return row:get()
		end
	end
	local function agent(s: Session, strong: () -> boolean, cur: (() -> Session)?): Node
		return SessionRow.mark(cur or now_of(s), strong)
	end
	local function session_glyph(s: Session, strong: () -> boolean, row: (() -> Session)?): Node
		local cur = row or now_of(s)
		return ui.div {
			ui.show(
				function(): boolean
					return railed() and cur().status ~= nil
				end,
				ui.presence(function(): string
					return cur().status or "working"
				end, function(kind: string): Node
					return SessionRow.glyph(kind :: status.Kind, cur())
				end)
			),
			ui.show(function(): boolean
				return not railed() or cur().status == nil
			end, agent(s, strong, cur)),
		}
	end

	-- A session's card (Zeron's hover card, shell/session_hover_card.rs):
	-- the pointer resting on a row 550 ms, the caller shows its card beside
	-- it (`on_card`, told the row's box; nil, none); within 400 ms of one
	-- going, the next shows at once. A press, a scroll or a rename puts it
	-- away (and the next waits its full rest); on the rail, in a flyout,
	-- none.
	local card: { hide: (boolean?) -> (), rest: (string, Ref) -> (), leave: (string) -> () }
	do
		local shown: string? = nil
		local waiting: string? = nil
		local cancel: (() -> ())? = nil
		local gone_at = -math.huge
		local function hide(cold: boolean?)
			if cancel then
				cancel()
				cancel = nil
			end
			waiting = nil
			if shown then
				shown = nil
				gone_at = if cold then -math.huge else ui.now()
				if props.on_card then
					props.on_card(nil)
				end
			elseif cold then
				gone_at = -math.huge
			end
		end
		local function rest(id: string, el: Ref)
			if not props.on_card or shown == id or waiting == id then
				return
			end
			if cancel then
				cancel()
				cancel = nil
			end
			local function show_now()
				cancel, waiting = nil, nil
				local box = el:peek()
				if session_renaming:peek() ~= nil or not box or box.x == nil then
					return
				end
				shown = id
				if props.on_card then
					props.on_card({ id = id, x = box.x or 0, y = box.y or 0, w = box.width or 0, h = box.height or 0 })
				end
			end
			if shown ~= nil or ui.now() - gone_at < WARM then
				show_now()
			else
				waiting = id
				cancel = ui.after(DWELL, show_now)
			end
		end
		local function leave(id: string)
			if waiting == id then
				hide()
			elseif shown == id then
				hide()
			end
		end
		ui.effect(function()
			list_offset:get()
			session_renaming:get()
			hide(true)
		end)
		card = { hide = hide, rest = rest, leave = leave }
	end

	local function chevron(open: () -> boolean): Node
		return ui.div {
			shrink = 0,
			w = 12,
			h = 12,
			color = "$text.tertiary",
			rotate = motion.tween(ui.computed(function(): number
				return if open() then 0 else -90
			end), motion.LIST),
			Icon { name = "lucide-chevron-down", size = 12 },
		}
	end
	local function head_action(icon: Icon.Name | () -> Icon.Name, tip: string | () -> string, pick: () -> (), off: (() -> boolean)?): Node
		return ui.div {
			role = "button",
			label = tip,
			tooltip = Tooltip.of(tip),
			w = 22,
			h = 22,
			items = "center",
			justify = "center",
			rounded = "$zeron.corner.6",
			cursor = "pointer",
			hover = { bg = "$hover", color = "$text.primary" },
			color = "$text.secondary",
			opacity = if off
				then function(): number
					return if off() then 0.3 else 1
				end
				else nil,
			on_click = pick,
			Icon { name = icon, size = 14 },
		}
	end
	local function head_word(icon: Icon.Name, key: string, pick: () -> ()): Node
		return ui.row {
			role = "button",
			label = locale.t(key),
			h = 22,
			shrink = 0,
			px = "$space.1",
			gap = "$space.1",
			items = "center",
			rounded = "$zeron.corner.6",
			cursor = "pointer",
			hover = { bg = "$hover", color = "$text.primary" },
			color = "$text.secondary",
			on_click = pick,
			Icon { name = icon, size = 13 },
			ui.text { locale.t(key), text_size = "$font.size.sm" },
		}
	end
	-- A row that only opens more: a word, under the names over it.
	local function quiet_row(class: string, says: () -> string, pick: () -> ()): Node
		return ui.row {
			class = class,
			role = "button",
			label = says,
			w_full = true,
			h = KID,
			shrink = 0,
			pl = ui.raw(32, "under the names, past their glyphs"),
			pr = "$space.2",
			items = "center",
			rounded = "$zeron.corner.8",
			cursor = "pointer",
			color = "$text.tertiary",
			hover = { bg = "$hover", color = "$text.primary" },
			on_click = pick,
			ui.text { says, text_size = "$font.size.sm" },
		}
	end
	type NameInput = { value: State<string>, label: string, size: string, start: () -> string, editing: () -> boolean, done: (keep: boolean) -> () }
	local function name_input(o: NameInput): Node
		return ui.input(EditorMenu.on({
			value = o.value,
			label = locale.t(o.label),
			placeholder = locale.t(o.label),
			grow = 1,
			min_w = 0,
			h = 20,
			px = 0,
			border = 0,
			bg = "#00000000",
			focus = { border = 0, outline = 0 },
			text_size = o.size,
			weight = "$font.weight.medium",
			color = "$text.primary",
			select_on_focus = true,
			on_key = function(e): boolean
				if e.key == "Enter" then
					o.done(true)
					return true
				elseif e.key == "Escape" then
					o.done(false)
					return true
				end
				return false
			end,
			on_blur = function()
				o.done(true)
			end,
			on_mount = function(el)
				o.value:set(o.start())
				-- (At once: the press that started it is over.)
				if el:focus() then
					return
				end
				local tries = 0
				local function take()
					if not o.editing() then
						return
					end
					tries += 1
					if not el:focus() and tries < 10 then
						ui.after(16, take)
					end
				end
				ui.after(16, take)
			end,
		}))
	end
	local kids_open: (id: string) -> boolean
	local kids_turn: (id: string) -> ()
	local function session_row(s: Session, place: Place?): Node
		local in_flyout = place ~= nil and place.wide == true
		-- Where it stands now: whether on the Archived shelf (Unarchive under
		-- the pointer, no drag). A row moved to another list (archived,
		-- brought back, dragged) keeps its node.
		local list_now = if place then place.list_now else nil
		local on_shelf = ui.computed(function(): boolean
			return (if list_now then list_now() elseif place then place.list else nil) == "archived"
		end)
		local on_pick = if place then place.on_pick else nil
		local hovered = ui.use_state(false)
		local function jump(): number?
			if in_flyout or not hinting() or on_shelf:get() then
				return nil
			end
			return slots:get()[s.id]
		end
		local card_ref = ui.ref()
		if not in_flyout then
			local was = false
			ui.effect(function()
				local on = hovered:get() and not railed()
				if on and not was then
					card.rest(s.id, card_ref)
				elseif was and not on then
					card.leave(s.id)
				end
				was = on
			end)
			ui.on_cleanup(function()
				card.leave(s.id)
			end)
		end
		local cur = now_of(s)
		local function kid(): boolean
			return place ~= nil and place.kid ~= nil and place.kid()
		end
		local function kin(): { Session }?
			return if place and place.kin then place.kin() else nil
		end
		local function is_selected(): boolean
			return selected:get() == s.id
		end
		-- (The chat open is under it, folded away: the lead is lit for it.)
		local function holds_open(): boolean
			local under = kin()
			local open_id = selected:get()
			if not under or not open_id or kids_open(s.id) then
				return false
			end
			for _, c in under do
				if c.id == open_id then
					return true
				end
			end
			return false
		end
		local function in_split_now(): boolean
			return in_split(s.id)
		end
		local function markable(): boolean
			return mark.state ~= nil and not in_flyout and not on_shelf:get()
		end
		local function picked(): boolean
			return markable() and mark.is(s.id)
		end
		local function strong(): boolean
			return cur().status ~= nil or is_selected() or in_split(s.id) or picked()
		end
		local function unsent(): boolean
			return cur().unsent == true and not is_selected()
		end
		local function second_member(): boolean
			return not is_selected() and in_split(s.id)
		end
		-- (Another device's look; its header says it when grouped by device.)
		local function away(): DeviceMark.Look?
			local c = cur()
			if not props.device_look or not c.device or c.device == index:get().here or SessionRow.groups_by(by_now(), "device") then
				return nil
			end
			return props.device_look(c.device)
		end
		local function editing(): boolean
			return not in_flyout and session_renaming:get() == s.id
		end
		local draft = ui.use_state(s.title)
		local function rename_done(keep: boolean)
			if session_renaming:peek() ~= s.id then
				return
			end
			session_renaming:set(nil)
			local v = string.match(draft:peek(), "^%s*(.-)%s*$") or ""
			if keep and v ~= "" and v ~= cur().title and props.on_rename then
				props.on_rename(s.id, v)
			end
		end
		local function title_of(size: string, weight: () -> string, ink: () -> string, opacity: (() -> number)?): Node
			return ui.row {
				-- `.session-title`: what plugins place beside.
				class = "session-title",
				grow = 1,
				min_w = 0,
				items = "center",
				ui.show(
					editing,
					name_input {
						value = draft,
						label = "ds.sidebar.session_name",
						size = size,
						start = function(): string
							return cur().title
						end,
						editing = function(): boolean
							return session_renaming:peek() == s.id
						end,
						done = rename_done,
					},
					ui.div {
						grow = 1,
						min_w = 0,
						opacity = opacity,
						FadeText {
							function(): string
								return cur().title
							end,
							grow = 1,
							text_size = size,
							weight = weight,
							color = ink,
						},
					}
				),
			}
		end
		local function jump_label(): Node
			return ui.div {
				class = "jump-hint",
				shrink = 0,
				items = "center",
				justify = "center",
				pointer_events = "none",
				hint(function(): string
					return ui.shortcut_text(`cmd+{jump() or ""}`)
				end),
			}
		end
		local function settled(): boolean
			return cur().settled == true and not is_live(cur())
		end
		-- Under way, it or a chat under it: nothing to mark done or put away.
		local function busy(): boolean
			if is_live(cur()) then
				return true
			end
			for _, c in kin() or {} do
				if is_live(c) then
					return true
				end
			end
			return false
		end
		local function actions(): Node
			local parts: { any } = { shrink = 0, h = 22, items = "center", gap = "$zeron.space.hair" }
			if on_shelf:get() then
				table.insert(parts, head_action("inbox", locale.s("ds.sidebar.unarchive"), function()
					if props.on_unarchive then
						props.on_unarchive(s.id)
					end
				end))
				return ui.row(parts)
			end
			if props.on_settle then
				local on_settle = props.on_settle
				table.insert(parts, head_action(function(): Icon.Name
					return if settled() then "lucide-undo-2" else "lucide-circle-check"
				end, function(): string
					return locale.s(if settled() then "ds.sidebar.not_done" else "ds.sidebar.mark_done")
				end, function()
					on_settle({ s.id }, not settled())
				end))
			end
			table.insert(parts, head_action("archive-minimalistic", locale.s("ds.sidebar.archive"), function()
				if props.on_archive then
					local ids = { s.id }
					for _, c in kin() or {} do
						table.insert(ids, c.id)
					end
					props.on_archive(ids)
				end
			end))
			return ui.row(parts)
		end
		local function state_word(kind: string): string
			local c = cur()
			if kind == "working" and c.work_label then
				return c.work_label
			elseif kind == "input" then
				return c.ask_label or locale.s("ds.sidebar.asking")
			end
			local k = status.KINDS[kind :: any]
			return if k then k.label else kind
		end
		-- The one glyph before its name: how it stands, else whose it is.
		local function slot_kind(): string
			local c = cur()
			if settled() then
				return "settled"
			elseif c.status == nil then
				return if (c.ring or 0) > 0 then "held" else "agent"
			end
			return if c.status == "input" and c.ask_icon then "goal" else c.status
		end
		local stood: string? = nil
		local function slot(): Node
			return ui.div {
				shrink = 0,
				w = 15,
				h = 15,
				items = "center",
				justify = "center",
				ui.presence(slot_kind, function(kind: string): Node
					local ended = stood == "working" or stood == "held"
					stood = kind
					if kind == "agent" then
						return ui.div { opacity = 0.8, SessionRow.mark(cur, function(): boolean
							return true
						end, 13) }
					elseif kind == "settled" then
						return ui.div { label = locale.s("ds.sidebar.settled_word"), color = "$text.tertiary", Icon { name = "lucide-check", size = 13 } }
					elseif kind == "held" then
						return ui.div { label = locale.s("ds.status.waiting"), SessionRow.glyph("waiting", cur()) }
					elseif kind == "goal" then
						return ui.div { label = state_word("input"), color = "$zeron.status.input", Icon { name = (cur().ask_icon or "status-input") :: any, size = 15 } }
					end
					return ui.div { label = state_word(kind), SessionRow.glyph(kind :: status.Kind, cur(), ended) }
				end),
			}
		end
		local function calls(): boolean
			local st = cur().status
			return not settled() and (st == "input" or st == "approval" or st == "done")
		end
		local function split_glyph(): Node
			return ui.show(in_split_now, ui.presence(function(): string
				local at = table.find(split_grouped:get(), s.id)
				return if at == 1 then "left" else "right"
			end, function(side: string): Node
				local tone = if is_selected() then "$accent" else "$text.tertiary"
				return ui.row {
					shrink = 0,
					w = 12,
					h = 10,
					rounded = window_look.corner(function(): any return ui.raw(2.5, "Zeron's split glyph") end),
					border = 1,
					border_color = tone,
					justify = if side == "right" then "end" else "start",
					ui.div { w = 5, h_full = true, bg = tone, opacity = 0.7 },
				}
			end))
		end
		local function has_kin(): boolean
			return kin() ~= nil
		end
		local function corner_kind(): string
			if jump() ~= nil then
				return "jump"
			elseif hovered:get() and not in_flyout and not kid() and not busy() then
				return "actions"
			end
			return if kid() or has_kin() then "none" else "time"
		end
		local function kin_count(): Node
			return ui.row {
				role = "button",
				label = function(): string
					return locale.s("ds.sidebar.kin", { n = #(kin() or {}) })
				end,
				shrink = 0,
				h = 22,
				px = "$space.1",
				mr = ui.raw(-4, "its count ends where a time does"),
				gap = ui.raw(3, "a count and its chevron"),
				items = "center",
				rounded = "$zeron.corner.6",
				cursor = "pointer",
				hover = { bg = "$hover" },
				on_click = function()
					kids_turn(s.id)
				end,
				ui.text {
					function(): string
						return tostring(#(kin() or {}))
					end,
					tabular = true,
					text_size = "$font.size.sm",
					color = "$text.tertiary",
				},
				chevron(function(): boolean
					return kids_open(s.id)
				end),
			}
		end
		local function live_line(): Node
			local function sum(): Sum
				return tally(kin() or {})
			end
			return ui.row {
				h = 16,
				mt = ui.raw(-5, "under its name, the two as one"),
				pl = "$space.5",
				items = "center",
				ui.presence(function(): string
					local n = sum()
					return `{n.asks}|{n.failed}|{n.working}`
				end, function(): Node
					local n = sum()
					local parts: { any } = { items = "center", gap = "$space.1" }
					local function say(text: string, ink: string, weight: string?)
						if #parts > 0 then
							table.insert(parts, ui.text { "·", literal = true, text_size = "$font.size.sm", color = "$text.tertiary" })
						end
						if #parts < 3 then
							table.insert(parts, ui.text { text, literal = true, text_size = "$font.size.sm", weight = weight, color = ink })
						end
					end
					if n.asks > 0 then
						say(locale.s("ds.sidebar.kin_asks", { n = n.asks }), "$zeron.status.input", "$font.weight.medium")
					end
					if n.failed > 0 then
						say(locale.s("ds.sidebar.kin_failed", { n = n.failed }), "$zeron.status.failed", "$font.weight.medium")
					end
					if n.working > 0 and #parts < 3 then
						say(locale.s("ds.sidebar.kin_working", { n = n.working }), "$text.secondary")
					end
					return ui.row(parts)
				end),
			}
		end
		local function words(): Node
			return ui.column {
				relative = true,
				w_full = true,
				h_full = true,
				pr = "$space.2",
				ui.show(second_member, ui.div {
					absolute = true,
					left = ui.raw(-8, "the row's inset, its wash its whole width"),
					right = 0,
					top = 0,
					bottom = 0,
					pointer_events = "none",
					bg = "$zeron.selected.flat.bg",
					opacity = 0.5,
				}),
				ui.row {
					w_full = true,
					h = function(): number
						return if in_flyout then SLOT elseif kid() then KID else ROW
					end,
					shrink = 0,
					gap = ui.raw(9, "its glyph and its name"),
					items = "center",
					slot(),
					title_of("$font.size.md", function(): string
						return if calls() then "$font.weight.semibold" else "$font.weight.regular"
					end, function(): string
						return if settled() then "$text.secondary" else "$text.primary"
					end),
					ui.row {
						shrink = 0,
						gap = "$space.1",
						items = "center",
						ui.div { class = "session-badges", shrink = 0 },
						split_glyph(),
						ui.show(unsent, ui.div {
							shrink = 0,
							color = "$warning",
							tooltip = locale.s("ds.sidebar.unsent"),
							Icon { name = "lucide-square-pen", size = 12 },
						}),
						ui.show(function(): boolean
							return away() ~= nil and not kid()
						end, ui.div { shrink = 0, opacity = 0.7, DeviceMark.Glyph { look = away, size = 13 } }),
						ui.presence(corner_kind, function(kind: string): Node
							if kind == "jump" then
								return jump_label()
							elseif kind == "actions" then
								return actions()
							elseif kind == "none" then
								return ui.div {}
							end
							return ui.text {
								function(): string
									return SessionRow.when(cur())
								end,
								shrink = 0,
								tabular = true,
								text_size = "$font.size.sm",
								color = "$text.tertiary",
							}
						end, { shrink = 0 }),
						ui.show(function(): boolean
							return has_kin() and not kid() and not in_flyout
						end, kin_count()),
					},
				},
				ui.show(function(): boolean
					return not in_flyout and not kid() and stirs(kin())
				end, live_line()),
			}
		end
		local body = row {
			class = "session-row",
			provide = { session = s.id, sidebar_show_pr = details.pr or false },
			ref = card_ref,
			on_press = if in_flyout
				then nil
				else function(e: PointerEvent)
					card.hide(true)
					if e.clicks == 2 and not e.shift and not e.cmd and props.on_rename then
						ui.after(0, function()
							session_renaming:set(s.id)
						end)
					end
				end,
			name = function(): string
				return cur().title
			end,
			h = function(): number
				return if in_flyout then SLOT else row_h(kin(), kid())
			end,
			less = if in_flyout
				then nil
				else function(): number
					return BLOCK_IN * 2 + (if kid() then KID_IN else 0)
				end,
			leads = railed,
			wide = in_flyout,
			hovered = hovered,
			lead = if railed() and not in_flyout then session_glyph(s, strong, cur) else nil,
			words = words(),
			-- (Some picked out: they're what's selected, the one open quieter.)
			selected = function(): boolean
				if markable() and mark.any() then
					return picked()
				end
				return is_selected() or holds_open()
			end,
			current = if mark.state and not in_flyout then is_selected else nil,
			on_click = function(e: ClickEvent)
				if markable() and e.shift then
					mark.through(s.id, e.cmd)
					return
				end
				if markable() and e.cmd then
					mark.toggle(s.id)
					return
				end
				mark.clear()
				selected:set(s.id)
				if on_pick then
					on_pick()
				end
			end,
		}
		if props.dim then
			local dim = props.dim
			local p = project_of(s.id)
			local in_project = p ~= nil and p.id ~= "none"
			body = ui.div {
				w_full = true,
				shrink = 0,
				opacity = function(): number
					local kind = dim()
					return if (kind == "project" and in_project) or (kind == "loose" and not in_project) then 0.45 else 1
				end,
				body,
			}
		end
		-- Its menu, on a secondary click (the app's entries).
		if props.menu then
			local menu, menu_many = props.menu, props.menu_many
			body = ContextMenu {
				label = locale.t("ds.sidebar.session_actions"),
				ring = "$radius.md",
				w_full = true,
				shrink = 0,
				items = function()
					-- (On one of several picked out, theirs. On any other, its
					-- own, and they're let go: what it acts on is what's lit.)
					local marked = mark.state
					if markable() and marked and menu_many then
						local all = marked:peek()
						if all[s.id] then
							local ids: { string } = {}
							for _, id in mark.pickable do
								if all[id] then
									table.insert(ids, id)
								end
							end
							if #ids > 1 then
								return menu_many(ids)
							end
						else
							mark.clear()
						end
					end
					return menu(s.id)
				end,
				body,
			}
		end
		local list = if place then place.list else nil
		if not list then
			return body
		end
		local at = (place :: Place).at
		local function dragged(): boolean
			local d = dnd.drag:get()
			return d ~= nil and d.id == s.id
		end
		local row_ref = ui.ref()
		return ui.div {
			ref = row_ref,
			w_full = true,
			shrink = 0,
			opacity = function(): number
				local back = ghost.home:get()
				return if dragged() or (back and back.id == s.id) then 0 else 1
			end,
			on_press = function(e)
				dnd.grab_dy = e.local_y
			end,
			on_drag = function(): any
				if on_shelf:peek() then
					return nil
				end
				local el = row_ref:peek()
				local r = if el then ui.window_rect(el) else nil
				if r then
					ghost.lift:set({ x = 0, y = 0, gx = 0, gy = 0, col = r.x, top = r.y, w = r.width, edge = r.x + r.width + PAD })
				end
				local from = if list_now then list_now() else list :: string
				dnd.start({ id = s.id, list = from, index = if at then at() else 1, h = row_h(kin(), kid()) })
				-- (The page's split shows where it can land.)
				split_dragging:set(true)
				split_carried:set(s.id)
				-- (One under a lead stays under it: it only goes to a split.)
				return { session = s.id, kid = if kid() then true else nil }
			end,
			drag_preview = function()
				local r = row_ref:peek()
				local w = if r and r.width then r.width else room_now() - PAD * 2
				local h = ROW
				local function outside(): boolean
					local l = ghost.lift:get()
					return l ~= nil and l.x > l.edge
				end
				return ui.div {
					w = w,
					h = h,
					ui.show(function(): boolean
						return not outside()
					end, ui.div(Glass.fill({
						absolute = true,
						x = function(): number
							local l = ghost.lift:get()
							return if l and l.x > 0 then l.col - (l.x - l.gx) else 0
						end,
						w = w,
						h = h,
						rounded = "$zeron.corner.8",
						shadow = "$shadow.md",
						ui.row {
							w_full = true,
							h_full = true,
							rounded = "$zeron.corner.8",
							bg = function(): string
								return ui.raw(if dark() then "#ffffff0f" else "#0000000f", "Zeron's lifted row's wash .06")
							end,
							px = "$space.2",
							gap = ui.raw(9, "its glyph and its name"),
							items = "center",
							slot(),
							label(cur().title),
						},
					}))),
					ui.show(outside, ui.row {
						absolute = true,
						w = ui.raw(216, "Zeron's tab ghost"),
						h = ui.raw(32, "Zeron's tab ghost"),
						px = ui.raw(10, "Zeron's tab ghost"),
						gap = "$space.2",
						items = "center",
						rounded = "$zeron.corner.6",
						bg = "$surface.raised",
						border = 1,
						border_color = "$border.strong",
						opacity = 0.85,
						color = "$text.primary",
						agent(s, function(): boolean
							return true
						end, cur),
						ui.text { cur().title, text_size = ui.raw(12, "Zeron's tab ghost"), wrap = false, grow = 1, min_w = 0 },
					}),
				}
			end,
			drag_preview_in_window = true,
			on_drag_move = function(_: any, e: any)
				local l = ghost.lift:peek()
				if l then
					ghost.lift:set({ x = e.x, y = e.y, gx = e.grab_x, gy = e.grab_y, col = l.col, top = l.top, w = l.w, edge = l.edge })
				end
			end,
			on_drag_end = function(_: any, accepted: boolean)
				split_dragging:set(false)
				split_carried:set("")
				dnd.stop()
				local l = ghost.lift:peek()
				ghost.lift:set(nil)
				local el = row_ref:peek()
				local r = if el then ui.window_rect(el) else nil
				if accepted or not l or not r or l.x <= 0 or motion.reduced_now() then
					return
				end
				local x = if l.x > l.edge then l.x - l.gx else l.col
				ghost.home:set({ id = s.id, title = cur().title, x0 = x, y0 = l.y - l.gy, x1 = r.x, y1 = r.y, w = r.width, h = r.height })
				ghost.t:set(0)
				ghost.open:set(true)
				anime.animate(ghost.t, {
					value = 1,
					duration = DRAG_SLIDE.duration,
					ease = DRAG_SLIDE.ease,
					onComplete = function()
						ghost.open:set(false)
						ghost.home:set(nil)
					end,
				})
			end,
			body,
		}
	end

	local function fly(title: string | () -> string, sessions: Sessions, by: Organize, open: State<boolean>, anchor: Node): Node
		local offset = ui.use_state(0)
		return ui.popover(Glass.style({
			open = open,
			anchor = anchor,
			label = title,
			placement = { side = "right", align = "start", offset = PAD + 4 },
			w = WIDE - PAD * 2 + 8 + 2,
			p = "$space.1",
			gap = "$zeron.list.gap",
			rounded = "$radius.lg",
			build = function()
				local function close()
					open:set(false)
				end
				type Laid = { ids: { string }, heights: { number }, total: number }
				local laid = ui.computed(function(): Laid
					local list = listed(sessions)
					local ids: { string } = {}
					local heights: { number } = {}
					local out: Laid = { ids = ids, heights = heights, total = 0 }
					local seen: { [string]: boolean } = {}
					for i, s in list do
						if not seen[s.id] then
							seen[s.id] = true
							local h = SLOT + (if i < #list then list_gap() else 0)
							table.insert(ids, s.id)
							table.insert(heights, h)
							out.total += h
						end
					end
					return out
				end)
				local function over(): boolean
					return laid:get().total > FLY_ROOM
				end
				return ui.column {
					w_full = true,
					gap = "$zeron.list.gap",
					Menu.Heading { if type(title) == "function" then title() else title },
					ui.list {
						w_full = true,
						h = function(): number
							return math.min(laid:get().total, FLY_ROOM)
						end,
						offset = offset,
						heights = function(): { number }
							return laid:get().heights
						end,
						overscroll = "contain",
						key = function(i: number): string
							return laid:peek().ids[i]
						end,
						row = function(id: string): Node
							local s = index:peek().by_id[id]
							if not s then
								return ui.div {}
							end
							return session_row(s, { wide = true, on_pick = close })
						end,
						fade = function(): { number }
							return if over() then { 12, 12 } else { 0, 0 }
						end,
						fade_overflow = over,
					},
				}
			end,
		}, "popup"))
	end

	local function holds(sessions: Sessions): boolean
		local id = selected:get()
		for _, s in listed(sessions) do
			if s.id == id then
				return true
			end
		end
		return false
	end

	-- What a group's Mark done takes, and its Archive: chats finished (with those under them) and finished chats under one still open.
	local function to_mark(own: { Session }): { string }
		local out: { string } = {}
		local kids = family:get().kids
		for _, s in own do
			local held = s.settled or s.status == "failed" or is_live(s)
			for _, c in kids[s.id] or {} do
				held = held or is_live(c)
			end
			if not held then
				table.insert(out, s.id)
			end
		end
		return out
	end
	local function finished(own: { Session }): { string }
		local out: { string } = {}
		local kids = family:get().kids
		for _, s in own do
			local held = is_live(s) or not (s.settled or s.status == "done")
			for _, c in kids[s.id] or {} do
				held = held or is_live(c) or c.status == "failed"
			end
			if not held then
				table.insert(out, s.id)
			end
			for _, c in kids[s.id] or {} do
				if not held or c.over then
					table.insert(out, c.id)
				end
			end
		end
		return out
	end
	local function mark_done(own: { Session })
		if props.on_settle then
			props.on_settle(to_mark(own), true)
		end
	end
	local function put_away(own: { Session })
		if props.on_archive then
			props.on_archive(finished(own))
		end
	end
	-- (With nothing to take it is dimmed, not `disabled`: a disabled button lets the pointer go, so the header would hide it, get the pointer back and show it, without end.)
	local function group_action(icon: Icon.Name, says: string, none: string, of: ({ Session }) -> { string }, own: () -> { Session }, run: ({ Session }) -> ()): Node
		local count = ui.computed(function(): number
			return #of(own())
		end)
		return head_action(icon, function(): string
			local n = count:get()
			return if n > 0 then locale.s(says, { n = n }) else locale.s(none)
		end, function()
			run(own())
		end, function(): boolean
			return count:get() == 0
		end)
	end
	local function group_actions(own: () -> { Session }): (Node, Node)
		return group_action("lucide-circle-check", "ds.sidebar.mark_done_n", "ds.sidebar.mark_done_none", to_mark, own, mark_done), 
			group_action("archive-minimalistic", "ds.sidebar.archive_n", "ds.sidebar.archive_none", finished, own, put_away)
	end
	-- A folded group in one line: what in it asks, failed, works, is done and not read.
	local function group_says(own: () -> { Session }): Node
		return ui.presence(function(): string
			local list = own()
			local kids = family:get().kids
			local n = tally(list)
			for _, s in list do
				local under = kids[s.id]
				if under then
					-- (A lead asks for the ones under it: theirs count, not it as well.)
					if (s.status == "input" or s.status == "approval") and tally(under).asks > 0 then
						n.asks -= 1
					end
					tally(under, n, true)
				end
			end
			return `{n.asks}|{n.failed}|{n.working}|{n.done}`
		end, function(key: string): Node
			local n = string.split(key, "|")
			local parts: { any } = { shrink = 0, px = "$space.1", gap = "$space.2", items = "center" }
			local function say(count: string, kind: string, glyph: Node)
				if count ~= "0" then
					table.insert(parts, ui.row {
						role = "status",
						label = locale.s(`ds.sidebar.group_{kind}`, { n = tonumber(count) or 0 }),
						shrink = 0,
						gap = ui.raw(3, "a glyph and its count"),
						items = "center",
						glyph,
						ui.text {
							count,
							literal = true,
							tabular = true,
							text_size = "$font.size.sm",
							color = if kind == "asks" then "$zeron.status.input" elseif kind == "failed" then "$zeron.status.failed" else "$text.secondary",
						},
					})
				end
			end
			say(n[1], "asks", status.Mark { mark = "ask", ink = "$zeron.status.input", size = 13 })
			say(n[2], "failed", status.Mark { mark = "cross", ink = "$zeron.status.failed", size = 13 })
			say(n[3], "working", status.StatusIcon { kind = "working", size = 13 })
			say(n[4], "done", status.Mark { mark = "tick", ink = "$zeron.status.done", size = 13 })
			return ui.row(parts)
		end, { shrink = 0 })
	end

	type Head = {
		name: () -> string,
		block: boolean,
		open: (() -> boolean)?,
		on_toggle: (() -> ())?,
		lead: Node?,
		lead_shows: (() -> boolean)?,
		aside: (() -> string)?,
		provide: { [string]: any }?,
		-- What stands at its end while it is folded and the pointer is away, and what it does under the pointer.
		says: Node?,
		actions: { Node }?,
		hovered: State<boolean>?,
		hot: (() -> boolean)?,
		editor: Node?,
		editing: (() -> boolean)?,
		drag: { [string]: any }?,
	}
	-- A header: a group's, on its block, or a label over rows that stand in none.
	local function heading(d: Head): Node
		local hovered = d.hovered or ui.use_state(false)
		local hot = d.hot or function(): boolean
			return hovered:get()
		end
		local editing = d.editing or function(): boolean
			return false
		end
		local ink = if d.block then "$text.primary" else "$text.secondary"
		local parts: { [any]: any } = {
			class = "section-header",
			role = "button",
			label = d.name,
			provide = d.provide,
			w_full = true,
			h = if d.block then HEAD else LABEL,
			shrink = 0,
			pl = ui.raw(10, "over its rows' glyphs"),
			pr = ui.raw(6, "its last button's own air"),
			gap = "$zeron.space.hair",
			items = "center",
			rounded = "$zeron.corner.9",
			cursor = if d.on_toggle then "pointer" else nil,
			on_hover = function(inside: boolean)
				hovered:set(inside)
			end,
			on_click = if d.on_toggle
				then function()
					if not editing() then
						(d.on_toggle :: () -> ())()
					end
				end
				else nil,
			if d.lead then ui.show(d.lead_shows or function(): boolean
				return true
			end, ui.div { shrink = 0, mr = "$space.1", d.lead }) else nil,
			ui.row {
				grow = 1,
				min_w = 0,
				gap = "$zeron.space.tight",
				items = "center",
				if d.editor then ui.show(editing, d.editor) else nil,
				ui.show(function(): boolean
					return not editing()
				end, ui.div {
					shrink = 1,
					min_w = 0,
					FadeText {
						d.name,
						text_size = if d.block then "$font.size.md" else "$font.size.sm",
						weight = if d.block then "$font.weight.semibold" else "$font.weight.regular",
						color = ink,
					},
				}),
				-- (Short of room, the aside gives way before the name.)
				if d.aside then FadeText { d.aside, shrink = 8, text_size = "$font.size.sm", color = "$text.tertiary" } else nil,
				if d.open then ui.show(function(): boolean
					return not editing()
				end, chevron(d.open)) else nil,
			},
			if d.says
				then ui.show(function(): boolean
					return not hot() and not editing()
				end, d.says)
				else nil,
			if d.actions
				then ui.show(function(): boolean
					return hot() and not editing()
				end, ui.row { shrink = 0, gap = "$zeron.space.hair", items = "center", table.unpack(d.actions) })
				else nil,
		}
		for k, v in d.drag or {} do
			parts[k] = v
		end
		return ui.row(parts)
	end
	local function plain_count(n: () -> number): Node
		return ui.text {
			function(): string
				return tostring(n())
			end,
			shrink = 0,
			px = "$space.1",
			tabular = true,
			text_size = "$font.size.sm",
			color = "$text.tertiary",
		}
	end

	-- A group's tile (a project's, a device's, pinned's): `inside` on its hue
	-- (a palette hue's 500, inked in its 50; or `{ bg, ink }`, tokens of its
	-- own), or the project's own artwork; and, when its sessions can't be
	-- seen, a badge for the most pressing of them.
	-- (`project`: a project's id, its tile then `.project-icon`.)
	local function group_tile(hue: string | { bg: string, ink: string } | () -> string?, inside: Node, sessions: Sessions, hidden: () -> boolean, src: (string | () -> string?)?, emoji: (() -> string?)?, own: Node?, project: string?): Node
		local tile_size = if railed() then 18 else 16
		-- (A project's own tile, a monogram or its glyph, is `.project-icon` too, as ds/tile's.)
		if own and project then
			own = ui.div { w = tile_size, h = tile_size, shrink = 0, provide = { project = project }, ui.div { class = "project-icon", w = tile_size, h = tile_size, shrink = 0, own } }
		end
		local function badge(kind: status.Kind): Node
			return ui.div {
				absolute = true,
				right = -5,
				top = -5,
				status.StatusDot { kind = kind, size = 8, badge = true },
			}
		end
		if type(sessions) == "table" then
			local most = pressing(sessions)
			return ui.div {
				relative = true,
				w = tile_size,
				h = tile_size,
				own or Tile { hue = if type(hue) == "string" or type(hue) == "function" then hue :: any else nil, inside = inside, size = tile_size, src = src, emoji = emoji, project = project },
				if most then ui.show(hidden, badge(most)) else nil,
			}
		end
		return ui.div {
			relative = true,
			w = tile_size,
			h = tile_size,
			own or Tile { hue = if type(hue) == "string" or type(hue) == "function" then hue :: any else nil, inside = inside, size = tile_size, src = src, emoji = emoji, project = project },
			ui.presence(function(): status.Kind?
				return if hidden() then pressing(listed(sessions)) else nil
			end, badge),
		}
	end
	local function is_active(s: Session): boolean
		return s.status ~= nil and s.status ~= "waiting"
	end
	local function ordered(sessions: { Session }, placed: { [string]: string }): { Session }
		local order: { [string]: number } = {}
		local ages: { [string]: number } = {}
		local sorted: { Session } = {}
		local made = sort:peek() == "created"
		local now = os.time()
		for i, s in sessions do
			if not placed[s.id] then
				order[s.id] = i
				ages[s.id] = age_at(s, made, now)
				table.insert(sorted, s)
			end
		end
		local first = active_first:get()
		if #sorted > 1 then
			table.sort(sorted, function(a: Session, b: Session): boolean
				if first and is_active(a) ~= is_active(b) then
					return is_active(a)
				end
				local x, y = ages[a.id], ages[b.id]
				if x ~= y then
					return x < y
				end
				return order[a.id] < order[b.id]
			end)
		end
		local pair = split_grouped:get()
		if #pair >= 2 then
			local at_a, at_b = nil :: number?, nil :: number?
			for i, s in sorted do
				if s.id == pair[1] then
					at_a = i
				elseif s.id == pair[2] then
					at_b = i
				end
			end
			if at_a and at_b then
				local head, tail = math.min(at_a, at_b), math.max(at_a, at_b)
				table.insert(sorted, head + 1, table.remove(sorted, tail))
			end
		end
		return sorted
	end
	local function by_recency(groups: { Group }): { Group }
		local made = sort:peek() == "created"
		local now = os.time()
		local first_active = active_first:get()
		local rank: { [Group]: number } = {}
		local newest: { [Group]: number } = {}
		local lively: { [Group]: boolean } = {}
		local here = index:peek().here
		local function promoted(g: Group): boolean
			return g.project == "none" or (g.device ~= nil and g.device == here and g.project == nil)
		end
		for i, g in groups do
			rank[g] = i
			local first = listed(g.sessions)[1]
			newest[g] = if first then age_at(first, made, now) else math.huge
			lively[g] = first_active and first ~= nil and is_active(first)
		end
		if #groups > 1 then
			table.sort(groups, function(a: Group, b: Group): boolean
				if promoted(a) ~= promoted(b) then
					return promoted(a)
				end
				if lively[a] ~= lively[b] then
					return lively[a]
				end
				if newest[a] ~= newest[b] then
					return newest[a] < newest[b]
				end
				return rank[a] < rank[b]
			end)
		end
		return groups
	end
	local function groups_of(by: Organize, placed: { [string]: string }): ({ Group }, string)
		local ix = index:get()
		local everything, devices = ix.everything, ix.devices
		local levels = SessionRow.levels(by)
		local function level_groups(level: string, subset_list: { Session }?, prefix: string, outer: Group?): { Group }
			local outer_device = if outer and outer.device and outer.device ~= UNKNOWN then outer.device else nil
			local groups: { Group } = {}
			if level == "project" then
				local by_proj: { [string]: { Session } }? = nil
				if subset_list ~= nil then
					local map: { [string]: { Session } } = {}
					for _, s in subset_list do
						local p = ix.project_of[s.id]
						if p then
							local bucket = map[p.id]
							if not bucket then
								bucket = {}
								map[p.id] = bucket
							end
							table.insert(bucket, s)
						end
					end
					by_proj = map
				end
				for _, p in ix.projects do
					local own: { Session }
					if by_proj ~= nil then
						local mine = by_proj[p.id]
						if not mine or #mine == 0 then
							continue
						end
						own = ordered(mine, placed)
					else
						own = ordered(p.sessions, placed)
					end
					table.insert(groups, {
						key = `{prefix}project:{p.id}`,
						name = p.name,
						sessions = own,
						new_in = true,
						project = p.id,
						device = outer_device,
						empty = if subset_list == nil and p.empty == true and #p.sessions == 0 then true else nil,
						unused = if subset_list == nil and p.unused == true and #p.sessions == 0 then true else nil,
						tile = function(hidden: () -> boolean, live: Sessions?): Node
							-- (A group that isn't a folder, the chats in none, wears
							-- its glyph on the chrome's quiet wash, not a letter.)
							return ui.presence(function(): boolean
								return (index:get().by_project[p.id] or p).mono == true and not railed()
							end, function(mono: boolean): Node
								if mono then
									return group_tile(QUIET, ui.div {}, live or own, hidden, nil, nil, SessionRow.Monogram {
										name = function(): string
											return p.mono_name or (index:get().by_project[p.id] or p).name
										end,
										seed = p.seed or p.id,
										size = 16,
									}, p.id)
								end
								if p.icon then
									return group_tile(QUIET, Icon { name = p.icon, size = 12 }, live or own, hidden, nil, nil, nil, p.id)
								end
								local hue, src, emoji = look(p)
								return group_tile(
									function(): string?
										return hue() or "gray"
									end,
									ui.text {
										string.upper(string.sub(p.name, 1, 1)),
										text_size = "$font.size.xs",
										weight = "$font.weight.semibold",
									},
									live or own,
									hidden,
									src,
									emoji,
									nil,
									p.id
								)
							end, { shrink = 0 })
						end,
					})
				end
			else
				local by_dev: { [string]: { Session } } = {}
				local source = if subset_list ~= nil then subset_list else everything
				for _, s in source do
					local dev = s.device or UNKNOWN
					local bucket = by_dev[dev]
					if not bucket then
						bucket = {}
						by_dev[dev] = bucket
					end
					table.insert(bucket, s)
				end
				for _, d in devices do
					local raw = by_dev[d]
					local on: { Session }
					if subset_list ~= nil then
						if not raw or #raw == 0 then
							continue
						end
						on = ordered(raw, placed)
					else
						on = if raw then ordered(raw, placed) else {}
					end
					local in_project = outer ~= nil and outer.project ~= nil and d ~= UNKNOWN
					local function device_look(): DeviceMark.Look?
						return if props.device_look and d ~= UNKNOWN then props.device_look(d) else nil
					end
					table.insert(groups, {
						key = `{prefix}device:{d}`,
						name = d,
						device = d,
						new_in = if in_project then true else nil,
						project = if in_project then (outer :: Group).project else nil,
						project_name = if in_project then (outer :: Group).name :: string else nil,
						sessions = on,
						tile = function(hidden: () -> boolean, live: Sessions?): Node
							local inside = if props.device_look and d ~= UNKNOWN
								then DeviceMark.Glyph { look = device_look }
								else Icon { name = if d == ix.here then "laptop" else "remote-server", size = 12 }
							return group_tile(QUIET, inside, live or on, hidden)
						end,
						aside = function(): string
							-- (Under a project, room is short: only what's wrong is said.)
							if d == ix.here then
								return if in_project then "" else locale.s("ds.device.this_device")
							end
							local l = device_look()
							return if l and l.offline then locale.s("ds.device.offline") else ""
						end,
					})
				end
			end
			return by_recency(groups)
		end
		if #levels > 0 then
			local groups = level_groups(levels[1], nil, "")
			if levels[2] then
				for _, g in groups do
					g.children = level_groups(levels[2], listed(g.sessions), `{g.key}/`, g)
				end
			end
			return groups, if levels[1] == "project" then "ds.sidebar.projects" else "ds.sidebar.devices"
		end
		local groups: { Group } = {}
		local all = ordered(everything, placed)
		table.insert(groups, {
			key = "all",
			name = "Sessions",
			sessions = all,
			tile = function(hidden: () -> boolean, live: Sessions?): Node
				return group_tile(QUIET, Icon { name = "list", size = 12 }, live or all, hidden)
			end,
		})
		return groups, "ds.sidebar.sessions"
	end
	local opened: { [string]: State<boolean> } = setmetatable({}, {
		__index = function(t: any, key: string): any
			local st = {
				get = function(_): boolean
					return not folded:get()[`group:{key}`]
				end,
				peek = function(_): boolean
					return not folded:peek()[`group:{key}`]
				end,
				set = function(_, on: boolean)
					local f = table.clone(folded:peek())
					f[`group:{key}`] = if on then nil else true
					folded:set(f)
				end,
			}
			rawset(t, key, st)
			return st
		end,
	}) :: any

	local function new_corner(g: Group, now: () -> Group): Node
		local project_name = g.project_name or g.name :: string
		local key, args = "ds.sidebar.new_chat_in", { name = project_name } :: { [string]: any }
		if g.device then
			key, args = "ds.sidebar.new_chat_in_on", { name = project_name, device = g.device }
		elseif g.project == "none" then
			key, args = "ds.sidebar.new_chat_on", { device = index:peek().here or "" }
		end
		return head_action("plus", locale.s(key, args), function()
			if props.on_new then
				local cur = now()
				props.on_new(cur.project, cur.device)
			end
		end)
	end

	local function group(g: Group, by: Organize): (Node, () -> number)
		local given = g.name
		local function name(): string
			return named(g.key, if type(given) == "function" then given() else given)
		end
		local open = opened[g.key]
		local function hidden(): boolean
			return railed() or not open:get()
		end
		local hovered = ui.use_state(false)
		local flyout_open = flyout.state(hovered)
		local function n(): string
			return tostring(#listed(g.sessions))
		end
		local header = row {
			class = "section-header",
			provide = if g.project then { project = g.project } else nil,
			name = name,
			hovered = hovered,
			lead = g.tile(hidden, g.sessions),
			leads = if railed() then nil else g.shows_tile,
			words = line(
				FadeText {
					name,
					grow = 1,
					text_size = "$font.size.md",
					weight = "$font.weight.medium",
					color = "$text.primary",
				},
				ui.row {
					shrink = 0,
					items = "center",
					ui.show(function(): boolean
						return not open:get() and (not hovered:get() or not g.new_in)
					end, hint(n)),
					if g.new_in
						then ui.show(
							hovered,
							new_corner(g, function(): Group
								return g
							end)
						)
						else nil,
				}
			),
			selected = function(): boolean
				return railed() and holds(g.sessions)
			end,
			on_click = function()
				if railed() then
					flyout.toggle(flyout_open)
				else
					open:set(not open:peek())
				end
			end,
		}
		local anchor = ui.div {
			w = if railed() then im.control else SLOT,
			h = if railed() then im.control else SLOT,
			pointer_events = "none",
		}
		local function tall(): number
			return SLOT
		end
		return ui.column {
			w_full = true,
			gap = 0,
			shrink = 0,
			relative = true,
			header,
			ui.div {
				absolute = true,
				left = 0,
				top = 0,
				pointer_events = "none",
				fly(name, g.sessions, by, flyout_open, anchor),
			},
		}, tall
	end

	-- A new group, first, its name ready to type over.
	local function new_group()
		if props.can_place and not props.can_place("section") then
			return
		end
		local id = `section-{os.time()}-{math.random(1, 1e6)}`
		fresh[id] = true
		sections_edit(function(all: { Section }): { Section }
			table.insert(all, 1, { id = id, name = locale.s("ds.sidebar.new_group"), sessions = {} })
			return all
		end)
		list_offset:set(0)
		group_renaming:set(id)
	end
	local top = ui.column {
		hook = if is_island then "rail.actions" else "sidebar.actions",
		id = if is_island then nil else "sidebar-actions",
		w_full = true,
		gap = "$zeron.list.gap",
		shrink = 0,
		if props.no_new_row
			then nil
			else row {
				name = function(): string
					return locale.s("ds.sidebar.new_chat")
				end,
				lead = Icon { name = "plus", size = 16 },
				words = line(label(function(): string
					return locale.s("ds.sidebar.new_chat")
				end, nil, "$font.weight.medium"), hint(ui.shortcut_text("cmd+n"))),
				on_click = function()
					if props.on_new then
						props.on_new(nil)
					end
				end,
			},
		if is_island
			then nil
			else ui.row {
				id = "sidebar-head",
				w_full = true,
				h = 34,
				shrink = 0,
				pl = ui.raw(10, "over its rows' glyphs"),
				gap = "$zeron.space.hair",
				items = "center",
				ui.div {
					grow = 1,
					min_w = 0,
					FadeText {
						function(): string
							return if props.title then props.title() else locale.s("ds.sidebar.chats")
						end,
						text_size = "$font.size.md",
						weight = "$font.weight.semibold",
						color = "$text.primary",
					},
				},
				props.head,
				IconButton {
					icon = "lucide-folder-plus",
					label = locale.t("ds.sidebar.new_group"),
					tooltip = locale.s("ds.sidebar.new_group"),
					tone = "quiet",
					on_click = new_group,
				},
			},
		if props.pages
			then ui.each(props.pages, function(_: any, _i: number, now: State<any>): Node
				local function title(): string
					return now:get().title or ""
				end
				return row {
					name = title,
					class = "plugin-page-row",
					lead = ui.presence(function(): string
						return now:get().icon or "widget"
					end, function(icon: string): Node
						return Icon { name = icon :: any, size = 16 }
					end),
					words = line(label(title)),
					on_click = function()
						if props.on_page then
							props.on_page(now:peek())
						end
					end,
				}
			end, {
				key = function(p: any): string
					return `{p.plugin}/{p.id}`
				end,
				w_full = true,
				gap = "$zeron.list.gap",
			})
			else nil,
	}

	local settled_shown = ui.use_state(SHELF_FIRST)
	local fold: any
	do
		local pins_open = opened["::pinned"]
		local archived_open = opened["::archived"]
		local activity_open = opened["::activity"]
		local function shelf_open(key: string): State<boolean>
			local k = `::shelf:{key}`
			return {
				get = function(_): boolean
					return folded:get()[k] == true
				end,
				peek = function(_): boolean
					return folded:peek()[k] == true
				end,
				set = function(_, on: boolean)
					local f = table.clone(folded:peek())
					f[k] = if on then true else nil
					folded:set(f)
				end,
			} :: any
		end
		local shelf_shown = ui.use_state(SHELF_FIRST)
		local groups_open = opened["::groups"]
		local empties_open: State<boolean> = {
			get = function(_): boolean
				return folded:get()[EMPTIES] == true
			end,
			peek = function(_): boolean
				return folded:peek()[EMPTIES] == true
			end,
			set = function(_, on: boolean)
				local f = table.clone(folded:peek())
				f[EMPTIES] = if on then true else nil
				folded:set(f)
			end,
		} :: any
		local function empties_shown(): boolean
			local st = (details :: any).empty_projects :: State<boolean>?
			return st == nil or st:get()
		end
		local clock = ui.use_state(0)
		local moving: { Anim } = {}
		local ticking: any = nil
		local function settle()
			local t = clock:peek()
			local left: { Anim } = {}
			local arrived: { Anim } = {}
			for _, a in moving do
				if t >= a.at + a.delay + a.dur then
					table.insert(arrived, a)
				else
					table.insert(left, a)
				end
			end
			moving = left
			for _, a in arrived do
				if a.on_done then
					a.on_done()
				end
			end
			if #moving == 0 and ticking then
				ticking:cancel()
				ticking = nil
			end
		end
		local function anim(a: Anim?, to: number, dur: number, delay: number?, on_done: (() -> ())?): Anim
			if motion.reduced_now() then
				dur, delay = 0, 0
			end
			local t = clock:peek()
			local n: Anim = { from = if a then value(a, t) else to, to = to, at = t, dur = dur, delay = delay or 0, on_done = on_done }
			table.insert(moving, n)
			if not ticking then
				ticking = anime.animate(clock, {
					value = clock:peek() + 1e7,
					duration = 1e7,
					ease = "linear",
					onUpdate = settle,
				})
			end
			return n
		end
		local function slide(a: Anim?, to: number, on_done: (() -> ())?): Anim
			local n = anim(a, to, DRAG_SLIDE.duration, 0, on_done)
			n.drag = true
			return n
		end
		local shape = ui.use_state(0)
		local folds_by: { [string]: Fold } = {}
		local function fold_of(key: string, is_open: () -> boolean, write: (boolean) -> ()): Fold
			local f = folds_by[key]
			if not f then
				local on = is_open()
				f = { key = key, is_open = is_open, write = write, h = still(if on then 1 else 0), o = still(if on then 1 else 0), present = on }
				folds_by[key] = f
			end
			return f
		end
		local function fold_set(f: Fold, on: boolean)
			f.write(on)
			shape:set(shape:peek() + 1)
			f.present = f.present or on
			f.o = anim(f.o, if on then 1 else 0, if on then COME else GO)
			f.h = anim(f.h, if on then 1 else 0, motion.LIST.duration, 0, function()
				f.present = f.is_open()
				shape:set(shape:peek() + 1)
			end)
			f.h.css = true
		end
		ui.effect(function()
			local f = folded:get()
			for key, one in folds_by do
				local id = string.match(key, "^sec:(.*)$")
				if id and (one.h.to == 1) == (f[id] == true) then
					fold_set(one, not f[id])
				elseif key == "empties" and (one.h.to == 1) ~= (f[EMPTIES] == true) then
					fold_set(one, f[EMPTIES] == true)
				end
			end
		end)
		ui.effect(function()
			local e = expanded:get()
			for key, one in folds_by do
				local kids = string.match(key, "^more:(kids:.*)$")
				if kids and (one.h.to == 1) ~= (e[kids] == true) then
					fold_set(one, e[kids] == true)
				end
			end
		end)
		fold = {
			clock = clock,
			shape = shape,
			shelf_shown = shelf_shown,
			anim = anim,
			slide = slide,
			set = fold_set,
			pins_open = pins_open,
			archived_open = archived_open,
			activity_open = activity_open,
			groups_open = groups_open,
			empties_open = empties_open,
			shelf_open = shelf_open,
			empties_shown = empties_shown,
			pinned = function(): Fold
				return fold_of("pinned", function(): boolean
					return pins_open:peek()
				end, function(on: boolean)
					pins_open:set(on)
				end)
			end,
			archived = function(): Fold
				return fold_of("archived", function(): boolean
					return archived_open:peek()
				end, function(on: boolean)
					archived_open:set(on)
				end)
			end,
			groups = function(): Fold
				return fold_of("groups", function(): boolean
					return groups_open:peek()
				end, function(on: boolean)
					groups_open:set(on)
				end)
			end,
			empties = function(): Fold
				return fold_of("empties", function(): boolean
					return empties_open:peek()
				end, function(on: boolean)
					empties_open:set(on)
				end)
			end,
			activity = function(): Fold
				return fold_of("activity", function(): boolean
					return activity_open:peek()
				end, function(on: boolean)
					activity_open:set(on)
				end)
			end,
			shelf = function(key: string): Fold
				local st = shelf_open(key)
				return fold_of(`shelf:{key}`, function(): boolean
					return st:peek()
				end, function(on: boolean)
					st:set(on)
				end)
			end,
			group = function(key: string): Fold
				local st = opened[key]
				return fold_of(key, function(): boolean
					return st:peek()
				end, function(on: boolean)
					st:set(on)
				end)
			end,
			section = function(id: string): Fold
				return fold_of(`sec:{id}`, function(): boolean
					return not folded:peek()[id]
				end, function(on: boolean)
					local f = table.clone(folded:peek())
					f[id] = if on then nil else true
					folded:set(f)
				end)
			end,
			more = function(key: string): Fold
				return fold_of(`more:{key}`, function(): boolean
					return expanded:peek()[key] == true
				end, function(on: boolean)
					local e = table.clone(expanded:peek())
					e[key] = if on then true else nil
					expanded:set(e)
				end)
			end,
			switch = function(f: () -> Fold, st: State<boolean>): any
				return {
					get = function(): boolean
						return st:get()
					end,
					peek = function(): boolean
						return st:peek()
					end,
					set = function(_, on: boolean)
						fold_set(f(), on)
					end,
				}
			end,
		}
	end

	kids_open = function(id: string): boolean
		return expanded:get()[`kids:{id}`] == true
	end
	kids_turn = function(id: string)
		local f = fold.more(`kids:{id}`)
		fold.set(f, not f.is_open())
	end

	do
		local function gaps_changed()
			dnd.gaps_shape:set(dnd.gaps_shape:peek() + 1)
		end
		dnd.gaps_changed = gaps_changed
		dnd.set_over = function(o: Over?)
			local cur = dnd.over:peek()
			if (cur == nil and o == nil) or (cur and o and cur.list == o.list and cur.index == o.index) then
				return
			end
			dnd.over:set(o)
			local d = dnd.drag:peek()
			if not d then
				return
			end
			local keep: Gap? = nil
			for _, g in dnd.gaps do
				if o and g.list == o.list and g.index == o.index then
					keep = g
				elseif not g.closing then
					g.closing = true
					local gone = g
					g.a = fold.slide(g.a, 0, function()
						if gone.closing then
							local kept: { Gap } = {}
							for _, other in dnd.gaps do
								if other ~= gone then
									table.insert(kept, other)
								end
							end
							dnd.gaps = kept
							gaps_changed()
						end
					end)
				end
			end
			if o and o.list ~= "regular" then
				if keep then
					keep.closing = false
					keep.a = fold.slide(keep.a, 1)
				else
					table.insert(dnd.gaps, { list = o.list, index = o.index, h = d.h, a = fold.slide(still(0), 1), closing = false })
				end
			end
			dnd.leaving = fold.slide(dnd.leaving, if o then 1 else 0)
			gaps_changed()
		end
		dnd.start = function(d: Drag)
			dnd.starting = d
			ui.after(0, function()
				if dnd.starting ~= d then
					return
				end
				dnd.starting = nil
				dnd.gaps = {}
				dnd.leaving = still(0)
				dnd.zone = {
					key = "drag-zone",
					is_open = function(): boolean
						return true
					end,
					write = function() end,
					h = fold.anim(still(0), 1, DRAG_SLIDE.duration),
					o = fold.anim(still(0), 1, DRAG_SLIDE.duration),
					present = true,
				}
				dnd.drag:set(d)
				gaps_changed()
			end)
		end
		dnd.stop = function()
			dnd.starting = nil
			dnd.gaps = {}
			dnd.zone = nil
			dnd.leaving = still(0)
			dnd.over:set(nil)
			dnd.drag:set(nil)
			dnd.drag_y = nil
			gaps_changed()
		end
	end

	-- The chats under a lead its row opens on: what waits on you first, then what runs, then the newest; the open one always.
	local function foremost(kin: { Session }): { Session }
		if #kin <= 1 then
			return kin
		end
		local now, made = os.time(), sort:peek() == "created"
		local open_id, naming = selected:get(), session_renaming:get()
		local rank: { [string]: number } = {}
		local age: { [string]: number } = {}
		local at: { [string]: number } = {}
		for i, s in kin do
			local st = s.status
			rank[s.id] = if st == "input" or st == "approval" then 1 elseif st == "failed" then 2 elseif st == "working" then 3 elseif st == "done" then 4 else 5
			age[s.id] = age_at(s, made, now)
			at[s.id] = i
		end
		local all = table.clone(kin)
		table.sort(all, function(a: Session, b: Session): boolean
			if rank[a.id] ~= rank[b.id] then
				return rank[a.id] < rank[b.id]
			elseif age[a.id] ~= age[b.id] then
				return age[a.id] < age[b.id]
			end
			return at[a.id] < at[b.id]
		end)
		local out = { table.unpack(all, 1, KIDS_FIRST) }
		for i = KIDS_FIRST + 1, #all do
			if all[i].id == naming or (all[i].id == open_id and naming == nil) then
				out[KIDS_FIRST] = all[i]
			end
		end
		return out
	end
	-- Those marked done go to the end of where they stand.
	local function sunk(all: { Session }): { Session }
		local out: { Session } = {}
		local done: { Session } = {}
		for _, s in all do
			table.insert(if s.settled and not is_live(s) then done else out, s)
		end
		for _, s in done do
			table.insert(out, s)
		end
		return out
	end

	local function build_shape(by: Organize, act: boolean?): Shape
		fold.shape:get()
		dnd.gaps_shape:get()
		local d = dnd.drag:get()
		local fam = family:get()
		local placed = fam.placed
		local items: { Item } = {}
		local counts: { [string]: number } = {}
		-- (The block being filled: every row added meanwhile is its.)
		local block: string? = nil
		local function add(it: Item)
			it.block = block
			table.insert(items, it)
		end
		local function tall(h: number): () -> number
			return function(): number
				return h
			end
		end
		local function gap_rows(list: string, index: number, chain: { Fold }, place: string)
			for _, g in dnd.gaps do
				if g.list == list and g.index == index then
					add({ kind = "gap", key = `gap:{list}:{index}`, place = place, chain = chain, gap = g, base = tall(0) })
				end
			end
		end
		local keep = keep_active:get()
		local open_id = selected:get()
		-- In a state: never behind a group's Show N more, and kept as the group folds when asked to be.
		-- (A delegated chat's Done is counted on the group's header instead.)
		local function in_state(s: Session): boolean
			return s.status ~= nil and not (s.delegated == true and s.status == "done")
		end
		local function peeks(s: Session): boolean
			return keep and in_state(s)
		end
		local function folding(outer: { Fold }, f: Fold): (s: Session) -> { Fold }?
			local inside = table.clone(outer)
			table.insert(inside, f)
			return function(s: Session): { Fold }?
				if peeks(s) then
					return outer
				end
				return if f.present then inside else nil
			end
		end
		-- What stands under a lead, while it is open.
		local function kid_rows(s: Session, kin: { Session }, chain: { Fold }, place: string, list: string, index: number)
			local f = fold.more(`kids:{s.id}`)
			if not f.present then
				return
			end
			local inside = table.clone(chain)
			table.insert(inside, f)
			local first = foremost(kin)
			local past = #kin - #first
			for i, c in first do
				add({ kind = "session", key = `s:{c.id}`, place = place, chain = inside, s = c, list = list, index = index, kid = true, tail = i == #first and past == 0, base = tall(KID) })
			end
			if past > 0 then
				add({ kind = "threads", key = `threads:{s.id}`, place = place, chain = inside, s = s, list = list, index = index, n = past, kid = true, tail = true, base = tall(KID) })
			end
		end
		local function sessions_rows(list: string, all: { Session }, chain: { Fold }, place: string, chain_of: ((s: Session) -> { Fold }?)?)
			local j = 0
			for _, s in all do
				local c = if chain_of then chain_of(s) else chain
				if not c then
					continue
				end
				local dragged = d ~= nil and d.id == s.id
				if not dragged then
					j += 1
					gap_rows(list, j, chain, place)
				end
				local kin = fam.kids[s.id]
				local index = if dragged then j + 1 else j
				add({ kind = "session", key = `s:{s.id}`, place = place, chain = c, s = s, list = list, index = index, kin = kin, base = tall(row_h(kin)) })
				if kin and not dragged then
					kid_rows(s, kin, c, place, list, index)
				end
			end
			gap_rows(list, j + 1, chain, place)
			counts[list] = j
		end
		local function space(key: string, chain: { Fold }, place: string)
			add({ kind = "space", key = `space:{key}`, place = place, chain = chain, base = tall(BLOCK_GAP) })
		end
		-- A label over rows that stand in no block.
		local function title(it: Item)
			local over = items[#items]
			if over and over.kind ~= "space" then
				space(it.key, it.chain, it.place)
			end
			it.base = tall(LABEL)
			add(it)
		end
		local function drop_row(chain: { Fold }, place: string, text: string)
			add({ kind = "drop", key = `drop:{place}`, place = place, chain = chain, text = text, base = tall(DROP) })
		end

		-- (One row a key, the first: zgx's list panics on a key repeated, as a
		-- chat the host names twice, or pinned and in a section, would give.)
		local function shaped(): Shape
			local kept: { Item } = {}
			local at: { [string]: number } = {}
			for _, it in items do
				if not at[it.key] then
					table.insert(kept, it)
					at[it.key] = #kept
				end
			end
			return { items = kept, at = at, counts = counts }
		end

		-- The list's rows as they're laid out (every place's added).
		local function finish(): Shape
			local t = fold.clock:peek()
			local view = view_h + 2 * ROW
			if view < 600 then
				view = 600
			end
			local seen: { [Fold]: boolean } = {}
			for _, it in items do
				for _, f in it.chain do
					seen[f] = true
				end
			end
			for f in seen do
				if t < f.h.at + f.h.delay + f.h.dur then
					local kept: { Item } = {}
					local run, inside, rest, rest_chain, rest_place, rest_block = 0, false, 0, nil :: { Fold }?, nil :: string?, nil :: string?
					local spans = 0
					local function stand_in()
						spans += 1
						local h = rest
						table.insert(kept, { kind = "rest", key = if spans == 1 then `rest:{f.key}` else `rest:{spans}:{f.key}`, place = rest_place :: string, chain = rest_chain :: { Fold }, block = rest_block, base = tall(h) })
						inside, rest, rest_chain, rest_place, rest_block = false, 0, nil, nil, nil
					end
					for _, it in items do
						local holds = table.find(it.chain, f) ~= nil
						if holds and run >= view then
							rest += it.base()
							if not rest_chain then
								local upto: { Fold } = {}
								for _, c in it.chain do
									table.insert(upto, c)
									if c == f then
										break
									end
								end
								rest_chain = upto
								rest_place, rest_block = it.place, it.block
							end
							inside = true
						else
							if inside and not holds then
								stand_in()
							end
							if holds then
								run += it.base()
							end
							table.insert(kept, it)
						end
					end
					if inside then
						stand_in()
					end
					items = kept
				end
			end
			return shaped()
		end

		local function zoned(chain: { Fold }, for_drag: boolean): { Fold }
			if for_drag and dnd.zone then
				local out = { dnd.zone :: Fold }
				for _, f in chain do
					table.insert(out, f)
				end
				return out
			end
			return chain
		end
		-- One of your groups, on its block. (Folded, it hides every chat it has, but those in a state while "Active
		-- when collapsed" is on.)
		local function group_block(sec: Section, own: { Session }, outer: { Fold }, for_drag: boolean)
			local f = fold.section(sec.id)
			local inner = table.clone(outer)
			table.insert(inner, f)
			local all = sunk(own)
			block = sec.id
			add({ kind = "own", key = `own:{sec.id}`, place = sec.id, chain = zoned(outer, for_drag), sec = sec, own = all, base = tall(HEAD) })
			sessions_rows(sec.id, all, inner, sec.id, folding(outer, f))
			if f.present and #all == 0 then
				drop_row(zoned(inner, for_drag), sec.id, "ds.sidebar.drop_sessions")
			end
			block = nil
			space(sec.id, zoned(outer, for_drag), sec.id)
		end
		local narrow = props.narrowed ~= nil and props.narrowed()
		-- (Pinned ones first, else as you put them.)
		local groups: { Section } = {}
		for _, pinned in { true, false } do
			for _, sec in fam.groups do
				if (sec.pinned == true) == pinned then
					table.insert(groups, sec)
				end
			end
		end
		-- The groups the list shows, with their chats there.
		local function blocks(): { { sec: Section, own: { Session } } }
			local out = {}
			for _, sec in groups do
				local own: { Session } = {}
				for _, s in sessions_of(sec.sessions) do
					if placed[s.id] == sec.id then
						table.insert(own, s)
					end
				end
				if #own > 0 or not narrow or d ~= nil or fresh[sec.id] then
					table.insert(out, { sec = sec, own = own })
				end
			end
			return out
		end
		-- Under a header, which has said what they are.
		local function block_rows(all: { { sec: Section, own: { Session } } }, f: Fold)
			if not f.present then
				return
			end
			for _, b in all do
				local over = items[#items]
				if over and over.kind ~= "space" and over.kind ~= "title" then
					space(`over:{b.sec.id}`, { f }, "regular")
				end
				group_block(b.sec, b.own, { f }, narrow and #b.own == 0)
			end
		end
		local shelved = by == "inbox" and not act
		local held: { [string]: { { sec: Section, own: { Session } } } } = { pinned = {}, inbox = {}, working = {}, settled = {} }
		-- Where chats stand for what is in them: Working while one there works and none asks you, else `shelf`.
		local function shelf_of(all: { Session }, shelf: string): string
			local works = false
			local function asks(s: Session): boolean
				works = works or s.shelf == "working"
				return s.status == "input" or s.status == "approval"
			end
			for _, s in all do
				if asks(s) then
					return "inbox"
				end
				for _, c in fam.kids[s.id] or {} do
					if asks(c) then
						return "inbox"
					end
				end
			end
			return if works then "working" else shelf
		end
		if shelved then
			for _, b in blocks() do
				table.insert(held[if b.sec.pinned then "pinned" else shelf_of(b.own, "inbox")], b)
			end
		end
		local pins = sunk(sessions_of(fam.pinned))
		if #pins + #held.pinned > 0 or d ~= nil then
			local f = fold.pinned()
			local for_drag = #pins + #held.pinned == 0
			title({ kind = "title", key = "title:pinned", place = "pinned", chain = zoned({}, for_drag), title = "ds.sidebar.pinned", n = #pins + #held.pinned, fold = fold.pinned, open = fold.pins_open, base = tall(LABEL) })
			sessions_rows("pinned", pins, { f }, "pinned", folding({}, f))
			if f.present and for_drag then
				drop_row(zoned({ f }, for_drag), "pinned", "ds.sidebar.drop_to_pin")
			end
			block_rows(held.pinned, f)
			if items[#items].kind ~= "space" then
				space("pinned", zoned({}, for_drag), "pinned")
			end
		end
		local held_drafts = if props.drafts then props.drafts() else {}
		if #held_drafts > 0 then
			local f = fold.group("::drafts")
			title({ kind = "title", key = "title:drafts", place = "regular", chain = {}, title = "ds.sidebar.drafts", n = #held_drafts, fold = function(): Fold
				return fold.group("::drafts")
			end, open = opened["::drafts"], base = tall(LABEL) })
			if f.present then
				for _, held_draft in held_drafts do
					add({ kind = "draft", key = `draft:{held_draft.id}`, place = "regular", chain = { f }, draft = held_draft, base = tall(ROW) })
				end
			end
			space("drafts", {}, "regular")
		end
		-- The Activity view: one list (every session not pinned, the one back
		-- last first), then its shelves at the list's foot, each folded until
		-- opened: Working, Asleep, Archived. A group sits where its newest chat
		-- would, and goes to Working with a chat that works there.
		if act then
			local list: { Session } = {}
			local shelved: { [string]: { Session } } = { working = {}, asleep = {} }
			local group_of: { [string]: Section } = {}
			for _, sec in groups do
				for _, id in sec.sessions do
					if placed[id] == sec.id then
						group_of[id] = sec
					end
				end
			end
			local working_groups: { [string]: boolean } = {}
			local needy_groups: { [string]: boolean } = {}
			for _, s in index:get().everything do
				local g = group_of[s.id]
				if g and s.shelf == "working" then
					working_groups[g.id] = true
				end
				if g and (s.status == "input" or s.status == "approval" or s.status == "failed") then
					needy_groups[g.id] = true
				end
			end
			for _, s in index:get().everything do
				local g = group_of[s.id]
				if placed[s.id] and not g then
					continue
				end
				local shelf = s.shelf
				if g and shelf ~= "asleep" then
					shelf = if working_groups[g.id] and not needy_groups[g.id] then "working" else nil
				end
				local on = if shelf then shelved[shelf] else nil
				table.insert(on or list, s)
			end
			local function ranked(all: { Session }): { Session }
				table.sort(all, function(a: Session, b: Session): boolean
					local x, y = a.rank or 0, b.rank or 0
					if x ~= y then
						return x > y
					end
					return a.id < b.id
				end)
				return all
			end
			local function grouped_rows(key: string, all: { Session }, chain: { Fold })
				local loose: { Session } = {}
				local runs = 0
				local done: { [string]: boolean } = {}
				local function flush()
					if #loose > 0 or runs == 0 then
						runs += 1
						sessions_rows(if runs == 1 then key else `{key}:{runs}`, loose, chain, "regular")
						loose = {}
					end
				end
				for _, s in all do
					local g = group_of[s.id]
					if not g then
						table.insert(loose, s)
					elseif not done[g.id] then
						done[g.id] = true
						local members: { Session } = {}
						for _, m in all do
							if group_of[m.id] == g then
								table.insert(members, m)
							end
						end
						flush()
						local over = items[#items]
						if over and over.kind ~= "space" then
							space(`over:{g.id}`, chain, "regular")
						end
						group_block(g, members, chain, false)
					end
				end
				flush()
			end
			local lf = fold.activity()
			title({ kind = "title", key = "title:activity", place = "regular", chain = {}, title = "ds.sidebar.activity", n = #list, fold = fold.activity, open = fold.activity_open, base = tall(LABEL) })
			if lf.present then
				grouped_rows("activity", ranked(list), { lf })
			end
			local shelves = {
				{ key = "working", title = "ds.sidebar.working", sessions = ranked(shelved.working) },
				{ key = "asleep", title = "ds.sidebar.asleep", sessions = ranked(shelved.asleep) },
			}
			local stored: { Session } = if props.archived then follow(props.archived, {} :: { Session }) else {}
			if #shelved.working + #shelved.asleep + #stored > 0 then
				add({ kind = "spacer", key = "spacer", place = "regular", chain = {}, base = tall(0) })
			end
			for _, one in shelves do
				if #one.sessions > 0 then
					local key = one.key
					local f = fold.shelf(key)
					title({ kind = "title", key = `title:{key}`, place = "regular", chain = {}, title = one.title, n = #one.sessions, fold = function(): Fold
						return fold.shelf(key)
					end, open = fold.shelf_open(key), base = tall(LABEL) })
					if f.present then
						if key == "working" then
							grouped_rows(key, one.sessions, { f })
						else
							sessions_rows(key, one.sessions, { f }, "regular")
						end
					end
				end
			end
			if #stored > 0 then
				local af = fold.shelf("archived")
				title({ kind = "title", key = "title:archived", place = "archived", chain = {}, title = "ds.sidebar.archived", n = #stored, fold = function(): Fold
					return fold.shelf("archived")
				end, open = fold.shelf_open("archived"), base = tall(LABEL) })
				if af.present then
					local n = math.min(#stored, fold.shelf_shown:get())
					sessions_rows("archived", { table.unpack(stored, 1, n) }, { af }, "archived")
					if #stored > n then
						add({ kind = "more", key = "more:archived", place = "archived", chain = { af }, n = #stored - n, base = tall(KID) })
					end
				end
			end
			return finish()
		end
		if shelved then
			local shelves: { [string]: { Session } } = { inbox = {}, working = {}, settled = {} }
			for _, s in index:get().everything do
				if not placed[s.id] then
					table.insert(shelves[shelf_of({ s }, s.shelf or "inbox")], s)
				end
			end
			for _, list in shelves do
				table.sort(list, function(a: Session, b: Session): boolean
					local x, y = a.rank or 0, b.rank or 0
					if x ~= y then
						return x > y
					end
					return a.id < b.id
				end)
			end
			local function shelf_rows(name: string, title_key: string, paged: boolean)
				local list, groups_here = shelves[name], held[name]
				if #list + #groups_here == 0 then
					return
				end
				local key = `inbox:{name}`
				local f = fold.group(key)
				title({ kind = "title", key = `title:{key}`, place = "regular", chain = {}, title = title_key, n = #list + #groups_here, own = list, fold = function(): Fold
					return fold.group(key)
				end, open = opened[key], base = tall(LABEL), mark_read = name == "inbox", clears = name == "settled" })
				block_rows(groups_here, f)
				local shown = list
				local left = 0
				if paged then
					local n = settled_shown:get()
					local renaming_id = session_renaming:get()
					local cut: { Session } = {}
					for i, s in list do
						if i <= n or s.id == open_id or s.id == renaming_id then
							table.insert(cut, s)
						else
							left += 1
						end
					end
					shown = cut
				end
				sessions_rows(key, shown, { f }, "regular", function(s: Session): { Fold }?
					if s.id == open_id then
						return {}
					end
					return if f.present then { f } else nil
				end)
				if left > 0 and f.present then
					add({ kind = "more", key = "more:settled", place = "regular", chain = { f }, n = math.min(left, SHELF_MORE), page = settled_shown, base = tall(KID) })
				end
			end
			shelf_rows("working", "ds.sidebar.working", false)
			shelf_rows("inbox", "ds.sidebar.inbox", false)
			shelf_rows("settled", "ds.sidebar.settled", true)
			return shaped()
		end
		for _, b in blocks() do
			group_block(b.sec, b.own, {}, narrow and #b.own == 0)
		end
		-- The groups.
		local all_groups = groups_of(by, placed)
		local gs: { Group } = {}
		local empties: { Group } = {}
		local show_empties = fold.empties_shown()
		for _, g in all_groups do
			if g.unused and not show_empties then
				continue
			end
			if not g.empty then
				table.insert(gs, g)
			elseif show_empties then
				table.insert(empties, g)
			end
		end
		if by == "none" then
			-- (Named only beside something else: alone, the list needs no word for itself.)
			local all = sunk(listed(gs[1].sessions))
			local chain: { Fold } = {}
			if #items > 0 and #all > 0 then
				local gf = fold.groups()
				title({ kind = "title", key = "title:groups", place = "regular", chain = {}, title = "ds.sidebar.loose", n = #all, own = all, fold = fold.groups, open = fold.groups_open, base = tall(LABEL) })
				chain = { gf }
			end
			local f = chain[1]
			if not f or f.present then
				sessions_rows("all", all, chain, "regular")
			end
		else
			-- A group's header, then what's under it: its sessions (its first
			-- few, then "Show N more"), or with two levels on, its inner
			-- groups', each a label in the same block. `chain`: the
			-- header's folds; `only_peeks`: its group folded away above it,
			-- only those in a state (and their groups) still listed.
			local function emit_group(g: Group, chain: { Fold }, only_peeks: boolean, inner: boolean)
				local f = fold.group(g.key)
				if not inner then
					block = g.key
				end
				add({ kind = "group", key = `group:{g.key}`, place = "regular", chain = chain, g = g, own = listed(g.sessions), inner = inner, base = tall(if inner then LABEL else HEAD) })
				local inside = table.clone(chain)
				table.insert(inside, f)
				local open_now = f.present and not only_peeks
				if g.children then
					local within: { [Group]: boolean } = {}
					local past = 0
					local peeking: { [Group]: boolean } = {}
					for i, c in g.children do
						local shows = i <= GROUP_FIRST
						for _, sess in listed(c.sessions) do
							if peeks(sess) then
								peeking[c] = true
							end
							if sess.id == open_id or in_state(sess) then
								shows = true
							end
						end
						if shows then
							within[c] = true
						else
							past += 1
						end
					end
					local pkey = `{g.key}/groups`
					local xf = if past > 0 then fold.more(pkey) else nil
					local more_chain = table.clone(inside)
					if xf then
						table.insert(more_chain, xf)
					end
					for _, c in g.children do
						if open_now and within[c] then
							emit_group(c, inside, false, true)
						elseif open_now and xf and xf.present then
							emit_group(c, more_chain, false, true)
						elseif not open_now and peeking[c] then
							emit_group(c, {}, true, true)
						end
					end
					if past > 0 and open_now then
						add({ kind = "pager", key = `more:{pkey}`, pkey = pkey, place = "regular", chain = inside, g = g, n = past, base = tall(KID) })
					end
				else
					local all = sunk(listed(g.sessions))
					local within: { [string]: boolean } = {}
					local past = 0
					for i, sess in all do
						if i <= GROUP_FIRST or sess.id == open_id or in_state(sess) then
							within[sess.id] = true
						else
							past += 1
						end
					end
					local xf = if past > 0 then fold.more(g.key) else nil
					sessions_rows(g.key, all, inside, "regular", function(sess: Session): { Fold }?
						if peeks(sess) then
							return {}
						elseif only_peeks or not f.present then
							return nil
						elseif within[sess.id] then
							return inside
						elseif xf and xf.present then
							local more = table.clone(inside)
							table.insert(more, xf)
							return more
						end
						return nil
					end)
					if past > 0 and open_now then
						add({ kind = "pager", key = `more:{g.key}`, place = "regular", chain = inside, g = g, n = past, base = tall(KID) })
					end
				end
				if not inner then
					block = nil
					space(g.key, chain, "regular")
				end
			end
			for _, g in gs do
				emit_group(g, {}, false, false)
			end
			if #empties > 0 then
				local ef = fold.empties()
				add({ kind = "empties", key = "empties", place = "regular", chain = {}, n = #empties, gs = empties, base = tall(TITLE) })
				if ef.present then
					space("empties", { ef }, "regular")
					for _, g in empties do
						emit_group(g, { ef }, false, false)
					end
				end
			end
		end
		if d ~= nil then
			local any_regular = false
			for _, s in index:get().everything do
				if not placed[s.id] then
					any_regular = true
					break
				end
			end
			if not any_regular then
				drop_row({}, "regular", "ds.sidebar.drop_to_unpin")
			end
		end
		-- The Archived shelf, last, while it's shown and has any: its first
		-- few, and a row for more.
		local shelf: { Session } = if props.archived and details.archived and details.archived:get()
			then follow(props.archived, {} :: { Session })
			else {}
		if #shelf > 0 then
			local af = fold.archived()
			title({ kind = "title", key = "title:archived", place = "archived", chain = {}, title = "ds.sidebar.archived", n = #shelf, fold = fold.archived, open = fold.archived_open, base = tall(LABEL) })
			if af.present then
				local n = math.min(#shelf, fold.shelf_shown:get())
				sessions_rows("archived", { table.unpack(shelf, 1, n) }, { af }, "archived")
				if #shelf > n then
					add({ kind = "more", key = "more:archived", place = "archived", chain = { af }, n = #shelf - n, base = tall(KID) })
				end
			end
		end
		return finish()
	end

	local function hover_at(sh: Shape, heights: { number }, top_y: number, y: number)
		local cy = y - top_y + list_offset:peek()
		local top = 0
		local hit: Item? = nil
		local dy, hh = 0, 0
		for i, it in sh.items do
			local h = heights[i] or 0
			if cy < top + h or i == #sh.items then
				hit, dy, hh = it, cy - top, h
				break
			end
			top += h
		end
		if not hit then
			dnd.set_over(nil)
			return
		end
		local it = hit :: Item
		if it.place == "regular" then
			dnd.set_over({ list = "regular", index = 0 })
			return
		end
		local list = it.place
		local index: number
		if it.kid then
			index = (it.index :: number) + 1
		elseif it.kind == "session" then
			index = if dy < hh / 2 then it.index :: number else (it.index :: number) + 1
			local d = dnd.drag:peek()
			if d and it.s and it.s.id == d.id then
				index = it.index :: number
			end
		elseif it.kind == "gap" then
			index = (it.gap :: Gap).index
		elseif it.kind == "title" or it.kind == "own" then
			index = 1
		else
			index = (sh.counts[list] or 0) + 1
		end
		dnd.set_over({ list = list, index = index })
	end
	local function section_drop(sh: Shape, heights: { number }, top_y: number, y: number, moving_id: string)
		local cy = y - top_y + list_offset:peek()
		local top = 0
		local blocks: { { id: string, from: number, to: number } } = {}
		for i, it in sh.items do
			local h = heights[i] or 0
			if it.kind == "own" then
				table.insert(blocks, { id = (it.sec :: Section).id, from = top, to = top + h })
			elseif #blocks > 0 and it.place == blocks[#blocks].id then
				blocks[#blocks].to = top + h
			end
			top += h
		end
		local target, after = nil :: string?, false
		for _, b in blocks do
			if cy < b.to or b == blocks[#blocks] then
				target, after = b.id, cy > (b.from + b.to) / 2
				break
			end
		end
		if not target or target == moving_id then
			return
		end
		if props.can_place and not props.can_place("section") then
			return
		end
		sections_edit(function(all: { Section }): { Section }
			local moved: Section? = nil
			local rest: { Section } = {}
			for _, other in all do
				if other.id == moving_id then
					moved = other
				else
					table.insert(rest, other)
				end
			end
			if not moved then
				return all
			end
			for i, other in rest do
				if other.id == target then
					table.insert(rest, if after then i + 1 else i, moved)
					break
				end
			end
			return rest
		end)
	end

	local function pin_icon(pins: Sessions): Node
		local pin_hovered = ui.use_state(false)
		local flyout_open = flyout.state(pin_hovered)
		local function pinned(): string
			return locale.s("ds.sidebar.pinned")
		end
		local pin = row {
			name = pinned,
			hovered = pin_hovered,
			lead = group_tile(QUIET, Icon { name = "pin", size = 12 }, pins, function(): boolean
				return railed()
			end),
			words = ui.div {},
			selected = function(): boolean
				return railed() and holds(pins)
			end,
			on_click = function()
				flyout.toggle(flyout_open)
			end,
		}
		return fly(pinned, pins, "none", flyout_open, pin)
	end

	local function lifted(h: number, ...: Node): Node
		local card: ContainerProps = {
			w = room_now() - PAD * 2,
			h = h,
			px = "$space.2",
			gap = "$space.2",
			items = "center",
			rounded = "$radius.md",
			...,
		}
		Glass.style(card, "menu")
		return ui.row(card)
	end

	-- One of your groups: its name (typed in place as it's renamed), its chats' states while it's folded, and under
	-- the pointer Mark done, Archive, New chat and its menu. (`now`: the group as it stands; the row is the group's
	-- for as long as it is there, renamed or refilled.)
	local function own_title(id: string, now: () -> Item): Node
		local function sec_now(): Section
			return now().sec :: Section
		end
		local function own(): { Session }
			return now().own or {}
		end
		local function open(): boolean
			return not folded:get()[id]
		end
		local hovered = ui.use_state(false)
		local menu_open = ui.use_state(false)
		local function unread(): { string }
			local out: { string } = {}
			for _, s in own() do
				if s.status == "done" then
					table.insert(out, s.id)
				end
			end
			return out
		end
		local function may(): boolean
			return not props.can_place or props.can_place("section")
		end
		local function rename()
			if may() then
				group_renaming:set(id)
			end
		end
		local function to_top()
			if not may() then
				return
			end
			sections_edit(function(all: { Section }): { Section }
				local rest: { Section } = {}
				local pinned = false
				for _, other in all do
					if other.id == id then
						table.insert(rest, 1, other)
					else
						table.insert(rest, other)
						pinned = pinned or other.pinned == true
					end
				end
				-- (Pinned groups stand first: to be over them is to be one.)
				rest[1].pinned = pinned or rest[1].pinned
				return rest
			end)
		end
		local function read_all()
			if props.on_group_read then
				props.on_group_read(unread())
			end
		end
		local function ungroup()
			if not may() then
				return
			end
			sections_edit(function(all: { Section }): { Section }
				local kept: { Section } = {}
				for _, other in all do
					if other.id ~= id then
						table.insert(kept, other)
					end
				end
				return kept
			end)
		end
		local function entries(): { ContextMenu.Entry }
			local out: { ContextMenu.Entry } = {
				{ label = locale.s("ds.sidebar.rename"), icon = "pen", on_select = rename },
				{ label = locale.s("ds.sidebar.to_top"), icon = "arrow-up", on_select = to_top },
			}
			local unseen = #unread()
			if unseen > 0 and props.on_group_read then
				table.insert(out, { label = locale.s("ds.sidebar.group_read"), icon = "lucide-check", shortcut = tostring(unseen), on_select = read_all })
			end
			table.insert(out, { separator = true })
			local n, main = 0, false
			if props.clears then
				n, main = props.clears(id)
			end
			if n > 0 then
				table.insert(out, {
					label = locale.s(if main then "ds.sidebar.archive_rest" else "ds.sidebar.archive_threads"),
					icon = "archive-minimalistic",
					shortcut = tostring(n),
					on_select = function()
						if props.on_clear then
							props.on_clear(id)
						end
					end,
				})
			end
			table.insert(out, { label = locale.s("ds.sidebar.ungroup"), icon = "folder", on_select = ungroup })
			return out
		end
		local dots = ui.div {
			ui.presence(function(): string
				return if menu_open:get() then "lit" else ""
			end, function(lit: string): Node
				return ui.div {
					rounded = "$zeron.corner.6",
					bg = if lit == "lit" then "$hover" else nil,
					head_action("more-horizontal", locale.s("ds.sidebar.section_options"), function()
						menu_open:set(true)
					end),
				}
			end),
		}
		Menu.hold_while(menu_open)
		local menu = ui.menu(Menu.panel {
			open = menu_open,
			anchor = dots,
			label = locale.t("ds.sidebar.section_options"),
			placement = { side = "bottom", align = "end", offset = 4 },
			w = 210,
			build = function(): Node
				local rows: { any } = { w_full = true, p = "$space.1", gap = "$zeron.list.gap" }
				for _, e in entries() do
					if e.separator then
						table.insert(rows, Menu.Rule())
					else
						local pick = e.on_select :: () -> ()
						table.insert(rows, menu_item(e.icon :: any, e.label :: string, function()
							menu_open:set(false)
							pick()
						end, nil, e.shortcut :: string?))
					end
				end
				return ui.column(rows)
			end,
		})
		local draft = ui.use_state("")
		local function renamed(keep: boolean)
			if group_renaming:peek() ~= id then
				return
			end
			group_renaming:set(nil)
			local v = string.sub(string.match(draft:peek(), "^%s*(.-)%s*$") or "", 1, 120)
			if keep and v ~= "" and v ~= sec_now().name then
				sections_edit(function(all: { Section }): { Section }
					for _, other in all do
						if other.id == id then
							other.name = v
						end
					end
					return all
				end)
			end
		end
		local mark, archive = group_actions(own)
		local head = heading {
			name = function(): string
				return sec_now().name
			end,
			block = true,
			open = open,
			on_toggle = function()
				fold.set(fold.section(id), not open())
			end,
			hovered = hovered,
			hot = function(): boolean
				return hovered:get() or menu_open:get()
			end,
			editing = function(): boolean
				return group_renaming:get() == id
			end,
			editor = name_input {
				value = draft,
				label = "ds.sidebar.section_name",
				size = "$font.size.md",
				start = function(): string
					return sec_now().name
				end,
				editing = function(): boolean
					return group_renaming:peek() == id
				end,
				done = renamed,
			},
			says = ui.show(function(): boolean
				return not open()
			end, group_says(own)),
			actions = {
				mark,
				archive,
				head_action("plus", locale.s("ds.sidebar.new_chat_group"), function()
					if props.on_new then
						props.on_new(nil, nil, id)
					end
				end),
				menu,
			},
			drag = {
				on_drag = function(): any
					if group_renaming:peek() == id then
						return nil
					end
					dnd.held:set(true)
					return { section = id }
				end,
				on_drag_end = function()
					dnd.held:set(false)
					dnd.drag_y = nil
				end,
				drag_preview = function()
					-- (A long name fades at the card's end, as on its row.)
					return lifted(HEAD, FadeText { sec_now().name, literal = true, grow = 1, text_size = "$font.size.md", weight = "$font.weight.semibold", color = "$text.primary" })
				end,
			},
		}
		return ContextMenu {
			label = locale.t("ds.sidebar.section_options"),
			ring = "$radius.md",
			w_full = true,
			shrink = 0,
			items = entries,
			head,
		}
	end

	-- A project's or a device's group: as one of yours, its tile before its name. An inner one's is a label.
	local function group_head(g: Group, now: () -> Item): Node
		local function group_now(): Group
			return now().g or g
		end
		local function own(): { Session }
			return now().own or {}
		end
		local open = opened[g.key]
		local mark, archive = group_actions(own)
		local actions: { Node } = { mark, archive }
		if g.new_in then
			table.insert(actions, new_corner(g, group_now))
		end
		local inner = now().inner == true
		local header = heading {
			name = function(): string
				local n = group_now().name
				return named(g.key, if type(n) == "function" then n() else n)
			end,
			block = not inner,
			provide = if g.project then { project = g.project } else nil,
			aside = g.aside,
			lead = g.tile(function(): boolean
				return false
			end, own),
			lead_shows = g.shows_tile,
			open = function(): boolean
				return open:get()
			end,
			on_toggle = function()
				fold.set(fold.group(g.key), not open:peek())
			end,
			says = ui.show(function(): boolean
				return not open:get()
			end, group_says(own)),
			actions = actions,
		}
		-- A project's: its menu on a right click (Zeron's Rename…, Remove…).
		local project, menu = g.project, props.project_menu
		if project and menu then
			header = ContextMenu {
				label = locale.t("ds.sidebar.project_actions"),
				ring = "$radius.md",
				w_full = true,
				shrink = 0,
				items = function()
					return menu(project)
				end,
				header,
			}
		end
		return header
	end

	local list_total = 0
	local order = ui.use_state({} :: { string })
	local live: { shape: Shape?, heights: { number } } = { shape = nil, heights = {} }
	local function the_list(by: Organize, act: boolean?): Node
		local current: Shape = { items = {}, at = {}, counts = {} }
		local version = 0
		local laid: { shape: Shape?, heights: { number } } = { shape = nil, heights = {} }
		local grows: { [string]: Anim } = {}
		local going: { [string]: { it: Item, after: string? } } = {}
		local pending: { [string]: number }? = nil
		local GLIDES: { [string]: boolean } = { session = true, group = true, own = true, space = true, threads = true, draft = true, pager = true, empties = true }
		local function quiet(): boolean
			local away = not is_island and collapsed:peek() and shown_w:peek() <= 0
			return dnd.drag:peek() == nil and dnd.starting == nil and not away
		end
		local function settled(it: Item, t: number): boolean
			for _, f in it.chain do
				if t < f.h.at + f.h.delay + f.h.dur then
					return false
				end
			end
			return true
		end
		local function folding(s: Shape): boolean
			for _, it in s.items do
				if it.kind == "rest" then
					return true
				end
			end
			return false
		end
		local function stood(s: Shape, hs: { number }, t: number): { [string]: number }
			local out: { [string]: number } = {}
			local y = 0
			for i, it in s.items do
				local a = dnd.slides[it.key]
				out[it.key] = y + (if a then value(a, t) else 0)
				y += laid_h(hs[i])
			end
			return out
		end
		local function ease_to(a: Anim?, from: number, to: number, on_done: (() -> ())?): Anim
			local n = fold.anim(a or still(from), to, motion.LIST.duration, 0, on_done)
			n.css = true
			return n
		end
		local function reshaped(old: Shape?, hs: { number }, next: Shape): Shape
			local t = fold.clock:peek()
			if old and quiet() and not folding(old) and not folding(next) then
				local was_at = old.at
				local after: string? = nil
				for i, it in old.items do
					local key = it.key
					if next.at[key] then
						if going[key] then
							going[key] = nil
							grows[key] = ease_to(grows[key], 1, 1, nil)
						end
					elseif not going[key] and GLIDES[it.kind] and not it.leaving and (hs[i] or 0) > 0.5 and settled(it, t) then
						local left = table.clone(it)
						left.leaving = true
						local g: Anim
						g = ease_to(it.grow, 1, 0, function()
							if grows[key] == g then
								grows[key] = nil
								going[key] = nil
								fold.shape:set(fold.shape:peek() + 1)
							end
						end)
						grows[key] = g
						going[key] = { it = left, after = after }
					end
					if next.at[key] or going[key] then
						after = key
					end
				end
				for _, it in next.items do
					if not was_at[it.key] and GLIDES[it.kind] and settled(it, t) then
						local key = it.key
						local g: Anim
						g = ease_to(nil, 0, 1, function()
							if grows[key] == g then
								grows[key] = nil
							end
						end)
						grows[key] = g
					end
				end
			end
			local items = table.clone(next.items)
			local placed: { [string]: boolean } = {}
			for _, it in items do
				placed[it.key] = true
			end
			local left = 0
			for key in going do
				if placed[key] then
					going[key] = nil
				else
					left += 1
				end
			end
			while left > 0 do
				local moved = false
				for key, g in going do
					if not placed[key] and (g.after == nil or placed[g.after]) then
						local at = 1
						if g.after then
							for i, it in items do
								if it.key == g.after then
									at = i + 1
									break
								end
							end
						end
						table.insert(items, at, g.it)
						placed[key] = true
						left -= 1
						moved = true
					end
				end
				if not moved then
					for key in going do
						if not placed[key] then
							going[key] = nil
							grows[key] = nil
						end
					end
					break
				end
			end
			local at: { [string]: number } = {}
			for i, it in items do
				it.grow = grows[it.key]
				at[it.key] = i
			end
			return { items = items, at = at, counts = next.counts }
		end
		local shaped = ui.computed(function(): number
			local old = laid.shape
			local t = fold.clock:peek()
			local before = if old and quiet() then stood(old, laid.heights, t) else nil
			current = reshaped(old, laid.heights, build_shape(by, act == true))
			pending = before
			version += 1
			return version
		end)
		local sh = {
			get = function(_): Shape
				shaped:get()
				return current
			end,
			peek = function(_): Shape
				shaped:peek()
				return current
			end,
		}
		ui.effect(function()
			local s = sh:get()
			if (act == true) ~= act_peek() or (not act and by ~= by_peek()) then
				return
			end
			local ids: { string } = {}
			local shown: { string } = {}
			local picks: { string } = {}
			for _, it in s.items do
				-- (One leaving is gone already, for the keys.)
				if it.kind == "session" and not it.leaving and it.place ~= "archived" then
					local id = (it.s :: Session).id
					table.insert(ids, id)
					local open = true
					for _, f in it.chain or {} do
						open = open and (f :: Fold).is_open()
					end
					if open then
						table.insert(shown, id)
						if it.list ~= "archived" then
							table.insert(picks, id)
						end
					end
				end
			end
			local function put(into: State<{ string }>, list: { string })
				local was = into:peek()
				local same = #was == #list
				for i = 1, if same then #list else 0 do
					if was[i] ~= list[i] then
						same = false
						break
					end
				end
				if not same then
					into:set(list)
				end
			end
			put(order, ids)
			mark.pickable = picks
			if props.order then
				put(props.order, shown)
			end
			-- (Those picked out and no longer shown are let go.)
			local marked = mark.state
			local picked = if marked then marked:peek() else {}
			if marked and next(picked) ~= nil then
				local kept: { [string]: boolean } = {}
				for _, id in picks do
					kept[id] = picked[id]
				end
				for id in picked do
					if not kept[id] then
						marked:set(kept)
						break
					end
				end
			end
			local jumps: { [string]: number } = {}
			for i = 1, math.min(#shown, 9) do
				jumps[shown[i]] = i
			end
			local was = slots:peek()
			local same = true
			for id, n in jumps do
				same = same and was[id] == n
			end
			for id in was do
				same = same and jumps[id] ~= nil
			end
			if not same then
				slots:set(jumps)
			end
		end)
		local base_heights = ui.computed(function(): { number }
			local s = sh:get()
			local out = table.create(#s.items, 0) :: { number }
			for i, it in s.items do
				if it.kind ~= "gap" then
					out[i] = it.base()
				end
			end
			return out
		end)
		local foots: { number } = {}
		local heights = ui.computed(function(): { number }
			local s = sh:get()
			local bases = base_heights:get()
			local t = fold.clock:get()
			local d = dnd.drag:get()
			local n = #s.items
			local out = table.create(n) :: { number }
			local ends = table.create(n, 0) :: { number }
			local total = 0
			local most = 0
			for i, it in s.items do
				local h: number
				if it.kind == "gap" then
					local g = it.gap :: Gap
					h = g.h * value(g.a, t)
				else
					h = bases[i]
					if d and it.s and it.s.id == d.id then
						h *= 1 - value(dnd.leaving, t)
					end
				end
				if it.grow then
					h *= value(it.grow, t)
				end
				local shown = 1
				for _, f in it.chain do
					shown *= value(f.h, t)
				end
				h *= shown
				local block, before, after = it.block, s.items[i - 1], s.items[i + 1]
				-- (The air at a block's foot is there as far as any row under its header is.)
				if not block or not (before and before.block == block) then
					most = 0
				else
					most = math.max(most, shown)
					if not (after and after.block == block) then
						h += BLOCK_FOOT * most
					end
				end
				h = math.max(h, NONE)
				out[i] = h
				total += h
			end
			-- (How round each row leaves its block's foot: the last wholly, one closing under it, by what it still covers.)
			local under = 0
			for i = n, 1, -1 do
				local it, after = s.items[i], s.items[i + 1]
				if it.block then
					under = if after and after.block == it.block then under + laid_h(out[i + 1]) else 0
					ends[i] = math.clamp(BLOCK_R - under, 0, out[i])
				end
			end
			foots = ends
			local fill_at = s.at["spacer"]
			if fill_at then
				local view = list_view.height or 0
				local fill = math.max(NONE, view - (total - out[fill_at]))
				total += fill - out[fill_at]
				out[fill_at] = fill
			end
			list_total = total
			live.shape, live.heights = s, out
			laid.shape, laid.heights = s, out
			return out
		end)
		local function item_of(key: string): Item?
			local s = sh:get()
			local i = s.at[key]
			return if i then s.items[i] else nil
		end
		local EMPTY_TILES = 5
		local EMPTY_TILE, EMPTY_OVERLAP, EMPTY_GAP = 18, 6, 1.5
		local EMPTY_FIXED = 8 * 2 + 40 + 8 + 8
		local EMPTY_DIGIT = 7
		local NOTCH = ui.layer_shader([[
fn layer(input:LayerInput)->vec4<f32> {
 let w=input.size.x;
 let c=vec2(input.params[0].x*w,.5*input.size.y);
 let h=input.params[0].y*w;
 let r=input.params[0].z*w;
 let q=abs(input.p-c)-vec2(h-r);
 let d=length(max(q,vec2(0.0)))+min(max(q.x,q.y),0.0)-r;
 return vec4(input.color.rgb,input.color.a*smoothstep(-.5,.5,d));
}
]])
		local function empties_row(now: () -> Item): Node
			local function says(): string
				return locale.s("ds.sidebar.empty_projects", { n = now().n or 0 })
			end
			local function group_at(i: number): Group?
				return (now().gs or {})[i]
			end
			local function project_at(i: number): Project?
				local g = group_at(i)
				return if g then index:get().by_project[g.project :: string] else nil
			end
			local function fit(): number
				local free = room() - PAD * 2 - EMPTY_FIXED - EMPTY_DIGIT * #tostring(now().n or 0)
				if free < EMPTY_TILE then
					return 0
				end
				return math.min(EMPTY_TILES, 1 + math.floor((free - EMPTY_TILE) / (EMPTY_TILE - EMPTY_OVERLAP)))
			end
			local function shows(i: number): boolean
				return i <= fit() and group_at(i) ~= nil
			end
			local function flown(): number
				return value(fold.empties().h, fold.clock:get())
			end
			local stack_ref = ui.ref()
			local STEP = EMPTY_TILE - EMPTY_OVERLAP
			local function lands(i: number): (number, number)
				local g = group_at(i)
				local sh0 = sh:peek()
				local from, to = sh0.at["empties"], if g then sh0.at[`group:{g.key}`] else nil
				local box, list = stack_ref:peek(), list_view:peek()
				if not (from and to and box and list) then
					return 0, 0
				end
				local dy = (SLOT - TITLE) / 2
				for k = from, to - 1 do
					dy += sh0.items[k].base()
				end
				local dx = list.x + PAD + (SLOT - EMPTY_TILE) / 2 - (box.x + (i - 1) * STEP)
				return dx, dy
			end
			local function tile(i: number, cut: boolean): Node
				local held: { [any]: any } = {
					shrink = 0,
					w = EMPTY_TILE,
					h = EMPTY_TILE,
					Tile {
						size = EMPTY_TILE,
						label = function(): string
							local p = project_at(i)
							return if p then p.name else ""
						end,
						hue = function(): string?
							local p = project_at(i)
							return (p and p.hue) or "gray"
						end,
						src = function(): string?
							local p = project_at(i)
							return if p then p.src else nil
						end,
						emoji = function(): string?
							local p = project_at(i)
							return if p then p.emoji else nil
						end,
						project = function(): string?
							local p = project_at(i)
							return if p then p.id else nil
						end,
					},
				}
				if cut then
					held.layer_shader = NOTCH
					local half = EMPTY_TILE / 2 + EMPTY_GAP
					local radius = ((ui.theme.get("radius.sm") :: number?) or 4) + EMPTY_GAP
					held.layer_params = {
						{ (STEP + EMPTY_TILE / 2) / EMPTY_TILE, half / EMPTY_TILE, radius / EMPTY_TILE, 0 },
						{ 0, 0, 0, 0 },
						{ 0, 0, 0, 0 },
						{ 0, 0, 0, 0 },
					}
				end
				return ui.div(held)
			end
			local function slot(i: number): Node
				return ui.show(function(): boolean
					return shows(i)
				end, ui.div {
					shrink = 0,
					ml = if i == 1 then 0 else ui.raw(-EMPTY_OVERLAP, "tiles overlap by a third"),
					x = function(): number
						local p = flown()
						return if p > 0 then p * (lands(i)) else 0
					end,
					y = function(): number
						local p = flown()
						if p <= 0 then
							return 0
						end
						local _, dy = lands(i)
						return p * dy
					end,
					opacity = function(): number
						return 1 - math.clamp((flown() - 0.75) / 0.25, 0, 1)
					end,
					ui.show(function(): boolean
						return not (i < EMPTY_TILES and shows(i + 1)) or flown() > 0
					end, tile(i, false)),
					if i < EMPTY_TILES
						then ui.show(function(): boolean
							return shows(i + 1) and flown() <= 0
						end, tile(i, true))
						else nil,
				})
			end
			local slots: { Node } = {}
			for i = 1, EMPTY_TILES do
				table.insert(slots, slot(i))
			end
			local frame: { [any]: any } = {
				class = "empty-projects",
				role = "button",
				label = says,
				w = function(): number
					return room() - PAD * 2
				end,
				h = TITLE,
				shrink = 0,
				pl = "$space.2",
				pr = "$space.2",
				items = "center",
				color = "$text.tertiary",
				cursor = "pointer",
				hover = { color = "$text.secondary" },
				on_click = function()
					fold.set(fold.empties(), not fold.empties_open:peek())
				end,
				ui.text {
					locale.t("ds.sidebar.empty_projects_word"),
					shrink = 0,
					text_size = "$font.size.xs",
					weight = "$font.weight.medium",
				},
				ui.show(function(): boolean
					return flown() < 1 or not fold.empties_open:get()
				end, ui.row {
					class = "empty-projects-stack",
					ref = stack_ref,
					ml = "$space.2",
					shrink = 1,
					min_w = 0,
					items = "center",
					table.unpack(slots),
				}),
				ui.div { grow = 1 },
				ui.text {
					function(): string
						return tostring(now().n or 0)
					end,
					shrink = 0,
					text_size = "$font.size.xs",
					tabular = true,
				},
				ui.presence(says, function(name: string): Node
					return ui.div { absolute = true, left = 0, top = 0, w_full = true, h_full = true, tooltip = name, tooltip_delay = 150, pointer_events = "none" }
				end),
			}
			frame.relative = true
			return ui.div {
				w_full = true,
				h = TITLE,
				ui.row(fades(frame :: any, function(): boolean
					return not railed()
				end)),
			}
		end

		local function build(key: string): Node
			local it = item_of(key)
			if not it then
				return ui.div {}
			end
			local node: Node
			local function now(): Item
				return item_of(key) or (it :: Item)
			end
			local function kid(): boolean
				return now().kid == true
			end
			-- Where a row stands: its block's inset in, or under its lead a step more, on the lead's stem.
			local function inset(body: Node): Node
				return ui.div {
					relative = true,
					w_full = true,
					pl = function(): number
						return if kid() then ui.raw(BLOCK_IN + KID_IN, "under its lead's name") else ui.raw(BLOCK_IN, "its block's inset")
					end,
					pr = ui.raw(BLOCK_IN, "its block's inset"),
					ui.show(kid, ui.div {
						absolute = true,
						left = ui.raw(BLOCK_IN + KID_STEM, "under its lead's glyph"),
						top = 0,
						w = 1,
						h = function(): number
							return if now().tail then KID / 2 else KID
						end,
						bg = "$zeron.tree",
					}),
					body,
				}
			end
			if it.kind == "title" then
				-- (Its title its message's key: the items are data.)
				local title_key = it.title :: string
				local open = it.open :: State<boolean>
				local actions: { Node }? = nil
				if it.key == "title:groups" then
					actions = { group_actions(function(): { Session }
						return now().own or {}
					end) }
				elseif it.mark_read and props.on_mark_read then
					actions = { ui.show(props.unseen or function(): boolean
						return false
					end, head_action("lucide-check", locale.s("ds.sidebar.mark_read"), props.on_mark_read)) }
				elseif it.clears and props.on_clear_settled then
					local clear = props.on_clear_settled
					actions = { head_word("archive-minimalistic", "ds.sidebar.archive_all", function()
						local ids: { string } = {}
						for _, s in now().own or {} do
							table.insert(ids, s.id)
						end
						clear(ids)
					end) }
				end
				local over = ui.use_state(false)
				node = heading {
					name = function(): string
						return locale.s(title_key)
					end,
					block = false,
					hovered = over,
					hot = function(): boolean
						return over:get() or (it.clears == true and open:get())
					end,
					open = function(): boolean
						return open:get()
					end,
					on_toggle = function()
						fold.set((it.fold :: () -> Fold)(), not open:peek())
					end,
					says = ui.show(function(): boolean
						return not open:get()
					end, plain_count(function(): number
						return now().n or 0
					end)),
					actions = actions,
				}
			elseif it.kind == "own" then
				node = own_title((it.sec :: Section).id, now)
			elseif it.kind == "group" then
				node = group_head(it.g :: Group, now)
				if props.dim then
					local dim, head = props.dim, node
					node = ui.div {
						w_full = true,
						shrink = 0,
						opacity = function(): number
							local g = now().g :: Group
							return if dim() == "project" and g.project ~= nil and g.project ~= "none" and #listed(g.sessions) > 0 then 0.45 else 1
						end,
						head,
					}
				end
			elseif it.kind == "session" then
				local s = it.s :: Session
				node = inset(session_row(s, {
					list = it.list,
					list_now = function(): string
						return now().list or it.list :: string
					end,
					at = function(): number
						return now().index or 1
					end,
					kid = function(): boolean
						return now().kid == true
					end,
					kin = function(): { Session }?
						return now().kin
					end,
				}))
			elseif it.kind == "threads" then
				local id = (it.s :: Session).id
				node = inset(quiet_row("kids-more", function(): string
					return locale.s("ds.sidebar.more_threads", { n = now().n or 0 })
				end, function()
					if props.on_threads then
						props.on_threads(id)
					end
				end))
			elseif it.kind == "drop" then
				node = drop_here(it.text :: string)
			elseif it.kind == "draft" then
				local hovered = ui.use_state(false)
				local function d(): any
					return now().draft or it.draft
				end
				local function pick()
					if props.on_draft then
						props.on_draft(d().id)
					end
				end
				node = inset(Surface {
					depth = "flat",
					id = if d().id == "" then "sidebar-draft" else `sidebar-draft-{d().id}`,
					selected = function(): boolean
						return d().open
					end,
					on_click = pick,
					on_hover = function(inside: boolean)
						hovered:set(inside)
					end,
					label = function(): string
						return d().prompt
					end,
					w_full = true,
					h = ROW,
					border = 0,
					overflow = "hidden",
					ui.row {
						w_full = true,
						h = ROW,
						pl = "$space.2",
						pr = "$space.1",
						gap = ui.raw(9, "its glyph and its name"),
						items = "center",
						ui.row { shrink = 0, w = 15, justify = "center", color = "$warning", Icon { name = "lucide-square-pen", size = 13 } },
						FadeText {
							function(): string
								return d().prompt
							end,
							grow = 1,
							text_size = "$font.size.md",
							color = "$text.primary",
						},
						ui.show(function(): boolean
							return hovered:get()
						end, head_action("lucide-x", locale.s("ds.sidebar.discard_draft"), function()
							if props.on_discard_draft then
								props.on_discard_draft(d().id)
							end
						end), FadeText {
							function(): string
								return d().target
							end,
							shrink = 1,
							text_size = "$font.size.sm",
							color = "$text.tertiary",
						}),
					},
				})
			elseif it.kind == "pager" then
				local gkey = it.pkey or (it.g :: Group).key
				local function all_shown(): boolean
					return expanded:get()[gkey] == true
				end
				node = inset(quiet_row("group-pager", SessionRow.pager_says(all_shown, function(): number
					return now().n or 0
				end), function()
					fold.set(fold.more(gkey), not all_shown())
				end))
			elseif it.kind == "empties" then
				node = empties_row(now)
			elseif it.kind == "more" then
				node = inset(quiet_row("shelf-more", function(): string
					return locale.s("ds.sidebar.show_more", { n = now().n or 0 })
				end, function()
					local page = it.page or fold.shelf_shown
					page:set(page:peek() + SHELF_MORE)
				end))
			else
				node = ui.div {}
			end
			local function slid(of: string): number
				local a = dnd.slides[of]
				return if a then value(a, fold.clock:get()) else 0
			end
			-- (Its block goes as one, with its header: the fill never parts while a row travels in it.)
			local function carried(): number
				dnd.slid:get()
				local block = now().block
				return if block then slid(`own:{block}`) + slid(`group:{block}`) else 0
			end
			local function tall(): number
				local s = sh:get()
				local i = s.at[key]
				return if i then heights:get()[i] or 0 else 0
			end
			local function foot(): any
				tall()
				return ui.raw(foots[sh:get().at[key] or 0] or 0, "what of the block's corner falls on this row")
			end
			local function head(): any
				local s = sh:get()
				local i = s.at[key]
				local block = if i then s.items[i].block else nil
				local over = if i then s.items[i - 1] else nil
				return ui.raw(if block and not (over and over.block == block) then BLOCK_R else 0, "a row's corner and the block's inset")
			end
			return ui.div {
				w_full = true,
				h = tall,
				y = carried,
				bg = function(): string
					local block = now().block
					if not block then
						return "#00000000"
					end
					local over = dnd.over:get()
					return if over and over.list == block then "$zeron.selected.flat.bg" else "$zeron.block.bg"
				end,
				rounded_tl = window_look.corner(head),
				rounded_tr = window_look.corner(head),
				rounded_bl = window_look.corner(foot),
				rounded_br = window_look.corner(foot),
				ui.div {
					w_full = true,
					h_full = true,
					y = function(): number
						dnd.slid:get()
						return slid(key) - carried()
					end,
					overflow = if it.kind == "empties" then "visible" else "hidden",
					opacity = function(): number
						local t = fold.clock:get()
						local o = row_ink(now(), t)
						dnd.slid:get()
						local a = dnd.slides[key]
						if a and a.css and a.from < -ROW / 2 then
							local p = 1 - value(a, t) / a.from
							o *= 1 - 0.65 * math.sin(math.pi * math.clamp(p, 0, 1))
						end
						return o
					end,
					node,
				},
			}
		end
		local function positions(): { [string]: number }
			local out: { [string]: number } = {}
			local s, hs = sh:peek(), heights:peek()
			local y = 0
			for i, it in s.items do
				out[it.key] = y
				y += laid_h(hs[i])
			end
			return out
		end
		local function slide_from(before: { [string]: number })
			for key, y in positions() do
				local was = before[key]
				if was and math.abs(was - y) > 0.5 then
					local a = fold.anim(still(was - y), 0, DRAG_SLIDE.duration)
					a.css = true
					a.on_done = function()
						if dnd.slides[key] == a then
							dnd.slides[key] = nil
						end
					end
					dnd.slides[key] = a
				end
			end
			pending = nil
			dnd.slid:set(dnd.slid:peek() + 1)
		end
		ui.effect(function()
			shaped:get()
			local before = pending
			if not before then
				return
			end
			pending = nil
			local moved = false
			for key, y in positions() do
				local was = before[key]
				if was and math.abs(was - y) > 0.5 then
					local a: Anim
					a = fold.anim(still(was - y), 0, motion.LIST.duration, 0, function()
						if dnd.slides[key] == a then
							dnd.slides[key] = nil
						end
					end)
					a.css = true
					dnd.slides[key] = a
					moved = true
				end
			end
			if moved then
				dnd.slid:set(dnd.slid:peek() + 1)
			end
		end)
		-- The block a chat is held over: from where it starts to where it ends, in the list as it stands.
		local aimed = ui.computed(function(): { number }?
			local over = dnd.over:get()
			if not over then
				return nil
			end
			local s, hs = sh:get(), heights:get()
			local y, from, to = 0, nil :: number?, 0
			for i, it in s.items do
				local h = laid_h(hs[i])
				if it.block == over.list then
					from = from or y
					to = y + h
				end
				y += h
			end
			return if from then { from, to } else nil
		end)
		local list_fades = edge_fades(list_offset, function(): number
			heights:get()
			return math.max(0, list_total - (list_view.height or 0))
		end)
		ui.effect(function()
			sh:get()
			list_fades()
			Figure.moved()
		end)
		local list = ui.list {
			ref = list_view,
			w_full = true,
			h_full = true,
			offset = list_offset,
			heights = function(): { number }
				return heights:get()
			end,
			key = function(i: number): string
				return sh:get().items[i].key
			end,
			row = function(key: string): Node
				return build(key)
			end,
			fade = list_fades,
			provide = { figure_room = { view = list_view, bands = list_fades } },
			drop_when = function(payload: any): boolean
				return type(payload) == "table" and payload.split_pane == nil and payload.kid == nil and payload.pin == nil and (payload.session ~= nil or payload.section ~= nil)
			end,
			on_drag_over = function(payload: any, e)
				dnd.drag_y = e.y
				local el = list_view:peek()
				local top_y = if el then el.y else nil
				if payload.session and top_y then
					hover_at(sh:peek(), heights:peek(), top_y, e.y)
				end
			end,
			on_drag_leave = function(payload: any)
				if payload.session then
					dnd.set_over(nil)
				end
			end,
			on_drop = function(payload: any, e)
				local el = list_view:peek()
				local top_y = if el then el.y else nil
				if payload.section then
					if top_y then
						section_drop(sh:peek(), heights:peek(), top_y, e.y, payload.section)
					end
					return
				end
				if top_y then
					hover_at(sh:peek(), heights:peek(), top_y, e.y)
				end
				local o = dnd.over:peek()
				local before = positions()
				if top_y then
					before[`s:{payload.session}`] = e.y - top_y + list_offset:peek() - dnd.grab_dy
				end
				dnd.stop()
				local inside_pinned = o and o.list == "pinned" and table.find(places:peek().pinned, payload.session) ~= nil
				if o and (not props.can_place or props.can_place(if o.list == "regular" or inside_pinned then "section" else o.list)) then
					place(payload.session, if o.list == "regular" then nil else o.list, o.index)
				end
				slide_from(before)
			end,
		}
		return ui.div {
			relative = true,
			w_full = true,
			h_full = true,
			overflow = "hidden",
			list,
			ui.show(function(): boolean
				return aimed:get() ~= nil
			end, ui.div {
				absolute = true,
				left = 0,
				right = 0,
				top = function(): number
					local at = aimed:get()
					return if at then at[1] - list_offset:get() else 0
				end,
				h = function(): number
					local at = aimed:get()
					return if at then at[2] - at[1] else 0
				end,
				rounded = "$zeron.corner.11",
				border = 1.5,
				border_color = "$accent",
				pointer_events = "none",
			}),
		}
	end
	local middle: Node = ui.presence(function(): string
		return if act_now() then "activity" else `{by_now()}/{sort:get()}/{active_first:get()}`
	end, function(): Node
		local act = act_peek()
		return the_list(if act then "none" else by_peek(), act)
	end, REGROUP)

	if not is_island then
		ui.effect(function()
			local id = session_renaming:get()
			if not id then
				return
			end
			local function lost()
				session_renaming:set(nil)
				if props.on_rename_lost then
					props.on_rename_lost(id)
				end
			end
			local ix = index:peek()
			local s = ix.by_id[id]
			if not s then
				lost()
				return
			end
			local function open(f: Fold)
				if not f.is_open() then
					fold.set(f, true)
				end
			end
			local pages: { string } = {}
			-- (One under a lead shows where that lead stands, with it open.)
			local fam = family:peek()
			local lead = fam.lead_of[id]
			if lead then
				open(fold.more(`kids:{lead}`))
				s = ix.by_id[lead] or s
			end
			local list = fam.placed[s.id]
			if list == "pinned" then
				open(fold.pinned())
			else
				if list then
					open(fold.section(list))
				else
					local by = by_peek()
					if by == "inbox" then
						open(fold.group(`inbox:{s.shelf or "inbox"}`))
					elseif by == "none" then
						open(fold.groups())
					else
						local project = ix.project_of[s.id]
						local key = ""
						for _, level in SessionRow.levels(by) do
							local part = if level == "project" and project then `project:{project.id}` else `device:{s.device or ""}`
							key = if key == "" then part else `{key}/{part}`
							open(fold.group(key))
							table.insert(pages, key)
							table.insert(pages, `{key}/groups`)
						end
					end
				end
			end
			local function showing(): boolean
				local shape = live.shape
				if not shape then
					return false
				end
				for _, it in shape.items do
					if it.key == `s:{id}` then
						for _, f in it.chain or {} do
							if not (f :: Fold).is_open() then
								return false
							end
						end
						return true
					end
				end
				return false
			end
			local function into_view()
				local shape = live.shape
				if not shape then
					return
				end
				local y, h = 0, 0
				for i, it in shape.items do
					local height = laid_h(live.heights[i])
					if it.key == `s:{id}` then
						h = height
						break
					end
					y += height
				end
				local view = list_view.height or 0
				local from = list_offset:peek()
				if h > 0 and (y < from or y + h > from + view) then
					list_offset:set(math.max(0, y - view / 2))
				end
			end
			ui.after(motion.LIST.duration + 40, function()
				if session_renaming:peek() ~= id then
					return
				end
				if showing() then
					into_view()
					return
				end
				for _, key in pages do
					open(fold.more(key))
				end
				ui.after(motion.LIST.duration + 40, function()
					if session_renaming:peek() ~= id then
						return
					end
					if showing() then
						into_view()
					else
						lost()
					end
				end)
			end)
		end)
		ui.effect(function()
			local id = session_renaming:get()
			if id and not index:get().by_id[id] then
				session_renaming:set(nil)
			end
		end)
	end
	-- The foot: you (your avatar and your name: your profile), and beside
	-- you settings' own button, a toggle on while they're open.
	local foot: Node? = nil
	if props.user then
		local function who(): User
			return follow(props.user, { name = "" } :: User)
		end
		local function name(): string
			return who().name
		end
		local you = row {
			name = name,
			on_click = props.on_user,
			selected = props.user_open,
			less = if props.on_settings then SLOT + ((ui.theme.get("zeron.list.gap") :: number?) or 2) else nil,
			lead = ui.presence(function(): string
				local u = who()
				return u.id or u.name
			end, function(seed: string): Node
				return Avatar {
					seed = seed,
					size = 20,
					label = who().name,
					src = function(): string?
						return who().avatar
					end,
				}
			end),
			words = line(label(name, nil, "$font.weight.medium")),
		}
		if props.on_settings then
			local on = ui.use_state(props.settings_open ~= nil and props.settings_open())
			if props.settings_open then
				local open = props.settings_open
				ui.effect(function()
					local v = open()
					if on:peek() ~= v then
						on:set(v)
					end
				end)
			end
			local on_settings = props.on_settings
			foot = ui.row {
				gap = "$zeron.list.gap",
				items = "center",
				you,
				ToggleButton {
					on = on,
					label = locale.s("ds.sidebar.settings"),
					icon = "settings",
					tone = "quiet",
					w = SLOT,
					h = SLOT,
					rounded = "$radius.lg",
					shrink = 0,
					opacity = shown_wide,
					on_change = function()
						on_settings()
					end,
				},
			}
		else
			foot = you
		end
	end

	if is_island then
		local function stack(n: number): number
			return n * im.control + math.max(n - 1, 0) * im.gap
		end
		local ROOM = 8
		local function tiles(): Node
			local by = by_peek()
			type Held = { key: string, name: string, sessions: { Session } }
			local held = ui.computed(function(): { Held }
				local fam = family:get()
				local out: { Held } = {}
				if #fam.pinned > 0 then
					table.insert(out, { key = "pinned", name = "Pinned", sessions = sessions_of(fam.pinned) })
				end
				local narrow = props.narrowed ~= nil and props.narrowed()
				for _, sec in fam.groups do
					local own = sessions_of(sec.sessions)
					if narrow and #own == 0 then
						continue
					end
					table.insert(out, { key = `section:{sec.id}`, name = sec.name, sessions = own })
				end
				for _, g in (groups_of(by, fam.placed)) do
					if not g.empty and not (g.unused and not fold.empties_shown()) then
						table.insert(out, { key = g.key, name = g.name :: string, sessions = listed(g.sessions) })
					end
				end
				return out
			end)
			local keys = ui.computed(function(): { string }
				local out: { string } = {}
				for _, h in held:get() do
					table.insert(out, h.key)
				end
				return out
			end)
			local held_by_key = ui.computed(function(): { [string]: Held }
				local map: { [string]: Held } = {}
				for _, h in held:get() do
					map[h.key] = h
				end
				return map
			end)
			local function now(key: string): Held?
				return held_by_key:get()[key]
			end
			local function sessions(key: string): () -> { Session }
				return function(): { Session }
					local h = now(key)
					return if h then h.sessions else {}
				end
			end
			local made: { [string]: Group } = {}
			local function made_of(key: string): Group?
				if not made[key] then
					for _, g in (groups_of(by, {})) do
						made[g.key] = made[g.key] or g
					end
				end
				return made[key]
			end
			local function tile(key: string): Node
				if key == "pinned" then
					return ui.column {
						gap = "$zeron.island.gap",
						items = "center",
						pin_icon(sessions(key)),
						ui.div { h = im.group - im.gap * 2, shrink = 0 },
					}
				end
				local section_id = string.match(key, "^section:(.*)$")
				if section_id then
					local function name(): string
						local h = now(key)
						return if h then h.name else ""
					end
					return (group({
						key = key,
						name = name,
						sessions = sessions(key),
						tile = function(hidden: () -> boolean, live: Sessions?): Node
							return group_tile(
								QUIET,
								ui.text {
									function(): string
										return string.upper(string.sub(name(), 1, 1))
									end,
									text_size = "$font.size.xs",
									weight = "$font.weight.semibold",
								},
								live or {},
								hidden
							)
						end,
					}, "none"))
				end
				local g = made_of(key)
				if not g then
					return ui.div {}
				end
				return (group({
					key = key,
					name = g.name,
					sessions = sessions(key),
					tile = g.tile,
					new_in = g.new_in,
					project = g.project,
					device = g.device,
					project_name = g.project_name,
					shows_tile = g.shows_tile,
				}, by))
			end
			local function pinned_room(): number
				local list = held:get()
				return if list[1] and list[1].key == "pinned" then im.group - im.gap else 0
			end
			local function tall(): number
				return stack(#held:get()) + pinned_room()
			end
			local function most(): number
				return stack(4) + pinned_room()
			end
			local rail_offset = ui.use_state(0)
			return ui.scroll {
				w = im.control + ROOM * 2,
				h = function(): number
					return math.min(tall(), most()) + ROOM * 2
				end,
				offset = rail_offset,
				fade = edge_fades(rail_offset, function(): number
					return tall() - math.min(tall(), most())
				end, ROOM + im.control / 2),
				ui.column {
					w_full = true,
					shrink = 0,
					p = ui.raw(ROOM, "the rail's room, counted in its height and fades"),
					items = "center",
					ui.each(keys, tile, {
						key = function(key: string): string
							return key
						end,
						animate = motion.layout({ duration = motion.BASE, ease = motion.EASE }),
						w_full = true,
						gap = "$zeron.island.gap",
						items = "center",
					}),
				},
			}
		end
		return ui.column {
			w = island.thickness(),
			p = "$zeron.island.pad",
			gap = im.group - ROOM,
			items = "center",
			opacity = ui.tween(ui.computed(function(): number
				return if collapsed:get() then 1 else 0
			end), { duration = 220, ease = "out(3)" }),
			pointer_events = function()
				return if collapsed:get() then "auto" else "none"
			end,
			top,
			ui.presence(function(): string
				return by_now()
			end, tiles, {
				enter = { opacity = { 0, 1 }, duration = COME, delay = GO },
				exit = { opacity = 0, duration = GO },
			}),
		}
	end

	local view_menu: Node
	do
		local view_open = props.options_open or ui.use_state(false)
		Menu.hold_while(view_open)
		local SHOW: { { key: string, label: string, icon: Icon.Name } } = {}
		if details.pr then
			table.insert(SHOW, { key = "pr", label = "ds.sidebar.view.pr", icon = "pull-request" })
		end
		if (details :: any).keep_active then
			table.insert(SHOW, { key = "keep_active", label = "ds.sidebar.view.keep_active", icon = "bell" })
		end
		if (details :: any).project_filter then
			table.insert(SHOW, { key = "project_filter", label = "ds.sidebar.view.project_filter", icon = "folder" })
		end
		if (details :: any).working then
			table.insert(SHOW, { key = "working", label = "ds.sidebar.view.working", icon = "status-working" })
		end
		if (details :: any).archived then
			table.insert(SHOW, { key = "archived", label = "ds.sidebar.view.archived", icon = "archive-minimalistic" })
		end
		if (details :: any).empty_projects then
			table.insert(SHOW, { key = "empty_projects", label = "ds.sidebar.view.empty_projects", icon = "inbox" })
		end
		local view_trigger = IconButton {
			icon = "more-horizontal",
			label = locale.t("ds.sidebar.view.options"),
			tooltip = locale.s("ds.sidebar.view.options"),
			tone = "bar",
			lit = view_open,
			on_click = function()
				view_open:set(true)
			end,
		}
		view_menu = ui.popover(Glass.style({
			open = view_open,
			anchor = view_trigger,
			label = locale.t("ds.sidebar.view.options"),
			placement = if props.card then { side = "bottom", align = "start", offset = 4 } else { side = "right", align = "start", offset = PAD + 4 },
			w = "$zeron.menu.width",
			p = 0,
			gap = 0,
			rounded = "$radius.lg",
			build = function()
				local function levels(): { string }
					return SessionRow.levels(organize:get())
				end
				local function order_now(): { string }
					return full_order(organize_order:peek())
				end
				local function apply(order: { string }, on: { [string]: boolean })
					organize_order:set(order)
					local next: { string } = {}
					for _, l in order do
						if on[l] then
							table.insert(next, l)
						end
					end
					organize:set(next)
				end
				local function on_set(): { [string]: boolean }
					local on: { [string]: boolean } = {}
					for _, l in SessionRow.levels(organize:peek()) do
						on[l] = true
					end
					return on
				end
				local function toggle(level: string)
					local on: { [string]: boolean } = {}
					if inbox:peek() then
						inbox:set(false)
						on[level] = true
					else
						on = on_set()
						on[level] = not on[level] or nil
					end
					apply(order_now(), on)
				end
				local function move(level: string, to: number)
					local order = order_now()
					local from = table.find(order, level)
					if not from or from == to or to < 1 or to > #order then
						return
					end
					table.remove(order, from)
					table.insert(order, to, level)
					apply(order, on_set())
				end
				local LABEL: { [string]: string } = { project = "ds.sidebar.view.by_project", device = "ds.sidebar.view.by_device" }
				local dragging = ui.use_state(nil :: string?)
				local function level_row(level: string): Node
					local function name(): string
						return locale.s(LABEL[level])
					end
					local hovered = ui.use_state(false)
					local function held(): boolean
						return dragging:get() == level
					end
					local function grip(lit: () -> boolean): Node
						return ui.div {
							w = "$zeron.menu.glyph.box",
							h = "$zeron.menu.glyph.box",
							shrink = 0,
							items = "center",
							justify = "center",
							color = function(): string
								return if lit() then "$text.secondary" else "$text.tertiary"
							end,
							cursor = function(): string
								return if held() then "grabbing" else "grab"
							end,
							Icon { name = "grip", size = (ui.theme.get("zeron.menu.glyph.size") :: number?) or 16 },
						}
					end
					return Menu.Row {
						class = "organize-level",
						lead = grip(function(): boolean
							return hovered:get() or held()
						end),
						on_hover = function(inside: boolean)
							hovered:set(inside)
						end,
						label = name(),
						checked = function(): boolean
							return not inbox:get() and table.find(levels(), level) ~= nil
						end,
						opacity = function(): number
							return if held() then 0.35 else 1
						end,
						on_click = function()
							toggle(level)
						end,
						on_drag = function(): any
							dragging:set(level)
							return { organize_level = level }
						end,
						drag_preview = function()
							local inset = (ui.theme.get("space.1") :: number?) or 4
							local menu_w = (ui.theme.get("zeron.menu.width") :: number?) or 232
							local card: { [any]: any } = {
								w = menu_w - inset * 2,
								h = "$zeron.menu.row",
								px = "$space.2",
								gap = "$space.2",
								items = "center",
								rounded = "$zeron.menu.row_radius",
								color = "$text.primary",
								grip(function(): boolean
									return true
								end),
								ui.text { name(), literal = true, grow = 1, text_size = "$font.size.md" },
								Menu.check(function(): boolean
									return table.find(levels(), level) ~= nil
								end),
							}
							Glass.style(card, "menu")
							return ui.row(card)
						end,
						on_drag_end = function()
							dragging:set(nil)
						end,
						drop_when = function(payload: any): boolean
							return type(payload) == "table" and payload.organize_level ~= nil and payload.organize_level ~= level
						end,
						on_drag_over = function(payload: any, e)
							local order = order_now()
							local from, here = table.find(order, payload.organize_level), table.find(order, level)
							if not from or not here then
								return
							end
							local past_middle = e.local_y > e.h / 2
							if (from < here and past_middle) or (from > here and not past_middle) then
								move(payload.organize_level, here)
							end
						end,
						on_drop = function(_payload: any) end,
						on_key = function(e: any): boolean?
							if e.alt and (e.key == "ArrowUp" or e.key == "ArrowDown") then
								local here = table.find(order_now(), level) or 1
								move(level, if e.key == "ArrowUp" then here - 1 else here + 1)
								return true
							end
							return nil
						end,
					}
				end
				local rows_order = ui.use_state(full_order(organize_order:peek()))
				ui.effect(function()
					local now = full_order(organize_order:get())
					local was = rows_order:peek()
					if was[1] ~= now[1] or was[2] ~= now[2] then
						rows_order:set(now)
					end
				end)
				local act = act_peek()
				local organize_rows: { Node } = { heading = locale.s("ds.sidebar.view.organize") } :: any
				if act then
					for _, level in order_now() do
						table.insert(
							organize_rows,
							menu_row(if level == "project" then "folder" else "laptop", locale.s(LABEL[level]), function(): boolean
								return table.find(levels(), level) ~= nil
							end, function() end, true)
						)
					end
				end
				if not act then table.insert(
					organize_rows,
					ui.each(
						rows_order,
						level_row,
						{
							key = function(level: string): string
								return level
							end,
							w_full = true,
							gap = "$zeron.list.gap",
							animate = motion.layout({ duration = motion.BASE, ease = motion.EASE }),
						}
					)
				) end
				for _, o in ORGANIZE do
					if o.value == "none" then
						table.insert(
							organize_rows,
							menu_row(o.icon, locale.s(o.label), function(): boolean
								return not inbox:get() and #levels() == 0
							end, function()
								inbox:set(false)
								organize:set({})
							end, act)
						)
					end
				end
				if props.inbox then
					table.insert(
						organize_rows,
						menu_row("inbox", locale.s("ds.sidebar.view.inbox"), function(): boolean
							return inbox:get()
						end, function()
							inbox:set(true)
							view_open:set(false)
						end, act)
					)
				end
				local sort_rows: { Node } = { heading = locale.s("ds.sidebar.view.sort") } :: any
				for _, o in SORT do
					table.insert(
						sort_rows,
						menu_row(o.icon, locale.s(o.label), function(): boolean
							return sort:get() == o.value
						end, function()
							sort:set(o.value)
							view_open:set(false)
						end, act)
					)
				end
				if props.active_first then
					table.insert(
						sort_rows,
						menu_row("arrow-up", locale.s("ds.sidebar.view.active_first"), function(): boolean
							return active_first:get()
						end, function()
							active_first:set(not active_first:peek())
						end)
					)
				end
				local show_rows: { Node } = { heading = locale.s("ds.sidebar.view.show") } :: any
				local ACTIVITY_OWNS: { [string]: boolean } = { keep_active = true, empty_projects = true, archived = true }
				for _, d in SHOW do
					local st = (details :: any)[d.key] :: State<boolean>
					local owned = act and ACTIVITY_OWNS[d.key] == true
					table.insert(
						show_rows,
						menu_row(d.icon, locale.s(d.label), function(): boolean
							return if owned and d.key == "archived" then true else st:get()
						end, function()
							st:set(not st:peek())
						end, owned)
					)
				end
				local sub_open: { State<boolean> } = {}
				local function sub(name: string, value: () -> string, rows: { Node }): Node
					local open = ui.use_state(false)
					table.insert(sub_open, open)
					local function open_only()
						for _, other in sub_open do
							if other ~= open then
								other:set(false)
							end
						end
						open:set(true)
					end
					local look = Menu.look({ class = "view-submenu" })
					look.on_hover = function(inside: boolean)
						if inside then
							open_only()
						end
					end
					look.on_click = open_only
					table.insert(look, ui.text { name, grow = 1, text_size = "$font.size.md" })
					table.insert(look, ui.text { value, shrink = 0, text_size = "$font.size.sm", color = "$text.tertiary" })
					table.insert(look, Menu.chevron())
					return ui.submenu(Glass.style({
						open = open,
						label = name,
						trigger = ui.menu_item(look :: any),
						w = "$zeron.menu.width",
						p = 0,
						gap = 0,
						rounded = "$radius.lg",
						Menu.Group(rows :: any),
					} :: any, "popup"))
				end
				local function organize_says(): string
					if inbox:get() then
						return locale.s("ds.sidebar.view.inbox")
					end
					local on = levels()
					if #on == 0 then
						return locale.s("ds.sidebar.view.none")
					end
					local names: { string } = {}
					for _, l in on do
						table.insert(names, locale.s(LABEL[l]))
					end
					return table.concat(names, " · ")
				end
				local function sort_says(): string
					return locale.s(if sort:get() == "created" then "ds.sidebar.view.created" else "ds.sidebar.view.last_updated")
				end
				organize_rows.heading = nil
				sort_rows.heading = nil
				show_rows.heading = nil
				return ui.column {
					w_full = true,
					gap = 0,
					Menu.Group {
						sub(locale.s("ds.sidebar.view.organize"), organize_says, organize_rows),
						sub(locale.s("ds.sidebar.view.sort"), sort_says, sort_rows),
					},
					Menu.Rule(),
					Menu.Group {
						sub(locale.s("ds.sidebar.view.show"), function(): string
							return ""
						end, show_rows),
					},
					Menu.Rule(),
					Menu.Group {
						Menu.Row {
							icon = "plus",
							label = locale.s("ds.sidebar.new_group"),
							role = "menuitem",
							disabled = act,
							on_click = function()
								view_open:set(false)
								new_group()
							end,
						},
					},
				}
			end,
		}, "popup"))
	end

	do
		local function step_scroll(): boolean
			if dnd.drag:peek() == nil and not dnd.held:peek() then
				return false
			end
			local view = list_view:peek()
			local y = dnd.drag_y
			local view_y = if view then view.y else nil
			local view_h = if view then view.height else nil
			if not view_y or not view_h or not y then
				return true
			end
			local top, bottom = view_y, view_y + view_h
			local step = 0
			if y < top + SCROLL_BAND then
				step = -SCROLL_MAX * math.clamp((top + SCROLL_BAND - y) / SCROLL_BAND, 0, 1)
			elseif y > bottom - SCROLL_BAND then
				step = SCROLL_MAX * math.clamp((y - (bottom - SCROLL_BAND)) / SCROLL_BAND, 0, 1)
			end
			if step == 0 then
				return true
			end
			local most = math.max(0, list_total - (list_view.height or 0))
			local from = list_offset:peek()
			local to = math.clamp(from + step, 0, most)
			if to ~= from then
				list_offset:set(to)
				if dnd.drag:peek() and live.shape then
					hover_at(live.shape :: Shape, live.heights, view_y, y)
				end
			end
			return true
		end
		ui.effect(function()
			if dnd.drag:get() ~= nil or dnd.held:get() then
				ui.every(16, step_scroll)
			end
		end)
	end

	do
		local body_el: any = nil
		if not is_island then
			local folded_was = collapsed:peek()
			ui.effect(function()
				local folded_now = collapsed:get() and not (props.peek ~= nil and props.peek())
				if folded_now == folded_was then
					return
				end
				folded_was = folded_now
				if body_el then
					anime.animate(body_el, motion.content(not folded_now))
				end
			end)
		end
		local function top_inset(): number
			local t = props.top
			if type(t) == "function" then
				return t()
			end
			return t or 0
		end
		local top_prop: any = if type(props.top) == "function" then props.top else (props.top or 0)
		local body: { [any]: any } = {
			id = if is_island then nil else "sidebar-content",
			w = function(): number
				return room()
			end,
			on_mount = function(el: any)
				body_el = el
				if not is_island then
					anime.animate(el, motion.content(not collapsed:peek(), true))
				end
			end,
			h_full = true,
			shrink = 0,
			px = ui.raw(PAD, "its inset, counted in its rows' widths"),
			pt = if props.card
				then ui.raw(PAD, "the card's own inset")
				else function(): number
					return ui.raw(top_inset() + 4, "the title bar's strip over it, then its own inset")
				end,
			gap = "$space.2",
			top,
		}
		if props.notice then
			table.insert(body, props.notice)
		end
		table.insert(body, ui.column {
			id = if is_island then nil else "sidebar",
			provide = { sessions = order },
			w_full = true,
			grow = 1,
			min_h = 0,
			ui.show(function(): boolean
				local ix = index:get()
				local grouped = SessionRow.levels(organize:get())[1] == "project" and #ix.projects > 0
				local loading = props.loading ~= nil and props.loading()
				return not is_island and not loading and not grouped and #ix.everything == 0 and #ix.pinned_ids == 0
			end, ui.text {
				locale.t("ds.sidebar.empty"),
				id = "sidebar-empty",
				px = "$space.2",
				pb = "$space.2",
				shrink = 0,
				text_size = "$font.size.xs",
				color = "$text.tertiary",
			}),
			middle,
		})
		local feet: { any } = {}
		if props.tip then
			table.insert(feet, props.tip)
		end
		if foot then
			table.insert(feet, ui.column {
				w_full = true,
				h = SLOT + PAD,
				shrink = 0,
				overflow = "hidden",
				foot,
			})
		end
		if #feet > 0 then
			table.insert(body, ui.column { w_full = true, shrink = 0, gap = "$zeron.list.gap", table.unpack(feet) })
		end
		local function edge_handle(gap: number, top_y: any, bottom_y: number): Node
			return ui.div {
				absolute = true,
				right = ui.raw(-gap, "over the gap beside it"),
				top = top_y,
				bottom = bottom_y,
				w = ui.raw(seam.REACH + gap / 2, "the seam's reach inside the gap's middle, and the gap"),
				cursor = "col_resize",
				label = locale.t("ds.sidebar.resize"),
				pointer_events = function()
					return if collapsed:get() and not resize.dragging:get() then "none" else "auto"
				end,
				on_hover = function(inside: boolean)
					resize.over:set(inside)
				end,
				on_press = function(e)
					if e.clicks == 2 then
						wide:set(props.default_width or WIDE)
						if props.on_reset then
							props.on_reset()
						end
						return
					end
					if resize.settling then
						resize.settling:cancel()
						resize.settling = nil
					end
					resize.kept = wide:peek()
					resize.from_x, resize.from_w = e.x, room_now() + resize.pull:peek()
					resize.active = true
					resize.dragging:set(true)
					edge_held:set(true)
				end,
				on_pointer_move = function(e)
					if not resize.active then
						return
					end
					local want = resize.from_w + e.x - resize.from_x
					local most = if limit then math.min(MAX_W, limit()) else MAX_W
					local on_fold = props.on_fold
					if not on_fold then
						resize.drag.at(want, MIN_W, most)
						wide:set(math.clamp(want, MIN_W, MAX_W))
						return
					end
					local least = math.min(MIN_W, most)
					local shut = want < least * FOLD_AT + (if resize.shut:peek() then FOLD_BACK else 0)
					if shut ~= resize.shut:peek() then
						if shut then
							wide:set(resize.kept)
						else
							resize.pull:set(math.min(want - least, 0))
						end
						resize.shut:set(shut)
						on_fold(shut)
					end
					if shut then
						return
					end
					resize.drag.at(math.max(want, least), least, most)
					resize.pull:set(math.min(want - least, 0))
					wide:set(math.clamp(want, MIN_W, MAX_W))
				end,
				on_release = function()
					resize.active = false
					resize.dragging:set(false)
					edge_held:set(false)
					resize.drag.release()
					if resize.pull:peek() ~= 0 then
						resize.settling = anime.animate(resize.pull, motion.column(resize.pull:peek(), 0))
					end
				end,
			}
		end
		local function peeking(): boolean
			return props.peek ~= nil and props.peek()
		end
		-- Its edge lit: under the pointer and as it's dragged, not held past an end.
		local edge_lit = seam.lit(function(): boolean
			return (resize.over:get() or resize.dragging:get()) and not collapsed:get()
		end, resize.drag)
		local root = ui.column {
			id = if is_island then "rail" else nil,
			w = function(): number
				return if peeking() then room() else card_w()
			end,
			-- Folded away, out of layout and out of reach (no row to tab to),
			-- its scroll and folds kept for when it opens.
			hidden = function(): boolean
				return collapsed:get() and shown_w:get() <= 0 and not peeking() and not resize.dragging:get()
			end,
			h_full = true,
			shrink = 0,
			overflow = "hidden",
			relative = true,
			if props.card
				then ui.div {
					absolute = true,
					left = 0,
					right = 0,
					top = top_prop,
					bottom = function(): number
						return if peeking() then 8 else 5
					end,
					overflow = "hidden",
					rounded = "$zeron.inset.radius",
					-- (Frosted, its own wash over the window's glass, Zeron's
					-- sidebar tone; opaque, the page's card's fill.)
					bg = function(): string
						if peeking() then
							return "#00000000"
						end
						return if props.card_bg then props.card_bg() else "$zeron.inset.bg"
					end,
					pulled_in(ui.column(body), props.on_fold ~= nil, resize, limit, peeking),
				}
				else pulled_in(ui.column(body), props.on_fold ~= nil, resize, limit, peeking),
			-- Under a title bar laid over it, its head is the window's to move it
			-- by (a double click zooms it), as a title bar is: under its "…" and
			-- its edge, which keep their presses.
			if props.top
				then ui.div {
					id = "sidebar-drag",
					absolute = true,
					left = 0,
					right = 0,
					top = 0,
					h = top_prop,
					window_drag = true,
				}
				else ui.div {},
			ui.div {
				absolute = true,
				left = function(): number
					-- (A card's: on the top bar, past Back and Forward, the window's
					-- gap before the card taken off.)
					if props.options_x then
						return ui.raw(props.options_x() - (props.card_x or 5), "at the sidebar's end, on the title bar")
					end
					if props.card then
						-- (`controls_end` holds the row's own 10 past its last control.)
						return ui.raw(TitleBar.controls_end() - 10 + 8 - (props.card_x or 5), "past the title bar's controls, by its group gap")
					end
					local button = (ui.theme.get("zeron.icon_button.md") :: number?) or 24
					return room() - PAD - button
				end,
				top = if props.top
					then function(): number
						return TitleBar.middle() - 12
					end
					else PAD,
				opacity = shown_wide,
				pointer_events = function()
					return if collapsed:get() then "none" else "auto"
				end,
				view_menu,
			},
			if props.card
				then nil
				else ui.div {
					absolute = true,
					right = 0,
					top = 0,
					bottom = 0,
					w = 1,
					pointer_events = "none",
					bg = "$zeron.faint",
					opacity = edge_lit,
				},
			if props.card then nil else edge_handle(0, 0, 0),
			ui.layer {
				open = ghost.open,
				placement = { x = "start", y = "start", inset = 0 },
				w_full = true,
				h_full = true,
				pointer_events = "none",
				ui.show(function(): boolean
					return ghost.home:get() ~= nil
				end, ui.row {
					id = "sidebar-returning",
					absolute = true,
					left = function(): number
						local b = ghost.home:get()
						return if b then b.x0 + (b.x1 - b.x0) * ghost.t:get() else 0
					end,
					top = function(): number
						local b = ghost.home:get()
						return if b then b.y0 + (b.y1 - b.y0) * ghost.t:get() else 0
					end,
					w = function(): number
						local b = ghost.home:get()
						return if b then b.w else 0
					end,
					h = function(): number
						local b = ghost.home:get()
						return if b then b.h else 0
					end,
					pl = ui.raw(32, "under the names, past their glyphs"),
					items = "center",
					line(label(function(): string
						local b = ghost.home:get()
						return if b then b.title else ""
					end)),
				}),
			},
		}
		if not props.card then
			return root
		end
		local gap = (ui.theme.get("zeron.inset.gap") :: number?) or 4
		local card_top = top_prop
		return ui.div {
			relative = true,
			w = card_w,
			hidden = function(): boolean
				return collapsed:get() and shown_w:get() <= 0 and not peeking() and not resize.dragging:get()
			end,
			h_full = true,
			shrink = 0,
			root,
			ui.div {
				absolute = true,
				right = ui.raw(-gap, "the gap beside it"),
				top = card_top,
				bottom = 5,
				w = gap,
				rounded = "$radius.full",
				pointer_events = "none",
				bg = "$zeron.faint",
				opacity = edge_lit,
			},
			edge_handle(gap, card_top, 5),
		}
	end
end)
