local MarkdownFind = require("@self/markdown_find")
local HoverCard = require("@self/hover_card")
local Button = require("@self/button")
local Icon = require("@self/icon")
local AgentMark = require("@self/agent_mark")
local Threads = require("@self/transcript_threads")
local status = require("@self/status")
local locale = require("@self/locale")

local M = {}

export type Kind = "thread" | "child" | "subagent"
type Child = { ref: string, kind: Kind, title: string?, sub: any?, tag: string?, failed: boolean? }
type Hit = { s: number, e: number, target: string }
export type Mention = {
	target: string,
	ref: string,
	kind: Kind,
	title: string,
	state: string?,
	word: string?,
	meta: string?,
	last: string?,
	mark: string?,
	open: (() -> ())?,
	beside: (() -> ())?,
}
export type Resolver = {
	of: (target: string) -> Mention?,
	names: () -> { [string]: string },
	names_now: () -> { [string]: string },
}

local function child(ref: string, kind: Kind, title: string?): Child
	return { ref = ref, kind = kind, title = title }
end

local function children(threads: Threads.Threads): { [string]: Child }
	local out: { [string]: Child } = {}
	for _, c in if threads.children then threads.children() else {} do
		if c.id and not c.side and c.child_kind == nil then
			out[c.id] = child(c.id, if c.delegation ~= nil or c.delegated_by ~= nil then "child" else "thread", c.title)
		end
	end
	for _, s in if threads.subagents then threads.subagents() else {} do
		if s.ref then
			local k = child(s.ref, "subagent", s.title)
			k.sub, k.tag, k.failed = s, s.kind, s.status == "failed"
			out[s.ref] = k
		end
	end
	return out
end

