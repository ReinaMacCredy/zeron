local tree_line = require("@self/tree_line")
local control = require("@self/control")
local Icon = require("@self/icon")
local FadeText = require("@self/fade_text")
local status = require("@self/status")
local ToolDetail = require("@self/tool_detail")
local Markdown = require("@self/markdown")
local locale = require("@self/locale")
local ReplyPicture = require("@self/reply_picture")
local FoldButton = require("@self/fold_button")
local Threads = require("@self/transcript_threads")
local Mentions = require("@self/chat_mentions")
local FileIcon = require("@self/file_icons")
local Tooltip = require("@self/tooltip")
local motion = require("@self/motion")
local EditMarks = require("@self/edit_marks")

-- (`cloud`, `git`: a Cloud machine's own setup steps, the machine and its
-- checkout.)
export type Kind = "exec" | "read" | "edit" | "write" | "search" | "glob" | "web" | "todo" | "agent" | "delegate" | "thread" | "thought" | "mcp" | "skill" | "wait" | "advisor" | "cloud" | "git" | "script"
-- One tool: what kind, what it did ("Read", "transcript.rs"), and for an
-- edit the lines it added and removed; `failed` tints its glyph.
export type Tool = {
	id: string,
	kind: Kind,
	verb: string,
	-- A subagent's spawn: the doc it runs in, how it stands, its title.
	subagent: { ref: string, title: string?, status: string?, agent: string? }?,
	delegate: { ref: string, title: string? }?,
	thread: { ref: string, title: string? }?,
	tag: string?,
	target: string?,
	-- The file its name opens (a read's, an edit's, a skill's SKILL.md).
	path: string?,
	-- The whole call, when the line says less (a command of many lines, a
	-- tool's input): the row opens to it.
	call: string?,
	call_raw: string?,
	prose: boolean?,
	live: boolean?,
	-- When the call began (seconds since the epoch); absent on calls made before the engine stamped them.
	called: number?,
	added: number?,
	removed: number?,
	failed: boolean?,
	step: string?,
	step_state: string?,
	-- Auto's reviewer on it (the agent's own: Codex's auto-review, Claude
	-- Code's auto mode): "reviewing", "approved", "denied" or "timed-out",
	-- its risk ("low" to "critical") and why, as the reviewer said.
	review: { status: string, risk: string?, reason: string? }?,
	output: string?,
	exit_code: number?,
	output_ref: string?,
	output_bytes: number?,
	diff_ref: string?,
	stats: { ToolDetail.Stat }?,
	diff: ToolDetail.Diff?,
	pictures: { { path: string, name: string? } }?,
	-- A Code Mode script: its calls (rows one level in), their counts, and how many failed.
	tools: { Tool }?,
	counts: string?,
	failures: number?,
}

export type Writing = { words: (id: string) -> string?, seeded: () -> boolean }

export type Props = {
	tools: () -> { Tool },
	live: (() -> boolean)?,
	worked: (() -> number?)?,
	summary: (() -> string?)?,
	key: string?,
	body: (() -> Node)?,
	open_subagent: ((sub: any) -> ())?,
	-- A tool's file (Tool `path`): what opens it, a click on its name, and whether it opens (only then is its name clickable).
	open_file: ((path: string, at: At?) -> ())?,
	file_opens: ((path: string) -> boolean)?,
	-- Where a tool's pictures are read from (ds/transcript's
	-- `shown_pictures`: files on the chat's host). Without it, none show.
	pictures: ReplyPicture.Pictures?,
	threads: Threads.Threads?,
	agent: (() -> any)?,
	plan: (() -> any?)?,
	folds: ((ref: string) -> boolean)?,
	-- A thought being written: `words`, a thought's words as they arrive, by
	-- its id (nil for one not being written: the reply's draft holds them,
	-- so a tick of them doesn't build its rows again); `seeded`, whether what
	-- a row finds as it's made stays as it is rather than fading in (a chat
	-- opened mid-thought).
	thought: Writing?,
	window: Window?,
}

-- Where in the file it opens: a line, through `end_line` when a range.
export type At = { line: number, end_line: number? }

export type Window = { key: string, view: Ref, offset: State<number>, at_end: State<boolean>?, row: Ref? }

local GLYPH: { [Kind]: Icon.Name } = {
	exec = "terminal",
	read = "document",
	edit = "pen",
	write = "document-add",
	search = "search",
	glob = "folder-with-files",
	web = "global",
	todo = "checklist",
	agent = "side-chat",
	delegate = "side-chat",
	thread = "chat-round-line",
	thought = "chat-round-line",
	mcp = "widget",
	skill = "widget",
	wait = "bot",
	advisor = "chat-round-line",
	cloud = "cloud",
	git = "git-branch",
	script = "file-code",
}

-- A skill's name, in the sidecar branch's violet (gpui's `branch_ink`).
local function skill_ink(): string
	local kind = ui.theme.kind()
	return ui.raw(if kind == "light" or kind == "high-contrast-light" then "#7f22fe" else "#c4b4ff", "gpui's branch_ink; the composer's token lives only while it shows")
end

local CARDS: { [string]: boolean } = { agent = true, delegate = true, thread = true }

local function step_of(t: Tool, plan: any): string?
	local id = string.match(t.call or "", '"stepId"%s*:%s*"([^"]+)"')
	if id and plan.by_step and plan.by_step[id] then
		return id
	end
	local ref = if t.delegate then t.delegate.ref else nil
	return if ref and plan.threads then plan.threads[ref] else nil
end

local function card_of(now: () -> any, props: any): Node
	local t = now()
	if t.kind == "thread" and t.thread then
		return Threads.Started { id = `thread-{t.id}`, ref = t.thread.ref, title = t.thread.title or t.target, threads = props.threads }
	elseif t.kind == "delegate" then
		return Threads.Delegate {
			id = `delegate-{t.id}`,
			ref = function(): string?
				local d = now().delegate
				return if d then d.ref else nil
			end,
			title = function(): string?
				local x = now()
				return if x.delegate and x.delegate.title then x.delegate.title else x.target
			end,
			threads = props.threads,
		}
	end
	return Threads.Spawn { now = now, threads = props.threads, open_subagent = props.open_subagent, agent = props.agent }
end

local FOLD_MS = Mentions.FOLD_MS
local function folding(now: () -> any, props: any, entry: () -> Node): Node
	local folds: ((ref: string) -> boolean)? = props.folds
	local function gone(): boolean
		local t = now()
		local link = t.thread or t.delegate or t.subagent
		return folds ~= nil and link ~= nil and link.ref ~= nil and folds(link.ref) == true
	end
	return ui.column {
		w_full = true,
		min_w = 0,
		overflow = "hidden",
		layout = "height",
		layout_clip = true,
		layout_duration = FOLD_MS,
		layout_ease = "outCubic",
		max_h = function(): number
			return if gone() then 0 else 1e6
		end,
		ui.presence(function(): string?
			return if gone() then nil else "card"
		end, function(): Node
			return ui.column { w_full = true, min_w = 0, pb = ui.raw(8, "transcript.rs CHIP_HEIGHT less its card"), entry() }
		end, { w_full = true, min_w = 0, exit = { opacity = 0, duration = FOLD_MS, ease = "outCubic" } }),
	}
end


-- The tree, in points: the trunk's x (under the working loader's middle, so
-- the trunk runs down from it), the elbow's radius (Zeron's), where the
-- branch ends, the glyph's place and size, and the gutter they take before
-- the words. Zeron hangs its tree off a chevron 12 points in; with no
-- chevron the tree starts at the reply's own left edge. Rows are a little
-- tighter than Zeron's 32: a long run of tools reads as one list, not a
-- column of chips.
-- (Their numbers: ds/tree_line, whose tree ds/delegation hangs its rows on.)
local TREE = tree_line.TREE
local LOADER = TREE.loader
local TRUNK, BEND, BRANCH_END = TREE.trunk, TREE.bend, TREE.tip
local GLYPH_LEFT, GLYPH_SIZE = TREE.glyph_left, TREE.glyph
local GUTTER = TREE.gutter
local ROW, HEADER = TREE.row, TREE.header
local FOLD = 200
local ENTER: any = { opacity = { 0, 1 }, y = { -6, 0 }, duration = 360, ease = "outExpo" }

local KEPT_MOST = 8192
local MEASURED: { [string]: number } = {}
local kept_count: { [any]: number } = {}
local function kept_set(t: { [string]: any }, k: string, value: any)
	if t[k] == nil then
		local n = (kept_count[t] or 0) + 1
		if n > KEPT_MOST then
			table.clear(t)
			n = 1
		end
		kept_count[t] = n
	end
	t[k] = value
end

local PHRASES: { { kind: Kind, key: string } } = {
	{ kind = "thought", key = "ds.activity.phrase.thought" },
	{ kind = "search", key = "ds.activity.phrase.search" },
	{ kind = "glob", key = "ds.activity.phrase.glob" },
	{ kind = "read", key = "ds.activity.phrase.read" },
	{ kind = "exec", key = "ds.activity.phrase.exec" },
	{ kind = "edit", key = "ds.activity.phrase.edit" },
	{ kind = "write", key = "ds.activity.phrase.write" },
	{ kind = "web", key = "ds.activity.phrase.web" },
	{ kind = "todo", key = "ds.activity.phrase.todo" },
	{ kind = "agent", key = "ds.activity.phrase.agent" },
}

local function summary(tools: { Tool }): string
	local counts: { [string]: number } = {}
	local failed = 0
	for _, t in tools do
		counts[t.kind] = (counts[t.kind] or 0) + 1
		if t.failed then
			failed += 1
		end
	end
	local parts: { string } = {}
	for _, p in PHRASES do
		local n = counts[p.kind]
		if n then
			table.insert(parts, locale.s(p.key, { n = n }))
		end
	end
	if failed > 0 then
		table.insert(parts, locale.s("ds.activity.failed", { n = tostring(failed) }))
	end
	local s = table.concat(parts, " · ")
	return string.upper(string.sub(s, 1, 1)) .. string.sub(s, 2)
end

local function line_of(t: Tool): string
	return (string.gsub(t.target or "", "%s+", " "))
end

local function base_name(path: string): string
	return string.match(path, "([^/\\]+)[/\\]*$") or path
end

-- gpui's file badge: the file's own icon on its well, then its name.
local function file_badge(now: () -> Tool, opens: boolean, open_file: ((path: string, at: At?) -> ())?, at: (() -> At?)?, with_dir: boolean?): Node
	local function name(): string
		return base_name(now().path or "")
	end
	return ui.row {
		class = "tool-file-badge",
		min_w = 0,
		shrink = 1,
		h = 22,
		items = "center",
		gap = ui.raw(6, "gpui's file badge"),
		pl = 1,
		pr = ui.raw(6, "gpui's file badge"),
		rounded = "$zeron.corner.5",
		bg = "$zeron.tool_badge.bg",
		cursor = if opens then "pointer" else nil,
		hover = if opens then { bg = "$zeron.tool_badge.hover" } else nil,
		on_click = if opens and open_file
			then function()
				local path = now().path
				if path then
					open_file(path, if at then at() else nil)
				end
			end
			else nil,
		ui.row {
			w = 20,
			h = 20,
			shrink = 0,
			items = "center",
			justify = "center",
			rounded = "$zeron.corner.4",
			bg = "$zeron.tool_badge.well",
			FileIcon { name = name, size = 14 },
		},
		ui.row {
			min_w = 0,
			shrink = 1,
			items = "center",
			if with_dir
				then ui.text {
					function(): string
						local dir = string.match(now().path or "", "([^/\\]+)[/\\]+[^/\\]+[/\\]*$")
						return if dir then dir .. "/" else ""
					end,
					literal = true,
					shrink = 1e12,
					truncate = true,
					min_w = 0,
					text_size = "$font.size.sm",
					color = "$text.tertiary",
				}
				else nil,
			FadeText { name, literal = true, shrink = 1, text_size = "$font.size.sm", color = function(): string
				return if now().failed then "$danger" else "$text.primary"
			end },
		},
	}
end

local CHANGES: { [string]: boolean } = { edit = true, write = true }
local LIVE_CHANGE_H = 240
local BADGED: { [string]: boolean } = { read = true, edit = true, write = true }

local function tool_pictures(now: () -> Tool, shown: ReplyPicture.Pictures): Node
	local function entries(): { ReplyPicture.Entry }
		local out = {}
		for _, it in now().pictures or {} do
			table.insert(out, { src = it.path, alt = it.name or "" })
		end
		return out
	end
	local t = now()
	local group_id = (t :: any)._list_key or t.id or ""
	return ReplyPicture.Thumbs { pictures = shown, items = entries, group = `tool:{group_id}`, set = entries }
end

-- A row's call and what it did, as it opens (`row`): `now`, its tool;
-- `held`, an edit that opened by itself (its diff held to LIVE_CHANGE_H,
-- scrolling); `open_line`, what a diff's line number opens; `pictures`, where its result's pictures are read from
-- (without it, they don't show).
local Opened = ui.component(function(props: { now: () -> Tool, held: (() -> boolean)?, open_line: ((line: number) -> ())?, pictures: ReplyPicture.Pictures? }): Node
	local now = props.now
	local pictures = props.pictures
	local held = props.held ~= nil and props.held()
	local detail = ui.ref()
	return ui.column {
		w_full = true,
		min_w = 0,
		if pictures
			then ui.show(
				function(): boolean
					local list = now().pictures
					return list ~= nil and #list > 0
				end,
				function(): Node
					return ui.div {
						px = "$space.3",
						py = "$space.2",
						tool_pictures(now, pictures),
					}
				end
			)
			else nil,
		ui.show(
			function(): boolean
				return ToolDetail.has(now() :: any)
			end,
			function(): Node
				return ui.scroll {
					w_full = true,
					h = function(): number
						return detail.height or 0
					end,
					ui.column {
						ref = detail,
						w_full = true,
						ToolDetail.ToolDetail {
							tool = now :: any,
							embedded = true,
							open_line = props.open_line,
							max_h = if held then LIVE_CHANGE_H else nil,
						},
					},
				}
			end
		),
	}
end)

local function target_line(now: () -> Tool): Node
	return ui.row {
		shrink = 1,
		min_w = 0,
		overflow = "hidden",
		items = "center",
		fade_x = { 0, 24 },
		fade_overflow = true,
		ui.text {
			function(): string
				return line_of(now())
			end,
			shrink = 0,
			literal = true,
			font = "$font.mono",
			text_size = "$font.size.sm",
			color = "$text.primary",
		},
	}
end

local BRANCHES: { [string]: any } = {}
local function branch_of(h: number, on: boolean): any
	local k = `{h}:{on}`
	local path = BRANCHES[k]
	if path == nil then
		path = tree_line.branch { x = TRUNK, mid = ROW / 2, tip = BRANCH_END, h = h, bend = BEND, on = on }
		kept_set(BRANCHES, k, path)
	end
	return path
end

local CALLS_OPEN = ui.state("activity_calls_open", {} :: { [string]: boolean })
-- Edits that opened by themselves as they were written: they stay open
-- once the work moves on, until the reader closes them.
local KEPT_OPEN = ui.state("activity_kept_open", {} :: { [string]: boolean })
local GROUPS_CHOSEN = ui.state("activity_groups_chosen", {} :: { [string]: boolean })
local THOUGHTS_OPEN = ui.persist("activity_thoughts_open", false)
local anon_gen = 0

-- A thought's row: no glyph, no branch, no header, its words themselves
-- where a tool's line sits, rendered as the reply's markdown is
-- (ds/markdown, a step smaller, in the secondary ink); the trunk passes it
-- only on its way to a tool below (`below`). Past four lines it folds: the
-- words fade out over the last line and a half, and under them, once they
-- have faded away, a small quiet "Show all N lines"; opened, the whole
-- thought, "Show fewer lines" under it to fold it back.
-- Open or folded is one choice for every thought in every chat, kept across
-- launches: the last Show all or Show fewer pressed (Reina, Nov 13 2026). A thought that fits
-- shows no button. Whether it folds is measured, as a long message's is
-- (ds/user_message): the words are laid out whole behind the clip, so
-- nothing rewraps as it opens.
--
-- Being written or settled, the fold is the same: its first lines, fading
-- out at the foot, "Show all N lines" under them. (Zeron's streaming thought
-- keeps its tail, the fade at the top; the user wanted one fold, faded at
-- the foot, Nov 2 2026.)
local THOUGHT_LINES = 4
local THOUGHT_FADE = 1.5
local THOUGHT_BUTTON = FoldButton.HEIGHT
local THOUGHT_ROOM = THOUGHT_BUTTON + 6
local THOUGHT_GAP = 12

local GAP = "\n%s*\n"
local EDGE = 64
local function gap_counter(): (text: string) -> number
	local seen, seen_len = "", 0
	local settled, from = 0, 1
	local head, tail = "", ""
	local counted = 0
	return function(text: string): number
		if text == seen then
			return counted
		end
		if not (seen_len > 0
			and #text > seen_len
			and string.sub(text, 1, #head) == head
			and string.sub(text, seen_len - #tail + 1, seen_len) == tail)
		then
			settled, from = 0, 1
		end
		local n = settled
		local at = from
		while true do
			local s, e = string.find(text, GAP, at)
			if not s or not e then
				break
			end
			n += 1
			if e < #text then
				settled, from = n, e + 1
			end
			at = e + 1
		end
		local q = #text
		while q >= from do
			local b = string.byte(text, q)
			if b ~= 32 and b ~= 9 and b ~= 10 and b ~= 13 and b ~= 11 and b ~= 12 then
				break
			end
			q -= 1
		end
		from = math.max(from, q + 1)
		seen, seen_len, counted = text, #text, n
		head = string.sub(text, 1, EDGE)
		tail = string.sub(text, math.max(1, #text - EDGE + 1))
		return n
	end
end

local function fallback_identity(t: any): string?
	if type(t.execution_key) == "string" and t.execution_key ~= "" then
		return `exec:{#t.execution_key}:{t.execution_key}`
	end
	if type(t.output_ref) == "string" and t.output_ref ~= "" then
		return `out:{#t.output_ref}:{t.output_ref}`
	end
	if type(t.diff_ref) == "string" and t.diff_ref ~= "" then
		return `diff:{#t.diff_ref}:{t.diff_ref}`
	end
	if type(t.subagent) == "table" and type(t.subagent.ref) == "string" and t.subagent.ref ~= "" then
		return `sub:{#t.subagent.ref}:{t.subagent.ref}`
	end
	return nil
end

type DirtyEntry = {
	ref: any,
	id: any,
	kind: any,
	verb: any,
	target: any,
	call: any,
	out: any,
	diff: any,
	stats: any,
	pictures: any,
	key: string,
}

local function same_row_snapshot(e: DirtyEntry, t: any): boolean
	return e.id == t.id
		and e.kind == t.kind
		and e.verb == t.verb
		and e.target == t.target
		and e.call == t.call
		and e.out == t.output
		and e.diff == t.diff
		and e.stats == t.stats
		and e.pictures == t.pictures
end

local function key_of(t: any): string
	if type(t) ~= "table" then
		return ""
	end
	return (t._list_key or t.id or "") :: string
end

local function thought_row(
	now: () -> Tool,
	below: () -> boolean,
	writing: Writing?,
	group: string?,
	resized: ((size: { w: number, h: number }) -> ())?
): Node
	local id = key_of(now())
	local line = ui.theme.get("zeron.prose.small.line") :: number
	local folded_h = THOUGHT_LINES * line
	local body = ui.ref()
	local function is_open(): boolean
		return THOUGHTS_OPEN:get()
	end
	local function set_open(on: boolean)
		THOUGHTS_OPEN:set(on)
	end
	local function live(): boolean
		return now().live == true
	end
	local function words(): string
		local arriving = if writing then writing.words(id) else nil
		return arriving or now().call or now().verb
	end
	local long = ui.computed(function(): boolean
		return (body.height or 0) > folded_h + 0.5
	end)
	local function folded(): boolean
		return long:get() and not is_open()
	end
	local gaps = gap_counter()
	local function lines(): number
		return math.max(1, math.floor(((body.height or 0) - gaps(words()) * THOUGHT_GAP) / line + 0.5))
	end
	local function window(): number
		if (body.height or 0) <= 0 and not is_open() then
			return folded_h
		end
		return if folded() then folded_h else 1e6
	end
	local function rise(): number
		return 0
	end
	local function fade(): { number }
		if not folded() then
			return { 0, 0 }
		end
		local px = line * THOUGHT_FADE
		return { 0, px }
	end
	local function label(): string
		return if is_open() then locale.s("ds.activity.show_fewer_lines") else locale.s("ds.activity.show_all_lines", { n = tostring(lines()) })
	end
	return ui.column {
		w_full = true,
		relative = true,
		class = "thought",
		on_resize = resized,
		ui.canvas {
			absolute = true,
			left = 0,
			top = 0,
			bottom = 0,
			w = TRUNK + 1,
			pointer_events = "none",
			draw = function(c, _, h)
				if below() then
					c:rect(TRUNK - 0.5, 0, 1, h, "$zeron.tree")
				end
			end,
		},
		ui.div {
			w_full = true,
			min_w = 0,
			pl = ui.raw(GUTTER, "where a tool's words start, past the tree's gutter"),
			py = ui.raw((ROW - line) / 2, "the first line's middle on the branch, as a tool's line is"),
			ui.column {
				relative = true,
				w_full = true,
				min_w = 0,
				ui.column {
					class = "thought-words",
					w_full = true,
					min_w = 0,
					overflow = "hidden",
					max_h = window,
					layout = "height",
					layout_clip = true,
					layout_duration = 260,
					layout_ease = "outQuart",
					fade = fade,
					ui.column {
						ref = body,
						class = "thought-body",
						w_full = true,
						min_w = 0,
						shrink = 0,
						y = rise,
						Markdown {
							text = words,
							key = if now().live then `thought:{group or ""}:{id}` else nil,
							veil = now().live == true,
							veil_seed = if writing then writing.seeded() else nil,
							small = true,
							ink = "$text.secondary",
						},
					},
				},
				ui.div {
					w_full = true,
					shrink = 0,
					h = function(): number
						return if long:get() then THOUGHT_ROOM else 0
					end,
				},
				ui.show(
					long,
					FoldButton.FoldButton {
						label = label,
						open = is_open,
						on_click = function()
							set_open(not is_open())
						end,
						place = { absolute = true, left = 0, bottom = 0 },
					}
				),
			},
		},
	}
end

local OPENS: { [string]: boolean } = { exec = true, read = true, edit = true, write = true, search = true, glob = true, web = true }
local COUNTS: { [string]: boolean } = { edit = true, write = true }

local REVIEW_TONE: { [string]: string } = {
	reviewing = "$text.tertiary",
	approved = "$text.secondary",
	denied = "$danger",
	["timed-out"] = "$warning",
}
local function reviewed(now: () -> Tool): () -> boolean
	return function(): boolean
		return now().review ~= nil
	end
end
local function review_glyph(now: () -> Tool, size: number): Node
	local function review(): any
		return now().review
	end
	return ui.div {
		color = function(): string
			local r = review()
			return if r then REVIEW_TONE[r.status] or "$text.secondary" else "$text.secondary"
		end,
		tooltip = Tooltip {
			function(): string
				local r = review()
				if not r then
					return ""
				end
				local lines = { locale.s(`ds.activity.review.{r.status}`), locale.s(`ds.activity.review.{r.status}_hint`) }
				if r.risk then
					table.insert(lines, locale.s("ds.activity.review.risk", { risk = r.risk }))
				end
				if r.reason then
					table.insert(lines, r.reason)
				end
				return table.concat(lines, "\n")
			end,
		},
		Icon { name = "shield-check", size = size },
	}
end

-- A Code Mode script (Code Mode A): its description and counts, and once
-- open its calls one level in, each the row it would be on its own.
local function script_row(
	now: () -> Tool,
	below: () -> boolean,
	running: () -> boolean,
	resized: ((size: { w: number, h: number }) -> ())?,
	child: (now: () -> Tool, below: () -> boolean, running: () -> boolean) -> Node
): Node
	local id = key_of(now())
	local function showing(): boolean
		return CALLS_OPEN:get()[id] == true
	end
	local function toggle()
		CALLS_OPEN:set_key(id, not showing())
	end
	local kids = ui.computed(function(): { Tool }
		return now().tools or {}
	end)
	local function label(): string
		return now().target or ""
	end
	local header = ui.button {
		class = "tool-script",
		w_full = true,
		min_w = 0,
		h = ROW - 2,
		pl = "$zeron.space.snug",
		pr = "$space.2",
		gap = "$space.2",
		items = "center",
		overflow = "hidden",
		bg = "#00000000",
		hover = { bg = "$hover" },
		active = { bg = "$pressed" },
		focus = control.ring,
		selectable = false,
		label = label,
		expanded = showing,
		cursor = "pointer",
		on_click = toggle,
		ui.div {
			w = GLYPH_SIZE,
			h = GLYPH_SIZE,
			shrink = 0,
			items = "center",
			justify = "center",
			color = "$text.secondary",
			ui.show(running, function(): Node
				return status.StatusIcon { kind = "working", size = GLYPH_SIZE }
			end, function(): Node
				return Icon { name = GLYPH.script, size = GLYPH_SIZE }
			end),
		},
		ui.row {
			grow = 1,
			min_w = 0,
			gap = "$space.2",
			items = "center",
			FadeText {
				label,
				literal = true,
				shrink = 1,
				text_size = "$font.size.sm",
				color = "$text.primary",
			},
			ui.text {
				function(): string
					return now().counts or ""
				end,
				literal = true,
				shrink = 0,
				text_size = "$font.size.xs",
				color = "$text.tertiary",
			},
			ui.show(function(): boolean
				return (now().failures or 0) > 0
			end, function(): Node
				return ui.text {
					function(): string
						return locale.s("ds.activity.failed", { n = tostring(now().failures) })
					end,
					literal = true,
					shrink = 0,
					text_size = "$font.size.xs",
					color = "$danger",
				}
			end),
		},
		ui.div {
			w = 14,
			h = 14,
			shrink = 0,
			items = "center",
			justify = "center",
			color = function(): string
				return if showing() then "$text.secondary" else "$text.tertiary"
			end,
			Icon {
				name = function()
					return if showing() then "alt-arrow-down" else "alt-arrow-right"
				end,
				size = 12,
			},
		},
	}
	return ui.column {
		w_full = true,
		relative = true,
		on_resize = resized,
		ui.canvas {
			absolute = true,
			left = 0,
			top = 0,
			bottom = 0,
			w = BRANCH_END + 1,
			pointer_events = "none",
			draw = function(c, _, h)
				c:fill(branch_of(h, below()), "$zeron.tree")
			end,
		},
		ui.column {
			w_full = true,
			pl = ui.raw(BRANCH_END, "past the tree's branch"),
			header,
			ui.show(showing, function(): Node
				return ui.column {
					w_full = true,
					pl = ui.raw(GLYPH_LEFT + GLYPH_SIZE / 2 - BRANCH_END - TRUNK, "its calls' trunk under the script's glyph"),
					ui.each(kids, function(k: Tool): Node
						local cur = ui.computed(function(): Tool
							for _, x in kids:get() do
								if x.id == k.id then
									return x
								end
							end
							return k
						end)
						return child(function(): Tool
							return cur:get()
						end, function(): boolean
							local list = kids:get()
							return #list > 0 and list[#list].id ~= k.id
						end, function(): boolean
							return running() and cur:get().live == true
						end)
					end, {
						key = function(k: Tool): string
							return key_of(k)
						end,
					}),
				}
			end),
		},
	}
end

local function row(
	now: () -> Tool,
	below: () -> boolean,
	running: () -> boolean,
	open_subagent: ((sub: any) -> ())?,
	writing: Writing?,
	group: string?,
	resized: ((size: { w: number, h: number }) -> ())?,
	settled: boolean?,
	open_file: ((path: string, at: At?) -> ())?,
	pictures: ReplyPicture.Pictures?,
	file_opens: ((path: string) -> boolean)?,
	live: (() -> boolean)?,
	plan: (() -> any)?
): Node
	local t = now()
	if t.kind == "thought" then
		return thought_row(now, below, writing, group, resized)
	end
	if t.kind == "script" then
		return script_row(now, below, running, resized, function(kid: () -> Tool, kid_below: () -> boolean, kid_running: () -> boolean): Node
			return row(kid, kid_below, kid_running, open_subagent, writing, group, nil, settled, open_file, pictures, file_opens, live, plan)
		end)
	end
	local function tint(): string
		return if now().failed then "$danger" else "$text.secondary"
	end
	local id = key_of(t)
	local function has_call(): boolean
		return now().call ~= nil
	end
	local function has_detail(): boolean
		return ToolDetail.has(now() :: any)
	end
	local function has_pictures(): boolean
		local list = now().pictures
		return pictures ~= nil and list ~= nil and #list > 0
	end
	local function chosen(): boolean?
		return CALLS_OPEN:get()[id]
	end
	-- An edit being written shows its lines as they come (gpui's live diff),
	-- and stays open after, until the reader chooses.
	local function live_change(): boolean
		local n = now()
		return chosen() == nil and live ~= nil and live() and CHANGES[n.kind] == true and (n.diff ~= nil or (n.stats ~= nil and #n.stats > 0))
	end
	local function held(): boolean
		return chosen() == nil and (live_change() or KEPT_OPEN:get()[id] == true)
	end
	if CHANGES[t.kind] then
		ui.effect(function()
			if live_change() and KEPT_OPEN:peek()[id] ~= true then
				KEPT_OPEN:set_key(id, true)
			end
		end)
	end
	-- Where its file opens: at its first change, and a diff's line at that
	-- line; the file then shows the edit's changes to step through.
	local function first_at(): At?
		local line, last = ToolDetail.first_change(now() :: any)
		return if line then { line = line, end_line = last } else nil
	end
	local change_open: ((path: string, at: At?) -> ())? = if open_file and CHANGES[t.kind]
		then function(path: string, at: At?)
			EditMarks.set(path, ToolDetail.marks(now() :: any))
			open_file(path, at)
		end
		else open_file
	local function open_line(line: number)
		local path = now().path
		if path and change_open then
			change_open(path, { line = line })
		end
	end
	local function has_expandable(): boolean
		return has_call() or has_detail() or has_pictures()
	end
	local function showing(): boolean
		if not has_expandable() then
			return false
		end
		local c = chosen()
		if c ~= nil then
			return c
		end
		return held()
	end
	local function lane(): any
		return if open_subagent then (now() :: any).subagent else nil
	end
	local opens = t.call ~= nil or lane() ~= nil or OPENS[t.kind] == true or has_pictures()
	local own_file = t.path
	local name_opens = open_file ~= nil and file_opens ~= nil and own_file ~= nil and file_opens(own_file)
	local verb_text = t.verb or ""
	local label: string | () -> string = if t.target then `{verb_text} {line_of(t)}` else verb_text
	if t.target and not settled then
		label = function(): string
			return `{verb_text} {line_of(now())}`
		end
	end
	local verb: string | () -> string = verb_text
	if t.kind == "cloud" or t.kind == "git" then
		verb = function(): string
			return now().verb or ""
		end
		label = verb
	elseif t.step and plan then
		verb = function(): string
			local n = now()
			local p = plan()
			local s = if p and p.by_step and n.step then p.by_step[n.step] else nil
			return if s and s.number then locale.s("ds.activity.step_marked", { n = s.number, state = n.step_state or "" }) else n.verb
		end
		label = verb
	end
	if open_subagent and t.kind == "agent" then
		label = function(): string
			local sub = lane()
			if sub then
				return locale.s("ds.activity.open_subagent", { title = sub.title or locale.s("ds.activity.subagent") })
			end
			local n = now()
			local v = n.verb or ""
			return if n.target then `{v} {line_of(n)}` else v
		end
	end
	local function toggle()
		local sub = lane()
		if sub and open_subagent then
			open_subagent(sub)
			return
		end
		if has_expandable() then
			CALLS_OPEN:set_key(id, not showing())
		end
	end
	local function glyph_node(): Node
		return ui.div {
			w = GLYPH_SIZE,
			h = GLYPH_SIZE,
			shrink = 0,
			items = "center",
			justify = "center",
			ui.show(
				reviewed(now),
				function(): Node
					return review_glyph(now, GLYPH_SIZE)
				end,
				function(): Node
					return ui.div {
						color = tint,
						if settled
							then Icon { name = GLYPH[t.kind], size = GLYPH_SIZE }
							else ui.show(
								running,
								function(): Node
									return status.StatusIcon { kind = "working", size = GLYPH_SIZE }
								end,
								function(): Node
									return Icon {
										name = GLYPH[t.kind],
										size = GLYPH_SIZE,
									}
								end
							),
					}
				end
			),
		}
	end
	local function added_count(): Node?
		return if COUNTS[t.kind] or t.added ~= nil
			then ui.show(
			function(): boolean
				return now().added ~= nil
			end,
			function(): Node
				return ui.text {
					function(): string
						return `+{now().added or 0}`
					end,
					shrink = 0,
					tabular = true,
					font = "$font.mono",
					text_size = "$font.size.xs",
					color = "$success",
				}
			end
		)
			else nil
	end
	local function removed_count(): Node?
		return if COUNTS[t.kind] or t.removed ~= nil
			then ui.show(
			function(): boolean
				local r = now().removed
				return r ~= nil and r > 0
			end,
			function(): Node
				return ui.text {
					function(): string
						return `−{now().removed or 0}`
					end,
					shrink = 0,
					tabular = true,
					font = "$font.mono",
					text_size = "$font.size.xs",
					color = "$danger",
				}
			end
		)
			else nil
	end
	local function expanded_change_header(): Node
		local function open_label(): string
			local at = first_at()
			return if at then locale.s("ds.tool_detail.open_at_line", { n = at.line }) else locale.s("ds.tool_detail.open_file")
		end
		return ui.row {
			w_full = true,
			min_w = 0,
			h = ROW - 2,
			pr = "$space.1",
			gap = ui.raw(2, "tight icon pair"),
			items = "center",
			bg = "$surface.base",
			ui.button {
				grow = 1,
				min_w = 0,
				h = ROW - 2,
				pl = "$zeron.space.snug",
				pr = "$space.1",
				gap = "$space.2",
				items = "center",
				overflow = "hidden",
				bg = "#00000000",
				hover = { bg = "$hover" },
				active = { bg = "$pressed" },
				focus = control.ring,
				selectable = false,
				label = label,
				expanded = true,
				cursor = "pointer",
				on_click = toggle,
				glyph_node(),
				ui.row {
					grow = 1,
					min_w = 0,
					gap = "$space.1",
					items = "center",
					ui.text {
						verb,
						literal = true,
						shrink = 0,
						text_size = "$font.size.sm",
						color = "$text.secondary",
					},
					ui.show(function(): boolean
						return now().path ~= nil
					end, function(): Node
						return file_badge(now, name_opens, change_open, first_at, true)
					end, function(): Node
						return target_line(now)
					end),
					added_count(),
					removed_count(),
				},
			},
			if name_opens
				then ui.button {
					label = open_label,
					tooltip = Tooltip { open_label },
					w = 22,
					h = 22,
					p = 0,
					shrink = 0,
					items = "center",
					justify = "center",
					rounded = "$radius.sm",
					bg = "#00000000",
					color = "$text.tertiary",
					hover = { bg = "$hover", color = "$text.primary" },
					active = { bg = "$pressed" },
					focus = control.ring,
					cursor = "pointer",
					selectable = false,
					on_click = function()
						local path = now().path
						if path and change_open then
							change_open(path, first_at())
						end
					end,
					Icon { name = "arrow-up-right", size = 12 },
				}
				else nil,
			ToolDetail.CopyButton {
				text = function(): string
					return ToolDetail.diff_text(now() :: any)
				end,
				compact = true,
			},
			ui.button {
				label = locale.t("common.close"),
				w = 22,
				h = 22,
				p = 0,
				shrink = 0,
				items = "center",
				justify = "center",
				rounded = "$radius.sm",
				bg = "#00000000",
				color = "$text.tertiary",
				hover = { bg = "$hover", color = "$text.primary" },
				active = { bg = "$pressed" },
				focus = control.ring,
				cursor = "pointer",
				selectable = false,
				on_click = toggle,
				Icon { name = "alt-arrow-down", size = 12 },
			},
		}
	end
	local function standard_header(): Node
		return ui.button {
			w_full = true,
			min_w = 0,
			h = ROW - 2,
			pl = "$zeron.space.snug",
			pr = "$space.2",
			gap = "$space.2",
			items = "center",
			overflow = "hidden",
			bg = function(): string
				return if showing() then "$surface.base" else "#00000000"
			end,
			hover = if opens then { bg = "$hover" } else { bg = "#00000000" },
			active = if opens then { bg = "$pressed" } else { bg = "#00000000" },
			focusable = opens,
			focus = if opens then control.ring else { border = 0 },
			selectable = false,
			label = label,
			expanded = if opens then showing else nil,
			cursor = if opens then "pointer" else nil,
			on_click = toggle,
			glyph_node(),
			ui.row {
				grow = 1,
				min_w = 0,
				gap = "$space.1",
				items = "center",
				ui.text {
					verb,
					literal = true,
					shrink = 0,
					text_size = "$font.size.sm",
					color = "$text.secondary",
				},
				-- (Its line as the tool goes on: a command's input may still
				-- be arriving as it starts.) A read's or an edit's file wears
				-- its badge (gpui's); a name whose file opens takes the click.
				ui.show(
					function(): boolean
						return now().path ~= nil and BADGED[now().kind] == true
					end,
					function(): Node
						return file_badge(now, name_opens, change_open, if CHANGES[t.kind] then first_at else nil)
					end,
					if t.target and not name_opens and t.kind ~= "skill"
						then function(): Node
							return target_line(now)
						end
						else function(): Node
							return ui.show(
								function(): boolean
									return now().target ~= nil
								end,
								function(): Node
									return ui.row {
										class = "tool-target",
										min_w = 0,
										shrink = 1,
										-- (Only a name whose file opens takes the click, as gpui's `opener.opens`: elsewhere it's the row's.)
										cursor = if name_opens then "pointer" else nil,
										on_click = if name_opens
											then function()
												local path = now().path
												if path and open_file then
													open_file(path)
												end
											end
											else nil,
										FadeText {
											function(): string
												return line_of(now())
											end,
											literal = true,
											shrink = 1,
											font = if t.kind == "skill" then nil else "$font.mono",
											text_size = "$font.size.sm",
											color = function(): string
												return if now().kind == "skill" then skill_ink() else "$text.primary"
											end,
										},
									}
								end
							)
						end
				),
				added_count(),
				removed_count(),
			},
			ui.show(
				function(): boolean
					return lane() == nil and has_expandable()
				end,
				function(): Node
					return ui.div {
						w = 14,
						h = 14,
						shrink = 0,
						items = "center",
						justify = "center",
						color = function(): string
							return if showing() then "$text.secondary" else "$text.tertiary"
						end,
						Icon {
							name = function()
								return if showing() then "alt-arrow-down" else "alt-arrow-right"
							end,
							size = 12,
						},
					}
				end
			),
			ui.show(
				function(): boolean
					return lane() ~= nil
				end,
				function(): Node
					return ui.div {
						w = 14,
						h = 14,
						shrink = 0,
						items = "center",
						justify = "center",
						color = "$text.tertiary",
						Icon { name = "arrow-up-right", size = 12 },
					}
				end
			),
		}
	end
	return ui.column {
		w_full = true,
		relative = true,
		on_resize = resized,
		ui.canvas {
			absolute = true,
			left = 0,
			top = 0,
			bottom = 0,
			w = BRANCH_END + 1,
			pointer_events = "none",
			draw = function(c, _, h)
				c:fill(branch_of(h, below()), "$zeron.tree")
			end,
		},
		ui.column {
			w_full = true,
			pl = ui.raw(BRANCH_END, "past the tree's branch"),
			pb = function(): string | number
				return if showing() then "$zeron.space.tight" else 0
			end,
			ui.column {
				w_full = true,
				min_w = 0,
				rounded = "$radius.lg",
				overflow = "hidden",
				border = 1,
				border_color = function(): string
					return if showing() then "$zeron.prose.code.edge" else "#00000000"
				end,
				bg = function(): string
					return if showing() then "$zeron.prose.code.bg" else "#00000000"
				end,
				if CHANGES[t.kind] then ui.show(showing, expanded_change_header, standard_header)
					else standard_header(),
				ui.show(showing, function(): Node
					return Opened { now = now, held = held, open_line = if name_opens then open_line else nil, pictures = pictures }
				end),
			},
		},
	}
end



return ui.component(function(props: Props): Node
	local live = props.live or function()
		return false
	end
	local own = ui.use_state(nil :: boolean?)
	local key = props.key
	local function choice(): boolean?
		return if key then GROUPS_CHOSEN:get()[key] else own:get()
	end
	local function choose(on: boolean)
		if key then
			GROUPS_CHOSEN:set_key(key, on)
		else
			own:set(on)
		end
	end
	local function open(): boolean
		local c = choice()
		if c ~= nil then
			return c
		end
		return live()
	end
	local opened = ui.computed(open)
	local group_key = key or tostring(own)
	local prev_dirty: { DirtyEntry }? = nil
	local tools = ui.computed(function(): { Tool }
		local raw = props.tools()
		if type(raw) ~= "table" then
			prev_dirty = nil
			return {}
		end
		local n_raw = #raw
		if n_raw == 0 then
			prev_dirty = nil
			return raw
		end
		if n_raw == 1 then
			local first = raw[1]
			if type(first) == "table" and type(first.id) == "string" and first.id ~= "" then
				prev_dirty = nil
				return raw
			end
		end
		local id_counts: { [string]: number } = {}
		local dirty = false
		for i = 1, n_raw do
			local t = raw[i]
			if type(t) ~= "table" or type(t.id) ~= "string" or t.id == "" or id_counts[t.id] ~= nil then
				dirty = true
				break
			end
			id_counts[t.id] = 1
		end
		if not dirty then
			prev_dirty = nil
			return raw
		end
		table.clear(id_counts)
		local fb_counts: { [string]: number } = {}
		local rows: { any } = {}
		for i = 1, n_raw do
			local t = raw[i]
			if type(t) == "table" then
				table.insert(rows, t)
				if type(t.id) == "string" and t.id ~= "" then
					id_counts[t.id] = (id_counts[t.id] or 0) + 1
				end
				local fb = fallback_identity(t)
				if fb then
					fb_counts[fb] = (fb_counts[fb] or 0) + 1
				end
			end
		end
		local used_keys: { [string]: boolean } = {}
		local assigned: { [number]: string } = {}
		local pending: { number } = {}
		for i = 1, #rows do
			local t = rows[i]
			if type(t.id) == "string" and t.id ~= "" and id_counts[t.id] == 1 then
				used_keys[t.id] = true
			end
		end
		for i = 1, #rows do
			local t = rows[i]
			if type(t.id) == "string" and t.id ~= "" and id_counts[t.id] == 1 then
				continue
			end
			local fb = fallback_identity(t)
			if fb and fb_counts[fb] == 1 then
				local k = `{group_key}\0fb\0{fb}`
				if not used_keys[k] then
					used_keys[k] = true
					assigned[i] = k
					continue
				end
			end
			table.insert(pending, i)
		end
		local next_dirty: { DirtyEntry } = {}
		if #pending > 0 then
			local prev = prev_dirty
			local prev_used: { [number]: boolean } = {}
			if prev and #prev > 0 then
				local by_ref: { [any]: { number } } = {}
				for pi = 1, #prev do
					local r = prev[pi].ref
					local list = by_ref[r]
					if not list then
						list = {}
						by_ref[r] = list
					end
					table.insert(list, pi)
				end
				local cur_ref_count: { [any]: number } = {}
				for _, idx in pending do
					local r = rows[idx]
					cur_ref_count[r] = (cur_ref_count[r] or 0) + 1
				end
				for _, idx in pending do
					local r = rows[idx]
					local list = by_ref[r]
					if list and #list == 1 and cur_ref_count[r] == 1 then
						local pi = list[1]
						local cand = prev[pi].key
						if not prev_used[pi] and not used_keys[cand] and same_row_snapshot(prev[pi], r) then
							prev_used[pi] = true
							used_keys[cand] = true
							assigned[idx] = cand
						end
					end
				end
			end
			for _, idx in pending do
				local r = rows[idx]
				local k = assigned[idx]
				if not k then
					repeat
						anon_gen += 1
						k = `{group_key}\0__anon:{anon_gen}`
					until not used_keys[k]
					used_keys[k] = true
					assigned[idx] = k
				end
				table.insert(next_dirty, {
					ref = r,
					id = r.id,
					kind = r.kind,
					verb = r.verb,
					target = r.target,
					call = r.call,
					out = r.output,
					diff = r.diff,
					stats = r.stats,
					pictures = r.pictures,
					key = k,
				})
			end
		end
		prev_dirty = if #next_dirty > 0 then next_dirty else nil
		local out: { Tool } = {}
		for i = 1, #rows do
			local t = rows[i]
			local k = assigned[i]
			if k then
				local copy: any = table.clone(t)
				copy._list_key = k
				table.insert(out, copy)
			else
				table.insert(out, t)
			end
		end
		return out
	end)
	local count = ui.computed(function(): number
		return #tools:get()
	end)
	local last_branch = ui.computed(function(): number
		local list = tools:get()
		for i = #list, 1, -1 do
			if list[i].kind ~= "thought" then
				return i
			end
		end
		return 0
	end)
	local title = ui.computed(function(): string
		local given = if props.summary then props.summary() else nil
		local s = given or summary(tools:get())
		local secs = if props.worked then props.worked() else nil
		if secs and not live() then
			return locale.s("ds.activity.worked_for", { secs = tostring(secs), summary = s })
		end
		return s
	end)
	-- (Zeron's `tool_group_collapses` is false for them.)
	local all_cards = #tools:peek() > 0
	for _, t in tools:peek() do
		all_cards = all_cards and CARDS[t.kind] == true
	end
	if all_cards then
		local by_id = ui.computed(function(): { [string]: Tool }
			local out: { [string]: Tool } = {}
			for _, x in tools:get() do
				out[x.id] = x
			end
			return out
		end)
		local entries = ui.computed(function(): { any }
			local p = if props.plan then props.plan() else nil
			local out: { any } = {}
			local run: any = nil
			for _, t in tools:get() do
				local step = if p and t.kind == "delegate" and not t.failed then step_of(t, p) else nil
				if step then
					if not run then
						run = { key = `steps:{t.id}`, steps = {} }
						table.insert(out, run)
					end
					if not table.find(run.steps, step) then
						table.insert(run.steps, step)
					end
				else
					run = nil
					table.insert(out, { key = t.id, tool = t })
				end
			end
			return out
		end)
		local folds = props.folds ~= nil
		return ui.column {
			class = "agent-cards",
			w_full = true,
			pt = ui.raw(2, "transcript.rs CHIPS_TOP_PAD"),
			gap = if folds then 0 else ui.raw(8, "transcript.rs CHIP_HEIGHT less its card"),
			ui.each(entries, function(e: any)
				local key = e.key
				if e.steps then
					local last = e.steps
					local steps = Threads.StepsStarted {
						id = `steps-started-{string.sub(key, 7)}`,
						steps = function(): { string }
							for _, x in entries:get() do
								if x.key == key then
									last = x.steps
								end
							end
							return last
						end,
						plan = props.plan :: () -> any,
					}
					return if folds then ui.column { w_full = true, min_w = 0, pb = ui.raw(8, "transcript.rs CHIP_HEIGHT less its card"), steps } else steps
				end
				local t = e.tool :: Tool
				local now = ui.computed(function(): Tool
					return by_id:get()[t.id] or t
				end)
				local function tool(): any
					return now:get()
				end
				if folds then
					return folding(tool, props, function(): Node
						return card_of(tool, props)
					end)
				end
				return card_of(tool, props)
			end, {
				key = function(e: any): string
					return e.key
				end,
				enter = { opacity = { 0, 1 }, y = { -6, 0 }, duration = 360, ease = "outExpo" },
			}),
			if props.threads
				then Threads.LimitCards {
					refs = function(): { string }
						local out: { string } = {}
						for _, t in tools:get() do
							local link = if t.kind == "delegate" then t.delegate elseif t.kind == "thread" then t.thread else nil
							if link and link.ref then
								table.insert(out, link.ref)
							end
						end
						return out
					end,
					threads = props.threads,
				}
				else nil,
		}
	end
	-- The rows exist while the tree is open or folding: folded away, they'd
	-- be built for nothing as a list scrolls, and a selection across the
	-- reply would take text no one can see.
	local mounted = ui.use_state(opened:peek())
	local chevron_open = ui.use_state(opened:peek())
	local tree_made = ui.use_state(opened:peek())
	local unfolded = ui.use_state(opened:peek())
	local folding: (() -> ())? = nil
	ui.effect(function()
		local on = opened:get()
		chevron_open:set(on)
		if folding then
			folding()
			folding = nil
		end
		if on then
			ui.batch(function()
				tree_made:set(true)
				mounted:set(true)
			end)
		elseif mounted:peek() then
			folding = ui.after(FOLD, function()
				folding = nil
				mounted:set(false)
			end)
		end
	end)
	local Tree = ui.component(function(_: {}): Node
		local own_key = group_key
		local heights = ui.use_state({} :: { number })
		local listed: { string } = {}
		local arriving: { [string]: boolean } = {}
		local was_mounted = false
		local line = ui.theme.get("zeron.prose.small.line") :: number
		local first_folded = THOUGHT_LINES * line + (ROW - line)
		local function height_of(t: Tool): number
			local h = MEASURED[`{own_key}:{key_of(t)}`]
			local open = if t.kind == "thought" then THOUGHTS_OPEN:peek() else CALLS_OPEN:peek()[key_of(t)] == true
			if t.kind ~= "thought" then
				if not open then
					return ROW
				end
				if h then
					return h
				end
				-- Reasonable initial height estimate for unmeasured expanded tool cards so
				-- first-scroll virtualization doesn't resize every row from 26 px to 340 px.
				if type(t.diff) == "table" and type((t.diff :: any).lines) == "table" then
					local n = #((t.diff :: any).lines)
					return ROW + math.min(340, math.max(60, n * 21 + 48))
				end
				if type(t.stats) == "table" and #(t.stats :: any) > 0 then
					return ROW + math.min(260, #(t.stats :: any) * 24 + 32)
				end
				if type(t.output) == "string" and t.output ~= "" then
					local _, nl = string.gsub(t.output, "\n", "")
					return ROW + math.min(286, math.max(52, (nl + 1) * 19 + 46))
				end
				return ROW + 84
			end
			if h and (open or h <= first_folded) then
				return h
			end
			return first_folded
		end
		ui.effect(function()
			local list = tools:get()
			local m = mounted:get()
			local n = #list
			local same = #listed <= n
				and (#listed == 0 or (key_of(list[1]) == listed[1] and key_of(list[#listed]) == listed[#listed]))
			ui.batch(function()
				if not same then
					heights:set({})
					table.clear(listed)
				end
				for i = #listed + 1, n do
					local t = list[i]
					local tk = key_of(t)
					listed[i] = tk
					if m and was_mounted then
						arriving[tk] = true
					end
					heights:push(height_of(t))
				end
			end)
			was_mounted = m
		end)
		local function row_view(t: Tool?, index: State<number>, item: State<Tool>): Node
			if type(t) ~= "table" then
				return ui.div {}
			end
			local id = key_of(t)
			local function place(): number
				return index:get()
			end
			local function resized(size: { w: number, h: number })
				local k = `{own_key}:{id}`
				local prev = MEASURED[k]
				if prev == nil or math.abs(prev - size.h) >= 0.5 then
					kept_set(MEASURED, k, size.h)
				end
				local i = index:peek()
				local held = heights:peek()[i]
				if held ~= nil and math.abs(held - size.h) >= 0.5 then
					heights:set_key(i, size.h)
				end
			end
			local last: Tool = t
			local function made(): Node
				return row(function(): Tool
					local cur = item:get()
					if type(cur) == "table" then
						last = cur
					end
					return last
				end, function(): boolean
					return place() < last_branch:get()
				end, function(): boolean
					return live() and place() == count:get()
				end, props.open_subagent, props.thought, props.key, resized, place() < count:peek(), props.open_file, props.pictures, props.file_opens, live, props.plan)
			end
			if arriving[id] then
				arriving[id] = nil
				return ui.presence(function(): string
					return "row"
				end, made, { enter = ENTER, initial = true, w_full = true })
			end
			return made()
		end

		return ui.column {
			w_full = true,
			overflow = "hidden",
			layout = "height",
			layout_clip = true,
			layout_duration = FOLD,
			layout_ease = "outQuart",
			max_h = function(): number
				return if opened:get() and unfolded:get() then 1e6 else 0
			end,
			on_mount = function()
				if not unfolded:peek() then
					ui.after(0, function()
						unfolded:set(true)
					end)
				end
			end,
			if props.body
				then ui.presence(function(): string?
					return if mounted:get() then "body" else nil
				end, function(): Node
					return (props.body :: () -> Node)()
				end, { w_full = true })
				else ui.show(
				mounted,
				ui.list {
					w_full = true,
					virtualize = "ancestor",
					data = tools,
					key = key_of,
					heights = heights,
					row = row_view,
				}
			),
		}
	end)

	local working = live()
	return ui.column {
		w_full = true,
		ui.show(
			function()
				return count:get() > 0
			end,
			ui.button {
				label = title,
				expanded = opened,
				selectable = false,
				h = HEADER,
				p = 0,
				bg = "#00000000",
				active = { bg = "#00000000" },
				w_full = true,
				items = "center",
				gap = "$space.2",
				cursor = "pointer",
				color = "$text.secondary",
				hover = { color = "$text.primary", bg = "#00000000" },
				focus = { border = 0 },
				on_click = function()
					choose(not open())
				end,
				on_press = function() end,
				on_release = function() end,
				ui.div {
					w = LOADER,
					h = LOADER,
					shrink = 0,
					items = "center",
					justify = "center",
					if working
						then ui.show(
							live,
							status.StatusIcon { kind = "working", size = LOADER },
							ui.div {
								w = 12,
								h = 12,
								items = "center",
								justify = "center",
								color = "$text.tertiary",
								rotate = motion.spring(chevron_open, { from = 0, to = 90, stiffness = 380, damping = 30 }),
								Icon { name = "alt-arrow-right", size = 12 },
							}
						)
						else ui.div {
							w = 12,
							h = 12,
							items = "center",
							justify = "center",
							color = "$text.tertiary",
							rotate = motion.spring(chevron_open, { from = 0, to = 90, stiffness = 380, damping = 30 }),
							Icon { name = "alt-arrow-right", size = 12 },
						},
				},
				FadeText { title, roll = working, glide = false, grow = 1, text_size = "$font.size.sm" },
			}
		),
		ui.show(tree_made, Tree {}),
	}
end)
