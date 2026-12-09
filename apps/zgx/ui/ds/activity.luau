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

-- (`cloud`, `git`: a Cloud machine's own setup steps, the machine and its
-- checkout.)
export type Kind = "exec" | "read" | "edit" | "write" | "search" | "glob" | "web" | "todo" | "agent" | "delegate" | "thread" | "thought" | "mcp" | "skill" | "wait" | "advisor" | "cloud" | "git"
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
	open_file: ((path: string) -> ())?,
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
local function file_badge(now: () -> Tool, opens: boolean, open_file: ((path: string) -> ())?): Node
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
		rounded = ui.raw(5, "gpui's file badge"),
		bg = "$zeron.tool_badge.bg",
		cursor = if opens then "pointer" else nil,
		hover = if opens then { bg = "$zeron.tool_badge.hover" } else nil,
		on_click = if opens and open_file
			then function()
				local path = now().path
				if path then
					open_file(path)
				end
			end
			else nil,
		ui.row {
			w = 20,
			h = 20,
			shrink = 0,
			items = "center",
			justify = "center",
			rounded = ui.raw(4, "gpui's file badge well"),
			bg = "$zeron.tool_badge.well",
			FileIcon { name = name, size = 14 },
		},
		FadeText { name, literal = true, shrink = 1, text_size = "$font.size.sm", color = function(): string
			return if now().failed then "$danger" else "$text.primary"
		end },
	}
end


-- A row opened: the whole call, in its own block under the line, wrapping,
-- as tall as it is.
local function call_block(now: () -> Tool): Node
	return ui.div {
		ml = ui.raw(GUTTER, "under the line's words, past the tree's gutter"),
		mb = "$space.1",
		px = "$space.3",
		py = "$space.2",
		rounded = "$radius.md",
		bg = "$zeron.code.wash",
		ui.text {
			function(): string
				return now().call or ""
			end,
			literal = true,
			wrap = true,
			font = if now().prose then nil else "$font.mono",
			text_size = if now().prose then "$font.size.sm" else "$font.size.xs",
			line_height = if now().prose then "$font.line.sm" else "$font.line.xs",
			color = "$text.secondary",
		},
	}
end

-- One tool's row: its branch off the trunk (the trunk going on below unless
-- it is the last), its glyph, what it did, on one line that clips whatever
-- is in it, so no tool's words draw over the next. It follows its tool
-- (`now`) as it goes on: finished, failed, its lines counted. A tool whose
-- line says less than its call opens to it (a press on the line), kept open
-- by its id.
-- (`running`: it is the one in flight, its glyph the working loader.)
-- What the reader opened, kept apart from the rows (a reload, a row
-- scrolled back): each tool's call by its id, each group by its key. One
-- map each, holding only what's open (or, for a group, chosen), not a
-- state per tool.
local CHANGES: { [string]: boolean } = { edit = true, write = true }
local LIVE_CHANGE_H = 240
local BADGED: { [string]: boolean } = { read = true, edit = true, write = true }

-- A tool's pictures under its opened row: small thumbnails in a row (the
-- theme's `zeron.prose.picture.thumb`), each opening in the lightbox among
-- the others, a lightbox group of their own.
local function tool_pictures(now: () -> Tool, shown: ReplyPicture.Pictures): Node
	local function entries(): { ReplyPicture.Entry }
		local out = {}
		for _, it in now().pictures or {} do
			table.insert(out, { src = it.path, alt = it.name or "" })
		end
		return out
	end
	return ReplyPicture.Thumbs { pictures = shown, items = entries, group = `tool:{now().id}`, set = entries }
end