local function nameable(title: string): boolean
	return (utf8.len(title) or #title) >= 12 and string.find(title, "%S%s+%S") ~= nil
end

local function punctuation(cp: number): boolean
	return (cp >= 0x00A0 and cp <= 0x00BF) or (cp >= 0x2000 and cp <= 0x206F) or (cp >= 0x3000 and cp <= 0x303F) or (cp >= 0xFF00 and cp <= 0xFF0F)
end

local function word_at(x: string, i: number, back: boolean): boolean
	if i < 1 or i > #x then
		return false
	end
	local b = string.byte(x, i)
	if b < 0x80 then
		return string.find(string.char(b), "[%w_]") ~= nil
	end
	local s = i
	if back then
		while s > 1 and bit32.band(string.byte(x, s), 0xC0) == 0x80 do
			s -= 1
		end
	end
	local ok, cp = pcall(function(): number
		return (utf8.codepoint(x, s))
	end)
	return not (ok and punctuation(cp))
end

local QUOTES: { [string]: string } = { ['"'] = '"', ["'"] = "'", ["\u{201C}"] = "\u{201D}", ["\u{2018}"] = "\u{2019}" }

-- (A title the reply quotes takes its quotes into the chip, which says it is a name already.)
local function quoted(x: string, s: number, e: number): (number, number)
	for open, close in QUOTES do
		local os, ce = s - #open, e + #close
		if os >= 1 and string.sub(x, os, s - 1) == open and string.sub(x, e + 1, ce) == close then
			return os, ce
		end
	end
	return s, e
end

function M.named(list: { MarkdownRun }, names: { [string]: string }): { MarkdownRun }
	if next(names) == nil then
		return list
	end
	local out: { MarkdownRun }? = nil
	for i, r in list do
		local pieces: { MarkdownRun }? = nil
		if not r.a and not r.c and not r.img and type(r.x) == "string" and r.x ~= "" then
			local hits: { Hit } = {}
			for title, target in names do
				local at = 1
				while true do
					local s, e = string.find(r.x, title, at, true)
					if not s or not e then
						break
					end
					if not word_at(r.x, s - 1, true) and not word_at(r.x, e + 1, false) then
						local qs, qe = quoted(r.x, s, e)
						table.insert(hits, { s = qs, e = qe, target = target })
					end
					at = s + 1
				end
			end
			if #hits > 0 then
				table.sort(hits, function(a: Hit, b: Hit): boolean
					return a.s < b.s or (a.s == b.s and a.e > b.e)
				end)
				local made: { MarkdownRun } = {}
				local copied = 1
				for _, h in hits do
					if h.s >= copied then
						if h.s > copied then
							local before = table.clone(r)
							before.x = string.sub(r.x, copied, h.s - 1)
							table.insert(made, before)
						end
						local link = table.clone(r)
						link.x = string.sub(r.x, h.s, h.e)
						link.a = h.target
						table.insert(made, link)
						copied = h.e + 1
					end
				end
				if copied <= #r.x then
					local rest = table.clone(r)
					rest.x = string.sub(r.x, copied)
					table.insert(made, rest)
				end
				pieces = made
			end
		end
		if pieces and not out then
			out = table.move(list, 1, i - 1, 1, {})
		end
		if out then
			local taken = pieces or { r }
			table.move(taken, 1, #taken, #out + 1, out)
		end
	end
	return out or list
end

local function mention_link(target: string): boolean
	return string.match(target, "^zeron%-chat:") ~= nil or string.match(target, "^zeron%-agent:") ~= nil
end

local function sole(list: { MarkdownRun }, resolves: (target: string) -> boolean): string?
	local found: string? = nil
	local after = ""
	for _, r in list do
		if r.img or r.c then
			return nil
		end
		if r.a then
			if found or not resolves(r.a) then
				return nil
			end
			found = r.a
		elseif found then
			after ..= r.x
		elseif string.find(r.x, "%S") then
			return nil
		end
	end
	if found and string.match(after, "^%s*[:%.]?%s*$") then
		return found
	end
	return nil
end

local function settled(live: (() -> boolean)?): boolean
	return not (live and live())
end

function M.may_name(list: { MarkdownRun }, r: Resolver): boolean
	for _, x in list do
		if x.a and mention_link(x.a) then
			return true
		end
	end
	return M.named(list, r.names_now()) ~= list
end

function M.runs(list: { MarkdownRun }, r: Resolver, live: (() -> boolean)?): { MarkdownRun }
	return if settled(live) then M.named(list, r.names()) else list
end

function M.key(list: { MarkdownRun }, r: Resolver, live: (() -> boolean)?): string
	local parts: { string } = {}
	for _, x in M.runs(list, r, live) do
		if x.a then
			local m = r.of(x.a)
			table.insert(parts, if m then `{x.a}\0{m.state or ""}\0{m.title}\0{m.mark or ""}\0{m.meta or ""}\0{m.last or ""}` else "-")
		end
	end
	return table.concat(parts, "\1")
end

function M.may_be_card(list: { MarkdownRun }, r: Resolver): boolean
	return sole(M.named(list, r.names_now()), mention_link) ~= nil
end

function M.card_target(list: { MarkdownRun }, r: Resolver, live: (() -> boolean)?): string?
	if not settled(live) then
		return nil
	end
	return sole(M.named(list, r.names()), function(target: string): boolean
		return r.of(target) ~= nil
	end)
end

function M.text_of(m: any): string
	return m.text or ""
end

function M.mentioned(text: string, r: Resolver): { [string]: boolean }
	local out: { [string]: boolean } = {}
	if text == "" then
		return out
	end
	local names = r.names()
	local named = string.find(text, "zeron-chat:", 1, true) ~= nil or string.find(text, "zeron-agent:", 1, true) ~= nil
	if not named then
		for title in names do
			if string.find(text, title, 1, true) then
				named = true
				break
			end
		end
	end
	if not named then
		return out
	end
	local function runs(list: { MarkdownRun }, by_name: boolean)
		for _, x in if by_name then M.named(list, names) else list do
			if x.a then
				local m = r.of(x.a)
				if m then
					out[m.ref] = true
				end
			end
		end
	end
	local function blocks(list: { any })
		for _, b in list do
			if b.t == "p" then
				runs(b.s, true)
			elseif b.t == "h" then
				runs(b.s, false)
			elseif b.t == "ul" or b.t == "ol" then
				for _, item in b.items do
					blocks(item)
				end
			elseif b.t == "quote" then
				blocks(b.b)
			end
		end
	end
	blocks(MarkdownFind.parse(text))
	return out
end

local STATE_WORDS: { [string]: string } = {
	working = "ds.threads.state.running",
	waiting = "ds.mention.waiting",
	done = "ds.threads.state.done",
	failed = "ds.threads.state.failed",
	stopped = "ds.threads.state.stopped",
}
local TINTS: { [string]: string } = {
	working = "$info",
	waiting = "$warning",
	done = "$success",
	failed = "$danger",
	stopped = "$text.tertiary",
}
local KIND_WORDS: { [Kind]: string } = {
	thread = "ds.mention.thread",
	child = "ds.mention.child",
	subagent = "ds.mention.subagent",
}
local MARK_OF: { [string]: status.Mark } = { done = "tick", waiting = "ask", failed = "cross" }
local DOT = '<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 8 8"><circle cx="4" cy="4" r="3.5" fill="currentColor"/></svg>'
local RING = '<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 8 8"><path d="M4 0.9A3.1 3.1 0 1 0 7.1 4" fill="none" stroke="currentColor" stroke-width="1.5" stroke-linecap="round"/></svg>'

local function chat_state(c: any, listed: any): string?
	if c and c.delegation == "failed" then
		return "failed"
	end
	local st = if listed then listed.status else nil
	if st == "input" or st == "approval" then
		return "waiting"
	elseif st == "working" or st == "waiting" or st == "connecting" or st == "limited" or st == "plan" or st == "woke" then
		return "working"
	elseif c and c.delegation == "running" then
		return "working"
	elseif not (c or listed) then
		return nil
	end
	return "done"
end

local function sub_state(k: Child): string?
	local s = k.sub or {}
	if k.failed or s.status == "failed" then
		return "failed"
	elseif s.status == "running" then
		return "working"
	elseif s.status == "done" or s.status == "stopped" then
		return s.status
	end
	return nil
end

local function model_word(model: string?): string?
	if not model or model == "" then
		return nil
	end
	return string.match(model, "([^/]+)$") or model
end

local function first_said(text: string?): string?
	if not text or not string.find(text, "%S") then
		return nil
	end
	for _, b in MarkdownFind.parse(text) do
		for _, part in MarkdownFind.parts(b) do
			for line in string.gmatch((string.gsub(part, MarkdownFind.PICTURE, "")), "[^\n]+") do
				-- (The engine keeps a message's first 120 characters: a link cut there is left as typed.)
				line = string.gsub(string.gsub(line, "%[([^%]]*)%]%([^%)]*$", "%1"), "%[([^%]]*)$", "%1")
				line = string.gsub(line, "%*%*", "")
				line = string.match(line, "^%s*(.-)%s*$") or ""
				if line ~= "" then
					return line
				end
			end
		end
	end
	return nil
end

local function joined(a: string?, b: string?): string?
	if a and b then
		return `{a} · {b}`
	end
	return a or b
end

function M.resolver(p: { threads: Threads.Threads, chat_of: ((id: string) -> any?)?, open_subagent: ((sub: any) -> ())? }): Resolver
	local threads = p.threads
	local kids = ui.computed(function(): { [string]: Child }
		return children(threads)
	end)
	local function title_of(k: Child): string
		if k.kind ~= "subagent" then
			local c = threads.child(k.ref)
			if c and c.title and c.title ~= "" then
				return c.title
			end
			local listed = if p.chat_of then p.chat_of(k.ref) else nil
			if listed and listed.title and listed.title ~= "" then
				return listed.title
			end
		end
		return k.title or k.ref
	end
	local function target_of(k: Child): string
		return if k.kind == "subagent" then `zeron-agent:{k.ref}` else `zeron-chat:{k.ref}`
	end
	local names = ui.computed(function(): { [string]: string }
		local out: { [string]: string } = {}
		local shared: { [string]: boolean } = {}
		for _, k in kids:get() do
			local title = string.match(title_of(k), "^%s*(.-)%s*$") or ""
			if nameable(title) then
				if out[title] or shared[title] then
					out[title] = nil
					shared[title] = true
				else
					out[title] = target_of(k)
				end
			end
		end
		return out
	end)
	local function of(target: string): Mention?
		local chat = string.match(target, "^zeron%-chat:(.+)$")
		local ref = chat or string.match(target, "^zeron%-agent:(.+)$")
		if not ref then
			return nil
		end
		local k = kids:get()[ref]
		if not k or (k.kind == "subagent") == (chat ~= nil) then
			return nil
		end
		if k.kind == "subagent" then
			local s = k.sub or {}
			local a = if threads.agent then threads.agent() else nil
			local state = sub_state(k)
			local open_subagent = p.open_subagent
			return {
				target = target,
				ref = ref,
				kind = k.kind,
				title = title_of(k),
				state = state,
				word = if state then locale.s(STATE_WORDS[state]) else nil,
				meta = joined(s.kind or k.tag, (if s.model and threads.model_label then threads.model_label(if a then a.harness else nil, s.model) else nil) or model_word(s.model)),
				mark = s.agent or (if a then a.mark else nil),
				open = if open_subagent
					then function()
						local now = kids:peek()[ref]
						open_subagent(if now and now.sub then now.sub else s)
					end
					else nil,
			}
		end
		local c = threads.child(ref)
		local listed = if p.chat_of then p.chat_of(ref) else nil
		local state = chat_state(c, listed)
		local harness = if c then c.harness else nil
		local model = if c then c.model else nil
		local said_model = if model and threads.model_label then threads.model_label(harness, model) else nil
		local open_child, open_beside = threads.open_child, threads.open_beside
		return {
			target = target,
			ref = ref,
			kind = k.kind,
			title = title_of(k),
			state = state,
			word = if state then locale.s(STATE_WORDS[state]) else nil,
			meta = joined(if harness then Threads.harness_name(harness) else nil, said_model or model_word(model)),
			last = first_said(if c then c.reply else nil),
			mark = if k.kind == "child" and c then c.mark or c.agent else nil,
			open = if open_child
				then function()
					open_child(ref)
				end
				else nil,
			beside = if open_beside
				then function()
					open_beside(ref)
				end
				else nil,
		}
	end
	return {
		of = of,
		names = function(): { [string]: string }
			return names:get()
		end,
		names_now = function(): { [string]: string }
			return names:peek()
		end,
	}
end

M.FOLD_MS = 220

local FOLDING: { [string]: boolean } = { thread = true, delegate = true, agent = true }

function M.cards_only(tools: { any }): boolean
	for _, t in tools do
		if not FOLDING[t.kind] then
			return false
		end
	end
	return #tools > 0
end

function M.folded(tools: { any }, folds: (ref: string) -> boolean, limit: ((ref: string) -> any?)?): boolean
	if not M.cards_only(tools) then
		return false
	end
	for _, t in tools do
		local link = if t.kind == "thread" then t.thread elseif t.kind == "delegate" then t.delegate elseif t.kind == "agent" then t.subagent else nil
		if not (link and link.ref and folds(link.ref)) or (limit and limit(link.ref) ~= nil) then
			return false
		end
	end
	return true
end

local KEEP_WHOLE = 60

-- (A short title keeps its words on one line, so the chip never breaks across two.)
function M.label(m: Mention): string
	if (utf8.len(m.title) or #m.title) > KEEP_WHOLE then
		return m.title
	end
	return (string.gsub(string.gsub(m.title, " ", "\u{a0}"), "([/%-])", "%1\u{2060}"))
end

function M.end_icon(m: Mention): { [string]: any }?
	local tint = TINTS[m.state or ""]
	if not tint then
		return nil
	end
	local mark = MARK_OF[m.state or ""]
	if mark then
		return { code = status.MARKS[mark], size = 10, gap = 4, tint = tint }
	end
	return { code = if m.state == "working" then RING else DOT, size = 7, gap = 5, tint = tint, spin = if m.state == "working" then 900 else nil }
end

local function dot(state: string?): Node?
	local tint = TINTS[state or ""]
	if not tint then
		return nil
	end
	if state == "working" then
		return ui.div { class = "mention-dot", shrink = 0, aria_hidden = true, status.Spinner { size = 8, ink = tint } }
	end
	local mark = MARK_OF[state or ""]
	if mark then
		return ui.div { class = "mention-dot", shrink = 0, aria_hidden = true, status.Mark { mark = mark, ink = tint, size = 10 } }
	end
	return ui.div { class = "mention-dot", w = 6, h = 6, shrink = 0, rounded = "$radius.full", bg = tint, aria_hidden = true }
end

local function status_line(m: () -> Mention?): Node
	return ui.presence(function(): string
		local now = m()
		return if now then now.state or "" else ""
	end, function(state: string): Node
		return ui.row {
			gap = ui.raw(6, "the mockup's status line gap"),
			items = "center",
			min_w = 0,
			text_size = "$font.size.xs",
			color = "$text.secondary",
			dot(if state ~= "" then state else nil),
			ui.text {
				function(): string
					local now = m()
					local word = if now then now.word else nil
					local meta = if now then now.meta else nil
					if word and meta then
						return `{word} · {meta}`
					end
					return word or meta or ""
				end,
				literal = true,
				truncate = true,
				min_w = 0,
			},
		}
	end, { min_w = 0 })
end

local function actions(m: Mention): Node
	local open, beside = m.open, m.beside
	return ui.row {
		class = "mention-actions",
		gap = ui.raw(6, "the mockup's button gap"),
		shrink = 0,
		if open
			then Button {
				locale.s(if m.kind == "subagent" then "ds.mention.open_panel" else "ds.threads.open"),
				class = "mention-open",
				tone = "secondary",
				size = "xs",
				on_click = function()
					open()
				end,
			}
			else nil,
		if beside and m.kind ~= "subagent"
			then Button {
				locale.s("ds.mention.open_beside"),
				class = "mention-open-beside",
				tone = "secondary",
				size = "xs",
				on_click = function()
					beside()
				end,
			}
			else nil,
	}
end

function M.preview(m: Mention): Node
	return HoverCard.Solid {
		class = "mention-preview",
		w = ui.raw(300, "the mockup's hover card"),
		rounded = ui.raw(10, "the mockup's hover card"),
		line_height = ui.raw(17, "the mockup's chip line, which its hover card takes"),
		px = "$space.3",
		py = ui.raw(10, "the mockup's hover card"),
		selectable = false,
		ui.text { locale.s(KIND_WORDS[m.kind]), text_size = "$font.size.xs", color = "$text.tertiary", pb = ui.raw(3, "the mockup's kind line") },
		ui.text { m.title, literal = true, wrap = true, weight = "$font.weight.medium", color = "$text.primary", pb = ui.raw(2, "the mockup's title") },
		status_line(function(): Mention?
			return m
		end),
		if m.last then ui.text { m.last, literal = true, wrap = true, text_size = "$font.size.sm", line_height = ui.raw(18, "the mockup's last line, 1.45"), color = "$text.secondary", pt = "$space.2" } else nil,
		ui.div { pt = "$space.2", actions(m) },
	}
end

local function tile(m: Mention): Node
	local box: { [any]: any } = {
		w = 28,
		h = 28,
		shrink = 0,
		rounded = ui.raw(7, "the mockup's card tile"),
		items = "center",
		justify = "center",
		aria_hidden = true,
	}
	if m.mark then
		box[1] = AgentMark.Mark { label = m.mark, mark = m.mark, size = 16, bare = true }
	else
		box.bg = "$zeron.chip.well"
		box.color = "$zeron.chip.glyph"
		box[1] = Icon { name = if m.kind == "subagent" then "bot" elseif m.kind == "thread" then "chat-round-line" else "side-chat", size = 16 }
	end
	return ui.div(box)
end

function M.Card(props: { target: string, mentions: Resolver }): Node
	local r, target = props.mentions, props.target
	local function now(): Mention?
		return r.of(target)
	end
	local m0 = now() :: Mention
	local function title(): string
		local m = now()
		return if m then m.title else m0.title
	end
	local function last(): string?
		local m = now()
		return if m then m.last else nil
	end
	return ui.column {
		class = "mention-card",
		w_full = true,
		min_w = 0,
		border = 1,
		border_color = "$border",
		rounded = ui.raw(10, "the mockup's mention card"),
		overflow = "hidden",
		selectable = false,
		hover = { bg = "$hover" },
		ui.row {
			w_full = true,
			min_w = 0,
			items = "start",
			ui.button {
				class = "mention-card-open",
				label = function(): string
					return locale.s("ds.mention.card", { kind = locale.s(KIND_WORDS[m0.kind]), title = title() })
				end,
				grow = 1,
				min_w = 0,
				h = "auto" :: any,
				p = 0,
				pl = "$space.3",
				py = ui.raw(10, "the mockup's mention card"),
				bg = "#00000000",
				hover = { bg = "#00000000" },
				active = { bg = "#00000000" },
				cursor = "pointer",
				on_click = function(keys: any?)
					local m = now()
					if not m then
						return
					end
					if keys and keys.cmd and m.beside then
						m.beside()
					elseif m.open then
						m.open()
					end
				end,
				ui.column {
					w_full = true,
					min_w = 0,
					gap = "$space.2",
					ui.row {
						w_full = true,
						min_w = 0,
						gap = ui.raw(10, "the mockup's card tile gap"),
						items = "center",
						tile(m0),
						ui.column {
							grow = 1,
							min_w = 0,
							gap = ui.raw(2, "the mockup's title to status"),
							ui.text { title, literal = true, truncate = true, min_w = 0, weight = "$font.weight.medium", color = "$text.primary" },
							status_line(now),
						},
					},
					ui.show(function(): boolean
						return last() ~= nil
					end, ui.text {
						function(): string
							return last() or ""
						end,
						literal = true,
						truncate = true,
						min_w = 0,
						pl = ui.raw(38, "under the title, past the tile"),
						text_size = "$font.size.sm",
						color = "$text.secondary",
					}),
				},
			},
			ui.div { shrink = 0, pt = ui.raw(12, "level with the tile"), pr = "$space.3", pl = "$space.2", actions(m0) },
		},
	}
end

return M