-- A row's call and what it did, as it opens (`row`): `now`, its tool;
-- `live_change`, an edit being written (its detail held to LIVE_CHANGE_H,
-- scrolling); `pictures`, where its result's pictures are read from
-- (without it, they don't show).
local Opened = ui.component(function(props: { now: () -> Tool, live_change: (() -> boolean)?, pictures: ReplyPicture.Pictures? }): Node
	local now = props.now
	local pictures = props.pictures
	local live_change = props.live_change
	local detail = ui.ref()
	return ui.column {
		w_full = true,
		ui.show(function(): boolean
			return now().call ~= nil
		end, call_block(now)),
		if pictures
			then ui.show(
				function(): boolean
					local list = now().pictures
					return list ~= nil and #list > 0
				end,
				ui.div {
					ml = ui.raw(GUTTER, "under the line's words, past the tree's gutter"),
					mt = "$space.1",
					mb = "$space.1",
					tool_pictures(now, pictures),
				}
			)
			else nil,
		ui.show(
			function(): boolean
				return ToolDetail.has(now() :: any)
			end,
			ui.scroll {
				ml = ui.raw(GUTTER, "under the line's words, past the tree's gutter"),
				mb = "$space.1",
				h = function(): number
					local whole = detail.height or 0
					return if live_change and live_change() then math.min(whole, LIVE_CHANGE_H) else whole
				end,
				ui.column { ref = detail, w_full = true, ToolDetail.ToolDetail { tool = now :: any } },
			}
		),
	}
end)

local function target_line(now: () -> Tool): Node
	local clip, text = ui.ref(), ui.ref()
	return ui.row {
		ref = clip,
		shrink = 1,
		min_w = 0,
		overflow = "hidden",
		items = "center",
		fade_x = function()
			local over = (text.width or 0) > (clip.width or 0) + 0.5
			return { 0, if over then 24 else 0 }
		end,
		ui.text {
			function(): string
				return line_of(now())
			end,
			ref = text,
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
local GROUPS_CHOSEN = ui.state("activity_groups_chosen", {} :: { [string]: boolean })
local THOUGHTS_OPEN = ui.persist("activity_thoughts_open", false)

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

local function thought_row(
	now: () -> Tool,
	below: () -> boolean,
	writing: Writing?,
	group: string?,
	resized: ((size: { w: number, h: number }) -> ())?
): Node
	local id = now().id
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

local function row(
	now: () -> Tool,
	below: () -> boolean,
	running: () -> boolean,
	open_subagent: ((sub: any) -> ())?,
	writing: Writing?,
	group: string?,
	resized: ((size: { w: number, h: number }) -> ())?,
	settled: boolean?,
	open_file: ((path: string) -> ())?,
	pictures: ReplyPicture.Pictures?,
	file_opens: ((path: string) -> boolean)?,
	live: (() -> boolean)?,
	plan: (() -> any)?
): Node
	local t = now()
	if t.kind == "thought" then
		return thought_row(now, below, writing, group, resized)
	end
	local function tint(): string
		return if now().failed then "$danger" else "$text.secondary"
	end
	local id = t.id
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
	-- An edit being written shows its lines as they come (gpui's live diff), until the reader chooses.
	local function live_change(): boolean
		local n = now()
		return chosen() == nil and live ~= nil and live() and CHANGES[n.kind] == true and (n.diff ~= nil or (n.stats ~= nil and #n.stats > 0))
	end
	-- Open as the reader left it (opened or closed), else closed.
	local function showing(): boolean
		if not (has_call() or has_detail() or has_pictures()) then
			return false
		end
		local c = chosen()
		if c ~= nil then
			return c
		end
		return live_change()
	end
	local function lane(): any
		return if open_subagent then (now() :: any).subagent else nil
	end
	local opens = t.call ~= nil or lane() ~= nil or OPENS[t.kind] == true or has_pictures()
	local own_file = t.path
	local name_opens = open_file ~= nil and file_opens ~= nil and own_file ~= nil and file_opens(own_file)
	-- (Only a subagent's spawn says more than its line: one that may open
	-- its lane follows it.)
	local label: string | () -> string = if t.target then `{t.verb} {line_of(t)}` else t.verb
	local verb: string | () -> string = t.verb
	if t.kind == "cloud" or t.kind == "git" then
		verb = function(): string
			return now().verb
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
			return if n.target then `{n.verb} {line_of(n)}` else n.verb
		end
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
				local mid = ROW / 2
				c:fill(branch_of(h, below()), "$zeron.tree")
			end,
		},
		ui.button {
			w_full = true,
			h = ROW,
			p = 0,
			items = "center",
			relative = true,
			overflow = "hidden",
			bg = "#00000000",
			hover = { bg = "#00000000" },
			active = { bg = "#00000000" },
			focusable = opens,
			focus = if opens then control.ring else { border = 0 },
			selectable = false,
			label = label,
			expanded = if opens then showing else nil,
			cursor = if opens then "pointer" else nil,
			on_click = function()
				local sub = lane()
				if sub and open_subagent then
					open_subagent(sub)
					return
				end
				if has_call() or has_detail() or has_pictures() then
					local all = table.clone(CALLS_OPEN:peek())
					all[id] = not showing()
					CALLS_OPEN:set(all)
				end
			end,
			ui.div {
				absolute = true,
				left = GLYPH_LEFT,
				top = (ROW - GLYPH_SIZE) / 2,
				w = GLYPH_SIZE,
				h = GLYPH_SIZE,
				ui.show(
					reviewed(now),
					review_glyph(now, GLYPH_SIZE),
					ui.div {
						color = tint,
						if settled
							then Icon { name = GLYPH[t.kind], size = GLYPH_SIZE }
							else ui.show(running, status.StatusIcon { kind = "working", size = GLYPH_SIZE }, Icon {
								name = GLYPH[t.kind],
								size = GLYPH_SIZE,
							}),
					}
				),
			},
			ui.row {
				pl = ui.raw(GUTTER, "past the tree's gutter"),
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
					file_badge(now, name_opens, open_file),
					if t.target and not name_opens and t.kind ~= "skill"
						then target_line(now)
						else ui.show(
						function(): boolean
							return now().target ~= nil
						end,
						ui.row {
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
					)
				),
				if COUNTS[t.kind] or t.added ~= nil
					then ui.show(
					function(): boolean
						return now().added ~= nil
					end,
					ui.text {
						function(): string
							return `+{now().added or 0}`
						end,
						shrink = 0,
						tabular = true,
						font = "$font.mono",
						text_size = "$font.size.xs",
						color = "$success",
					}
				)
					else nil,
				if COUNTS[t.kind] or t.removed ~= nil
					then ui.show(
					function(): boolean
						local r = now().removed
						return r ~= nil and r > 0
					end,
					ui.text {
						function(): string
							return `−{now().removed or 0}`
						end,
						shrink = 0,
						tabular = true,
						font = "$font.mono",
						text_size = "$font.size.xs",
						color = "$danger",
					}
				)
					else nil,
			},
		},
		-- What it opens to, made only once it's opened (a component's body
		-- runs as it mounts: closed, nothing of it is made).
		ui.show(showing, Opened { now = now, live_change = live_change, pictures = pictures }),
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
			local all = table.clone(GROUPS_CHOSEN:peek())
			all[key] = on
			GROUPS_CHOSEN:set(all)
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
	local tools = ui.computed(props.tools)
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
	local tree_made = ui.use_state(opened:peek())
	local unfolded = ui.use_state(opened:peek())
	local folding: (() -> ())? = nil
	ui.effect(function()
		local on = opened:get()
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
		local own_key = key or tostring(own)
		local heights = ui.use_state({} :: { number })
		local listed: { string } = {}
		local arriving: { [string]: boolean } = {}
		local was_mounted = false
		local line = ui.theme.get("zeron.prose.small.line") :: number
		local first_folded = THOUGHT_LINES * line + (ROW - line)
		local function height_of(t: Tool): number
			local h = MEASURED[`{own_key}:{t.id}`]
			local open = if t.kind == "thought" then THOUGHTS_OPEN:peek() else CALLS_OPEN:peek()[t.id] == true
			if t.kind ~= "thought" then
				return if open and h then h else ROW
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
				and (#listed == 0 or (list[1].id == listed[1] and list[#listed].id == listed[#listed]))
			ui.batch(function()
				if not same then
					heights:set({})
					table.clear(listed)
				end
				for i = #listed + 1, n do
					local t = list[i]
					listed[i] = t.id
					if m and was_mounted then
						arriving[t.id] = true
					end
					heights:push(height_of(t))
				end
			end)
			was_mounted = m
		end)
		local function row_view(t: Tool, index: State<number>, item: State<Tool>): Node
			local id = t.id
			local function place(): number
				return index:get()
			end
			local function resized(size: { w: number, h: number })
				local k = `{own_key}:{id}`
				if MEASURED[k] ~= size.h then
					kept_set(MEASURED, k, size.h)
				end
				local i = index:peek()
				local held = heights:peek()[i]
				if held ~= nil and held ~= size.h then
					heights:set_key(i, size.h)
				end
			end
			local function made(): Node
				return row(function(): Tool
					return item:get()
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
					key = "id",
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
				if working then ui.show(live, status.StatusIcon { kind = "working", size = LOADER }) else nil,
				FadeText { title, roll = working, glide = false, grow = 1, text_size = "$font.size.sm" },
			}
		),
		ui.show(tree_made, Tree {}),
	}
end)
