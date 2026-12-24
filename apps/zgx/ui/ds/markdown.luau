local control = require("@self/control")
local token = require("@self/token")
local Icon = require("@self/icon")
local Lightbox = require("@self/lightbox")
local ReplyPicture = require("@self/reply_picture")
local Checkbox = require("@self/checkbox")
local ToggleButton = require("@self/toggle_button")
local Syntax = require("@self/syntax")
local Motion = require("@self/motion")
local Links = require("@ds/links")
local Rail = require("@self/rail")
local FileIcon = require("@self/file_icons")
local Mark = require("@self/mark")
-- LaTeX math: `$$…$$` and `$…$` read before markdown is (ds/math).
local Math = require("@self/math")
local Mermaid = require("@self/mermaid")
local Visual = require("@self/visual")
local MarkdownFind = require("@self/markdown_find")
local AnnotationLayer = require("@self/annotation_layer")
type Wash = { lines: { string }, used: { [string]: boolean }, color: string }
local AttachmentMentions = require("@self/attachment_mentions")
local locale = require("@self/locale")
local look = require("@self/look")
local References = require("@self/references")
local FileCard = require("@self/file_card")
local PythonRun = require("@self/python_run")
local CodeStrip = require("@self/code_strip")
local Mentions = require("@self/chat_mentions")

export type LinkEntry = Links.Entry
export type FileCards = FileCard.Files
type Window = { key: string, view: Ref, offset: State<number>, live: (() -> boolean)?, at_end: State<boolean>?, row: Ref? }
export type Props = {
	veil: boolean?,
	veil_seed: boolean?,
	text: string | () -> string,
	key: string?,
	breaks: boolean?,
	track: ((block: Ref) -> () -> ())?,
	image: ((src: string) -> string?)?,
	image_size: ((src: string) -> (number?, number?))?,
	open: ((target: string) -> ())?,
	link_menu: ((target: string) -> { Links.Entry }?)?,
	-- Whether a link's target is a file `open` opens (gpui's `with_file_link_glyphs`).
	file_link: ((target: string) -> boolean)?,
	-- A thread mention's agent mark, by its chat (`zeron-chat:<id>`).
	chat_mark: ((chat: string) -> string?)?,
	mentions: Mentions.Resolver?,
	-- The chat's terminal: whether it can run a shell block now, and what
	-- runs one (its text as it is to be typed). Without it, no Run.
	run_code: RunCode?,
	attachment_icon: ((target: string) -> string?)?,
	invocations: boolean?,
	-- What a link is drawn as, rather than as a link: one of the chat's
	-- files (`file`: the chip a prompt's mention is), or one of its agent's
	-- skills (`skill`, its name: the chip a picked skill is). Nil: a link.
	link_chip: ((target: string) -> { file: boolean?, skill: string? }?)?,
	file_cards: FileCard.Files?,
	-- What the message carries, by name (a sent prompt's: its files,
	-- pictures, quotes, chats…): an "(attachment: <name>)" in its words
	-- naming one of them is drawn as that one's chip. (Only a prompt's:
	-- words that say so of nothing it carries stay words.)
	attached: { [string]: { kind: string, icon: string? } }?,
	task: ((k: number, done: boolean) -> ())?,
	window: Window?,
	pictures: ReplyPicture.Pictures?,
	group: string?,
	find: Find?,
	-- The text an open annotation input washes here (ds/annotation_layer),
	-- nil for none: the blocks holding it are made again as it comes and goes.
	wash: (() -> string?)?,
	-- A step smaller (a thought's words in the work tree): the prose's small
	-- size and line, headings at it too, blocks a little closer.
	small: boolean?,
	ink: string?,
	-- Set for an agent's own reply, and only there: its `visual` fences are drawn as
	-- visuals (ds/visual), each known by `id` and its block's number. A script's send
	-- button speaks as the person, so anyone else's words keep theirs as code.
	visuals: { id: string, on_send: ((text: string) -> boolean)?, live: (() -> boolean)?, hold: ((of: Ref, within: Ref, grows: boolean) -> ())? }?,
}
export type FindAt = { key: string, block: number, k: number }
export type Find = {
	key: string,
	query: () -> string,
	current: () -> FindAt?,
	reveal: ((block: Ref) -> ())?,
}

local VEIL_MIN, VEIL_MAX, VEIL_EMA_SEED, VEIL_GAP_MAX = 120, 400, 160, 1000
type VeilChunk = { from: number, to: number, started: number, ms: number, boost: number }
type VeilElem = { text: string, chunks: { VeilChunk }, ema: number, last: number? }
type Veil = { elems: { [string]: VeilElem }, seeding: boolean }
local VEIL_MOST = 400
local veils_now: { [string]: Veil } = {}
local veils_old: { [string]: Veil } = {}
local veil_count = 0
local function veil_of(key: string, seeding: boolean): Veil
	local v = veils_now[key]
	if v then
		return v
	end
	v = veils_old[key]
	if not v then
		v = { elems = {}, seeding = seeding }
	end
	if veil_count >= VEIL_MOST then
		veils_now, veils_old, veil_count = {}, veils_now, 0
	end
	veil_count += 1
	veils_now[key] = v
	return v
end
local function utf8_floor(s: string, k: number): number
	local len = #s
	if k <= 0 then
		return 0
	end
	if k >= len then
		return len
	end
	while k > 0 and bit32.band(string.byte(s, k + 1), 0xC0) == 0x80 do
		k -= 1
	end
	return k
end
local function utf8_ceil(s: string, k: number): number
	local len = #s
	if k <= 0 then
		return 0
	end
	if k >= len then
		return len
	end
	while k < len and bit32.band(string.byte(s, k + 1), 0xC0) == 0x80 do
		k += 1
	end
	return k
end
-- Inline markdown delimiter bytes that streaming mending (`zgx`'s Mender) may
-- add or drop in place as a block settles (`*`, `_`, `~`, `` ` ``, `[`, `]`, `\`).
local function is_md_syntax(b: number): boolean
	return b == 42 or b == 95 or b == 126 or b == 96 or b == 91 or b == 93 or b == 92
end
local function syntax_covered(old: string, new: string, p: number): number?
	local i, j = p + 1, p + 1
	local olen, nlen = #old, #new
	while i <= olen and j <= nlen do
		if string.byte(old, i) == string.byte(new, j) then
			i += 1
			j += 1
		else
			local skipped = 0
			while skipped < 4 and j + skipped <= nlen and is_md_syntax(string.byte(new, j + skipped)) do
				skipped += 1
			end
			if skipped > 0 and (j + skipped > nlen or string.byte(old, i) == string.byte(new, j + skipped)) then
				j += skipped
			else
				local removed = 0
				while removed < 4 and i + removed <= olen and is_md_syntax(string.byte(old, i + removed)) do
					removed += 1
				end
				if removed > 0 and (i + removed > olen or string.byte(old, i + removed) == string.byte(new, j)) then
					i += removed
				else
					return nil
				end
			end
		end
	end
	while i <= olen and is_md_syntax(string.byte(old, i)) do
		i += 1
	end
	if i <= olen then
		return nil
	end
	return utf8_floor(new, j - 1)
end
local function veil_chunks(v: Veil, id: string, text: string, seed: boolean?): { VeilChunk }
	local e = v.elems[id]
	if not e then
		e = { text = if v.seeding or seed then text else "", chunks = {}, ema = VEIL_EMA_SEED, last = nil } :: any
		v.elems[id] = e
	end
	local now = ui.now()
	if text ~= e.text then
		local p = 0
		local most = math.min(#text, #e.text)
		while p < most and string.byte(text, p + 1) == string.byte(e.text, p + 1) do
			p += 1
		end
		p = utf8_floor(text, p)
		local covered = p
		local shifted = false
		if p < #e.text then
			local repaired = syntax_covered(e.text, text, p)
			if repaired then
				covered = utf8_floor(text, repaired)
				shifted = true
			end
		end
		local kept: { VeilChunk } = {}
		local prev_to = 0
		if shifted then
			local delta = covered - #e.text
			for _, c in e.chunks do
				if c.to <= p then
					c.from = math.max(utf8_floor(text, c.from), prev_to)
					c.to = utf8_floor(text, c.to)
				elseif c.from < p then
					c.from = math.max(utf8_floor(text, c.from), prev_to)
					c.to = utf8_floor(text, math.clamp(c.to + delta, p, covered))
				else
					c.from = math.max(utf8_floor(text, math.clamp(c.from + delta, p, covered)), prev_to)
					c.to = utf8_floor(text, math.clamp(c.to + delta, p, covered))
				end
				if c.from < c.to then
					prev_to = c.to
					table.insert(kept, c)
				end
			end
		else
			for _, c in e.chunks do
				if c.from < p then
					c.from = math.max(utf8_floor(text, c.from), prev_to)
					c.to = utf8_floor(text, math.min(c.to, p))
					if c.from < c.to then
						prev_to = c.to
						table.insert(kept, c)
					end
				end
			end
		end
		e.chunks = kept
		if #text > covered then
			if e.last then
				e.ema = e.ema * 0.7 + math.min(now - e.last, VEIL_GAP_MAX) * 0.3
			end
			e.last = now
			table.insert(e.chunks, { from = covered, to = #text, started = now, ms = math.clamp(e.ema * 3, VEIL_MIN, VEIL_MAX), boost = 1 })
		end
		e.text = text
	end
	local going: { VeilChunk } = {}
	for _, c in e.chunks do
		if (now - c.started) * c.boost < c.ms then
			table.insert(going, c)
		end
	end
	e.chunks = going
	local boost = 1 + 0.3 * math.max(#going - 2, 0)
	for _, c in going do
		if boost > c.boost then
			c.boost = boost
		end
	end
	return going
end
local accented_ink = look.accented_ink

-- A chunk's fade, as a span takes it (`fade_in`): zgx draws it, to the span's own colour.
local function veil_fade(c: VeilChunk): { start: number, ms: number, power: number }
	return { start = c.started, ms = c.ms / c.boost, power = 1.6 }
end
local function veil_pieces(fading: { VeilChunk }, from: number, to: number, piece: (s: number, e: number, c: VeilChunk?) -> ())
	local at = from
	for _, c in fading do
		local s, e = math.max(c.from + 1, at), math.min(c.to, to)
		if s <= e then
			if s > at then
				piece(at, s - 1, nil)
			end
			piece(s, e, c)
			at = e + 1
		end
	end
	if at <= to then
		piece(at, to, nil)
	end
end

-- (`tasks`: each task item's place among them, from the latest parse.)
export type RunCode = { can: () -> boolean, run: (text: string) -> (), python: PythonRun.Runner? }

type Ctx = {
	window: Window?,
	veil: Veil?,
	run_code: RunCode?,
	veil_seed: boolean?,
	image: ((src: string) -> string?)?,
	image_size: ((src: string) -> (number?, number?))?,
	open: ((target: string) -> ())?,
	link_menu: ((target: string) -> { Links.Entry }?)?,
	file_link: ((target: string) -> boolean)?,
	chat_mark: ((chat: string) -> string?)?,
	mentions: Mentions.Resolver?,
	attachment_icon: ((target: string) -> string?)?,
	invocations: boolean?,
	link_chip: ((target: string) -> { file: boolean?, skill: string? }?)?,
	file_cards: FileCard.Files?,
	files_known: FileCard.Files?,
	live: (() -> boolean)?,
	hold: (() -> ())?,
	chains: { [number]: FileChain }?,
	attached: { [string]: { kind: string, icon: string? } }?,
	task: ((k: number, done: boolean) -> ())?,
	tasks: { [any]: number },
	pictures: ReplyPicture.Pictures?,
	group: string?,
	find: { q: string, cur: number, n: number }?,
	-- An open annotation's lines to wash, each once (ds/annotation_layer).
	wash: Wash?,
	-- Set a step smaller (Props' `small`).
	small: boolean?,
	source: (() -> string)?,
	-- How many rendered markdown code blocks this one sits in.
	depth: number?,
	visuals: { id: string, on_send: ((text: string) -> boolean)?, live: (() -> boolean)?, hold: ((of: Ref, within: Ref, grows: boolean) -> ())? }?,
}

local orders: { [string]: { ReplyPicture.Entry } } = {}

local function enlist(group: string, b: { src: string, alt: string })
	local order = orders[group] or {}
	orders[group] = order
	for _, e in order do
		if e.src == b.src then
			return
		end
	end
	table.insert(order, { src = b.src, alt = b.alt })
end

local function parse(text: string, opts: MarkdownOptions): { MarkdownBlock }
	return MarkdownFind.parse(text, opts)
end

local OPEN_BOX, DONE_BOX = "☐ ", "☑ "

local function task_of(item: { MarkdownBlock }): boolean?
	local first = item[1]
	if not first or first.t ~= "p" or not first.s[1] then
		return nil
	end
	local x = first.s[1].x
	if string.sub(x, 1, #OPEN_BOX) == OPEN_BOX then
		return false
	elseif string.sub(x, 1, #DONE_BOX) == DONE_BOX then
		return true
	end
	return nil
end

local function without_box(item: { MarkdownBlock }): { MarkdownBlock }
	local first = item[1] :: any
	local runs_ = table.clone(first.s)
	local head = table.clone(runs_[1])
	head.x = string.sub(head.x, #OPEN_BOX + 1)
	if head.x == "" then
		table.remove(runs_, 1)
	else
		runs_[1] = head
	end
	local p = table.clone(first)
	p.s = runs_
	local out = table.clone(item)
	out[1] = p
	return out
end

local function number_tasks(list: { MarkdownBlock }, into: { [any]: number })
	local n = 0
	local function walk(bs: { MarkdownBlock })
		for _, b in bs do
			if b.t == "ul" or b.t == "ol" then
				for _, item in b.items do
					if task_of(item) ~= nil then
						n += 1
						into[item] = n
					end
					walk(item)
				end
			elseif b.t == "quote" then
				walk(b.b)
			end
		end
	end
	walk(list)
end


local SIZE = "$zeron.prose.size"
local LINE = "$zeron.prose.line"
local SMALL_SIZE = "$zeron.prose.small.size"
local SMALL_LINE = "$zeron.prose.small.line"

local function size_of(ctx: Ctx?): (string, string)
	if ctx and ctx.small then
		return SMALL_SIZE, SMALL_LINE
	end
	return SIZE, LINE
end

local function opens(a: string): boolean
	return string.match(a, "^https?://") ~= nil or string.match(a, "^mailto:") ~= nil
end

local CHIP_PADDING = { 2, 7, 2 }
local CHIP_PADDING_TIGHT = { 2, 7, 3 }
-- (Spans take a number, not a token: read as the span is made.)
local CHIP_RADIUS = look.corner(function(): number
	return 5
end)
local CHIP_WELL_RADIUS = look.corner(function(): number
	return 3
end)
local CODE_RADIUS = look.corner(function(): number
	return 4.5
end)
local function chip_padding(span: { [any]: any }): { number }
	return if span.text_size ~= nil then CHIP_PADDING_TIGHT else CHIP_PADDING
end
local function chip_icon(icon: { [string]: any }): { [string]: any }
	icon.size = 13
	icon.gap = 2
	icon.bg = "$zeron.chip.well"
	icon.radius = CHIP_WELL_RADIUS()
	icon.pad = 2
	return icon
end

-- A mention in a prompt (Zeron's `[name](zeron-file:path)`, a chat's
-- `zeron-chat:`, a task's `zeron-task:`): a chip in the line, as Zeron's sent bubble draws it
-- (transcript.rs `user_bubble_text`, composer/chip.rs `paint_chip`): its
-- name in the body's ink on the composer chip's wash, corner 5, its file's
-- icon (or a chat's) before it. Its click is the document's `open`.
local function mention_chip(span: { [any]: any }, target: string, name: string, ctx: Ctx?, mention: Mentions.Mention?)
	local chat = string.match(target, "^zeron%-chat:") ~= nil
	local dir = string.sub(target, -1) == "/"
	local file = string.match(string.match(target, "^[^#]*") or target, "([^/]+)/?$") or name
	file = string.match(file, "^(.-):%d") or file
	span.color = nil
	local dark = string.find(ui.theme.kind(), "dark", 1, true) ~= nil
	-- (One pill, zgx d6582b32: icon, gap, name and padding on one wash,
	-- not underlined at rest; its text is the name alone, so a selection
	-- across it copies the name.)
	span.underline = false
	span.underline_offset = nil
	span.hover = {}
	span.bg = "$zeron.chip.bg"
	span[1] = if mention then Mentions.label(mention) else name
	span.padding = chip_padding(span)
	span.radius = CHIP_RADIUS()
	if mention then
		span.weight = nil
		span.label = mention.title
	end
	local mark = if mention then mention.mark
		elseif chat and ctx and ctx.chat_mark then ctx.chat_mark(string.match(target, "^zeron%-chat:(.*)$") or "")
		else nil
	local own = if chat or mention then Mark.chip_icon(mark, 14, 3) else nil
	span.icon = if own then own
		elseif mention and mention.kind == "subagent" then chip_icon { src = "assets/icons/ui/bot.svg", tint = "$zeron.chip.glyph" }
		elseif mention and mention.kind == "thread" then chip_icon { src = "assets/icons/ui/chat-round-line.svg", tint = "$zeron.chip.glyph" }
		elseif chat then chip_icon { src = "assets/icons/ui/side-chat.svg", tint = "$zeron.chip.glyph" }
		elseif string.match(target, "^zeron%-task:") then chip_icon { src = "assets/icons/ui/check-circle.svg", tint = "$zeron.chip.glyph" }
		else chip_icon { src = FileIcon.src(if string.find(file, ".", 1, true) or dir then file else name, dir, dark) }
	if mention then
		span.icon_end = Mentions.end_icon(mention)
		span.tooltip = Mentions.preview(mention)
		span.tooltip_interactive = true
		span.tooltip_delay = 300
	end
end

local ATTACHED = "%(attachment: ([^%)\n]+)%)"
local function attached_runs(list: { MarkdownRun }, ctx: Ctx?): { MarkdownRun }
	local carried = if ctx then ctx.attached else nil
	if not carried then
		return list
	end
	local out: { MarkdownRun }? = nil
	for i, r in list do
		local pieces: { MarkdownRun }? = nil
		if not r.a and not r.c and not r.img and type(r.x) == "string" and string.find(r.x, "(attachment: ", 1, true) then
			local at, copied = 1, 1
			while true do
				local s, e, name = string.find(r.x, ATTACHED, at)
				if not s or not e then
					break
				end
				if carried[name] then
					pieces = pieces or {}
					if s > copied then
						local before = table.clone(r)
						before.x = string.sub(r.x, copied, s - 1)
						table.insert(pieces :: any, before)
					end
					local chip = table.clone(r) :: any
					chip.x = string.sub(r.x, s, e)
					chip.attached = name
					table.insert(pieces :: any, chip)
					copied = e + 1
				end
				at = e + 1
			end
			if pieces and copied <= #r.x then
				local rest = table.clone(r)
				rest.x = string.sub(r.x, copied)
				table.insert(pieces :: any, rest)
			end
		end
		if pieces and not out then
			out = table.move(list, 1, i - 1, 1, {})
		end
		if out then
			for _, p in pieces or { r } do
				table.insert(out :: any, p)
			end
		end
	end
	return out or list
end

-- An attached item's chip, named in the words: its kind's icon (a file's
-- by its name; a chat's, a picture's, a quote's glyph), its name.
local function attachment_chip(span: { [any]: any }, name: string, item: { kind: string, icon: string?, thumb: string? })
	local dark = string.find(ui.theme.kind(), "dark", 1, true) ~= nil
	span.underline = false
	span.underline_offset = nil
	span.hover = {}
	span.color = nil
	span.bg = "$zeron.chip.bg"
	span[1] = name
	span.padding = chip_padding(span)
	span.radius = CHIP_RADIUS()
	local glyph = if item.kind == "chat" then "side-chat" elseif item.kind == "image" then "gallery" else item.icon
	span.icon = if item.thumb then { src = item.thumb, size = 16, gap = 3 }
		elseif glyph then chip_icon { src = `assets/icons/ui/{glyph}.svg`, tint = "$zeron.chip.glyph" }
		else chip_icon { src = FileIcon.src(name, false, dark) }
end

local function invocation_chip(span: { [any]: any }, name: string)
	local glyph = if string.sub(name, 1, 1) == "/" then "command" else "magic-stick"
	if string.sub(name, 1, 1) == "$" then
		name = string.sub(name, 2)
	end
	span.color = nil
	span.underline = false
	span.underline_offset = nil
	span.hover = {}
	span.bg = "$zeron.chip.bg"
	span[1] = name
	span.padding = chip_padding(span)
	span.radius = CHIP_RADIUS()
	span.icon = chip_icon { src = `assets/icons/ui/{glyph}.svg`, tint = "$zeron.chip.glyph" }
end

local URL = "https?://[%w%-%._~:/%?#%[%]@!%$&'%(%)%*%+,;=%%]+"
local function trimmed(url: string): string
	while true do
		local last = string.sub(url, -1)
		if string.find(".,;:!?'\"", last, 1, true) then
			url = string.sub(url, 1, -2)
		elseif last == ")" and select(2, string.gsub(url, "%(", "")) < select(2, string.gsub(url, "%)", "")) then
			url = string.sub(url, 1, -2)
		else
			return url
		end
	end
end
local function autolinked(list: { MarkdownRun }): { MarkdownRun }
	local out: { MarkdownRun }? = nil
	for i, r in list do
		local pieces: { MarkdownRun }? = nil
		if not r.a and not r.c and not r.img and type(r.x) == "string" and string.find(r.x, "https?://") then
			pieces = {}
			local at, copied = 1, 1
			while true do
				local s, e = string.find(r.x, URL, at)
				if not s then
					break
				end
				local url = trimmed(string.sub(r.x, s, e :: number))
				if #url > #"https://" then
					if s > copied then
						local before = table.clone(r)
						before.x = string.sub(r.x, copied, s - 1)
						table.insert(pieces :: any, before)
					end
					local link = table.clone(r)
					link.x = url
					link.a = url
					table.insert(pieces :: any, link)
					copied = s + #url
					at = copied
				else
					at = (e :: number) + 1
				end
			end
			if #(pieces :: any) == 0 then
				pieces = nil
			elseif copied <= #r.x then
				local rest = table.clone(r)
				rest.x = string.sub(r.x, copied)
				table.insert(pieces :: any, rest)
			end
		end
		if pieces and not out then
			out = table.move(list, 1, i - 1, 1, {})
		end
		if out then
			if pieces then
				table.move(pieces, 1, #pieces, #out + 1, out)
			else
				table.insert(out, r)
			end
		end
	end
	return out or list
end

local FILE_GLYPH_SIZE, FILE_GLYPH_GAP = 12, 4
local GENERIC_FILE = FileIcon.of("\0")

-- gpui's `sole_file_reference`: a paragraph of one file link, or one bare name its icon knows.
local function sole_file(list: { MarkdownRun }, ctx: Ctx?): (string?, boolean)
	local file_link = if ctx then ctx.file_link else nil
	if not file_link then
		return nil, false
	end
	local target: string? = nil
	local plain = ""
	for _, r in list do
		if r.x ~= "" or r.img then
			if r.img then
				return nil, false
			end
			if r.a then
				if (target and target ~= r.a) or plain ~= "" or string.match(r.a, "^zeron%-") then
					return nil, false
				end
				target = r.a
			elseif r.c or target then
				return nil, false
			else
				plain ..= r.x
			end
		end
	end
	if target then
		return if file_link(target) then target else nil, true
	end
	local word = string.match(plain, "^%s*(%S+)%s*$")
	if word and file_link(word) and FileIcon.of(string.match(word, "([^/]+)$") or word) ~= GENERIC_FILE then
		return word, false
	end
	return nil, false
end
-- Sentinel href emitted by zgx's streaming mender while a link URL is still
-- arriving: styled as a link, never clickable and never resolved as a chip.
local PENDING_LINK = "zgx:pending-link"

local function runs_now(list: { MarkdownRun }, style: { [string]: any }?, ctx: Ctx?, veil_id: string?): Node
	list = attached_runs(autolinked(list), ctx)
	local size, line = size_of(ctx)
	local props: { [any]: any } = {
		wrap = true,
		text_size = size,
		line_height = line,
		color = "$text.primary",
	}
	if style then
		for k, v in style do
			props[k] = v
		end
	end
	local inline = ui.theme.get("zeron.prose.code.inline")
	local f = if ctx then ctx.find else nil
	local found: { { number } } = if f then MarkdownFind.occurrences(MarkdownFind.words(list), f.q) else {}
	local base = if f then f.n else 0
	local cur = if f then f.cur else 0
	if f then
		f.n += #found
	end
	local marks: { { any } } = {}
	for i, m in found do
		table.insert(marks, { m[1], m[2], if base + i == cur then "$zeron.editor.match_current" else "$zeron.editor.match" })
	end
	-- An open annotation's text washed where it lies (each of its lines once in the text), clear of a find's marks.
	local w = if ctx then ctx.wash else nil
	if w then
		local said = MarkdownFind.words(list)
		for _, line in w.lines do
			if not w.used[line] then
				local s, e = string.find(said, line, 1, true)
				local clear = s ~= nil
				for _, m in found do
					if s and e and m[1] <= e and m[2] >= s then
						clear = false
					end
				end
				if s and e and clear then
					w.used[line] = true
					table.insert(marks, { s, e, w.color })
				end
			end
		end
		table.sort(marks, function(a, b)
			return a[1] < b[1]
		end)
	end
	local pos = 0
	local veil = if ctx then ctx.veil else nil
	local fading: { VeilChunk } = {}
	if veil and veil_id then
		local flat: { string } = {}
		for _, run in list do
			table.insert(flat, if run.img then MarkdownFind.PICTURE else run.x)
		end
		fading = veil_chunks(veil, veil_id, table.concat(flat), if ctx then ctx.veil_seed else nil)
	end
	local function emit(span: { [any]: any }, text: string)
		local from, to = pos + 1, pos + #text
		pos = to
		if span.icon then
			for i, m in marks do
				if m[1] <= to and m[2] >= from then
					span.bg = if base + i == cur then "$zeron.editor.match_current" else "$zeron.editor.match"
				end
			end
			table.insert(props, ui.span(span))
			return
		end
		if #fading > 0 and #marks == 0 and span[1] == text and veil and span.padding then
			local newest: VeilChunk? = nil
			veil_pieces(fading, from, to, function(_s: number, _e: number, c: VeilChunk?)
				newest = c or newest
			end)
			if newest then
				span.fade_in = veil_fade(newest)
			end
			table.insert(props, ui.span(span))
			return
		end
		if #fading > 0 and #marks == 0 and span[1] == text and veil then
			local cur_b = 0
			veil_pieces(fading, from, to, function(_s: number, e: number, c: VeilChunk?)
				local hi = if e >= to then #text else utf8_floor(text, e - from + 1)
				if hi <= cur_b then
					return
				end
				local piece = table.clone(span)
				piece[1] = string.sub(text, cur_b + 1, hi)
				cur_b = hi
				if c then
					piece.fade_in = veil_fade(c)
				end
				table.insert(props, ui.span(piece))
			end)
			if cur_b < #text then
				local rest = table.clone(span)
				rest[1] = string.sub(text, cur_b + 1)
				table.insert(props, ui.span(rest))
			end
			return
		end
		if #marks == 0 or span[1] ~= text then
			table.insert(props, ui.span(span))
			return
		end
		local cur_b = 0
		for _, m in marks do
			local s, e = math.max(m[1], from), math.min(m[2], to)
			if s <= e then
				local lo = math.max(utf8_floor(text, s - from), cur_b)
				local hi = utf8_ceil(text, e - from + 1)
				if lo > cur_b then
					local before = table.clone(span)
					before[1] = string.sub(text, cur_b + 1, lo)
					table.insert(props, ui.span(before))
					cur_b = lo
				end
				if hi > cur_b then
					local hit = table.clone(span)
					hit[1] = string.sub(text, cur_b + 1, hi)
					hit.bg = m[3]
					table.insert(props, ui.span(hit))
					cur_b = hi
				end
			end
		end
		if cur_b < #text then
			local rest = table.clone(span)
			rest[1] = string.sub(text, cur_b + 1)
			table.insert(props, ui.span(rest))
		end
	end
	local file_link = if ctx then ctx.file_link else nil
	local sole = sole_file(list, ctx) ~= nil
	for i, run in list do
		-- A picture among the words, not drawn as one (a reply's that it can
		-- show are: `block`'s paragraph): the link it is, by its alt or its
		-- file's name, as Zeron's markdown keeps a picture the host won't
		-- draw. (One byte to a find: ds/markdown_find `words`.)
		local r = run
		if run.img then
			r = table.clone(run)
			r.x = if run.x ~= "" then run.x else (string.match(run.img, "([^/]+)$") or run.img)
			r.a = run.a or run.img
		end
		local span: { [any]: any } = { r.x, literal = true }
		if r.b then
			span.weight = ui.raw(600, "semibold; a span's weight takes no token")
		end
		if r.i then
			span.italic = true
		end
		if r.s then
			span.strike = true
		end
		if r.c then
			span.font = look.code_family()
			span.bg = "$zeron.prose.code_wash"
			span.color = accented_ink(span.color)
			span.padding = { 4, 1 }
			span.radius = CODE_RADIUS()
			span.text_size = inline
		end
		local pending = r.a == PENDING_LINK
		local chip = if r.a and not pending and ctx and ctx.link_chip and not opens(r.a) then ctx.link_chip(r.a) else nil
		local mention = if r.a and not pending and ctx and ctx.mentions then ctx.mentions.of(r.a) else nil
		local stray = mention == nil and r.a ~= nil and string.match(r.a, "^zeron%-agent:") ~= nil
		local named = (r :: any).attached
		if named and ctx and ctx.attached and ctx.attached[named] then
			attachment_chip(span, named, ctx.attached[named])
		elseif r.a and string.match(r.a, "^zeron%-invoke:") then
			invocation_chip(span, r.x)
		elseif r.a and (string.match(r.a, "^zeron%-image:%d+$") or string.match(r.a, "^zeron%-attachment:%d+$")) then
			local is_image = string.match(r.a, "^zeron%-image:") ~= nil
				or AttachmentMentions.is_image_name(r.x)
				or (ctx ~= nil and ctx.attached ~= nil and ctx.attached[r.x] ~= nil and ctx.attached[r.x].kind == "image")
			attachment_chip(span, r.x, {
				kind = if is_image then "image" else "file",
				thumb = if ctx and ctx.attachment_icon then ctx.attachment_icon(r.a) else nil,
			})
		elseif r.a and string.match(r.a, "^zeron%-annotation:") then
			attachment_chip(span, r.x, { kind = "file", icon = "cursor" })
		elseif chip and chip.skill then
			invocation_chip(span, "$" .. chip.skill)
		elseif r.a and not stray then
			-- (Its ink the accent with "Accent colour throughout", as the
			-- shipping app's; else the text's own.)
			span.color = accented_ink(span.color)
			span.underline = true
			span.underline_offset = 4
			span.hover = { underline = true, color = "$accent" }
			if not pending then
				if
					mention
					or string.match(r.a, "^zeron%-file:")
					or string.match(r.a, "^zeron%-chat:")
					or string.match(r.a, "^zeron%-task:")
					or (chip and chip.file)
				then
					mention_chip(span, r.a, r.x, ctx, mention)
				end
				local target = r.a
				local open = if ctx then ctx.open else nil
				local asked = if ctx then ctx.link_menu else nil
				if mention then
					local go, beside = mention.open, mention.beside
					span.href = target
					span.on_click = function(keys: any?): boolean
						if keys and keys.cmd and beside then
							beside()
						elseif go then
							go()
						end
						return true
					end
				elseif opens(target) then
					-- A link of its own (its cursor, role and menu); the app's
					-- opener takes its click where it takes links (ds/links: its
					-- browser tab), which keeps the href from opening outside.
					span.href = target
					-- (⌘-click: the default browser, as gpui's `LinkAction::External`.)
					span.on_click = function(keys: any?): boolean
						if keys and keys.cmd then
							Links.outside(target)
							return true
						end
						return Links.take(target)
					end
				elseif open then
					span.href = target
					-- (⌘-click on a file opens nothing, as gpui's `activate_session_link` refuses External.)
					span.on_click = function(keys: any?): boolean
						if not (keys and keys.cmd) or string.match(target, "^zeron%-chat:") or string.match(target, "^zeron%-task:") then
							open(target)
						end
						return true
					end
				end
				-- Its menu, by its kind (ds/links), built as it opens.
				if (opens(target) or open or asked) and not (mention and mention.kind == "subagent") then
					span.context_menu = Links.menu_for(target, function(): { Links.Entry }?
						local own = if asked then asked(target) else nil
						if own ~= nil or opens(target) then
							return own
						end
						return Links.other(target, if open
							then function()
								open(target)
							end
							else nil)
					end)
				end
			end
		end
		if r.img then
			pos += #MarkdownFind.PICTURE
			table.insert(props, ui.span(span))
		else
			emit(span, r.x)
		end
		local after = list[i + 1]
		if r.a and not r.img and not sole and file_link and (not after or after.a ~= r.a) and not string.match(r.a, "^zeron%-") and file_link(r.a) then
			table.insert(props, ui.span {
				"",
				class = "md-file-glyph",
				padding = { FILE_GLYPH_GAP / 2, 0 },
				icon = { src = "assets/icons/ui/arrow-up-right.svg", size = FILE_GLYPH_SIZE, gap = 0, tint = "$text.tertiary" },
			})
		end
	end
	return ui.rich(props)
end

local TABLE_SHORT = 20
local TABLE_FLOOR = 144
local TABLE_SHARE = 40

-- A run of words, its links that the page may draw as chips (a reply's
-- link to a file of the chat's, to one of its agent's skills: `link_chip`)
-- built again when what the page says of them changes (the chat's skills
-- read after it showed), so it's the same as if they'd been known first.
-- Words with none of those links: built once.
local function path_spans(x: string): { { from: number, path: string } }
	local out = {}
	local at = 1
	while true do
		local s, e = string.find(x, "~?/[^%s]+", at)
		if not s then
			return out
		end
		local path = trimmed(string.sub(x, s, e :: number))
		if (s == 1 or string.find(string.sub(x, s - 1, s - 1), "[%s%(%[\"']")) and string.match(path, "%.%w+$") then
			table.insert(out, { from = s, path = path })
		end
		at = (e :: number) + 1
	end
end

local function bare_paths(list: { MarkdownRun }, file_link: (target: string) -> boolean): { string }
	local out: { string } = {}
	for _, r in list do
		if not r.a and not r.c and not r.img and type(r.x) == "string" then
			for _, span in path_spans(r.x) do
				if file_link(span.path) and not table.find(out, span.path) then
					table.insert(out, span.path)
				end
			end
		end
	end
	return out
end

local function path_linked(list: { MarkdownRun }, found: { [string]: boolean }): { MarkdownRun }
	local out: { MarkdownRun } = {}
	for _, r in list do
		local copied = 1
		if not r.a and not r.c and not r.img and type(r.x) == "string" then
			for _, span in path_spans(r.x) do
				if found[span.path] then
					if span.from > copied then
						local before = table.clone(r)
						before.x = string.sub(r.x, copied, span.from - 1)
						table.insert(out, before)
					end
					local link = table.clone(r)
					link.x = span.path
					link.a = span.path
					table.insert(out, link)
					copied = span.from + #span.path
				end
			end
		end
		if copied == 1 then
			table.insert(out, r)
		elseif copied <= #r.x then
			local rest = table.clone(r)
			rest.x = string.sub(r.x, copied)
			table.insert(out, rest)
		end
	end
	return out
end

local function chipped(list: { MarkdownRun }, style: { [string]: any }?, ctx: Ctx?, veil_id: string?): Node
	local asked = if ctx then ctx.link_chip else nil
	if not asked then
		return runs_now(list, style, ctx, veil_id)
	end
	local targets: { string } = {}
	for _, r in list do
		if r.a and r.a ~= PENDING_LINK and not opens(r.a) and not string.match(r.a, "^zeron%-") then
			table.insert(targets, r.a)
		end
	end
	if #targets == 0 then
		return runs_now(list, style, ctx, veil_id)
	end
	return ui.presence(function(): string
		local says: { string } = {}
		for _, target in targets do
			local chip = asked(target)
			table.insert(says, if chip == nil then "-" elseif chip.skill then `s:{chip.skill}` else "f")
		end
		return table.concat(says, "|")
	end, function(): Node
		return runs_now(list, style, ctx, veil_id)
	end)
end

-- A whole path written in a reply's words, to a file there: a link, as a web address is.
local function linked_runs(list: { MarkdownRun }, style: { [string]: any }?, ctx: Ctx?, veil_id: string?): Node
	local files = if ctx and ctx.file_link then ctx.file_cards else nil
	local paths = if ctx and ctx.file_link and files then bare_paths(list, ctx.file_link) else {}
	if not files or #paths == 0 then
		return chipped(list, style, ctx, veil_id)
	end
	local function found(): { [string]: boolean }
		local out: { [string]: boolean } = {}
		for _, path in paths do
			if files.find(path) then
				out[path] = true
			end
		end
		return out
	end
	return ui.presence(function(): string
		local now = found()
		local says: { string } = {}
		for _, path in paths do
			table.insert(says, if now[path] then "y" else "-")
		end
		return table.concat(says)
	end, function(): Node
		return chipped(path_linked(list, found()), style, ctx, veil_id)
	end)
end

local function runs(list: { MarkdownRun }, style: { [string]: any }?, ctx: Ctx?, veil_id: string?): Node
	local mentions = if ctx and not (style and style.heading) then ctx.mentions else nil
	if not (ctx and mentions and Mentions.may_name(list, mentions)) then
		return linked_runs(list, style, ctx, veil_id)
	end
	local live = ctx.live
	return ui.presence(function(): string
		return Mentions.key(list, mentions, live)
	end, function(): Node
		return linked_runs(Mentions.runs(list, mentions, live), style, ctx, veil_id)
	end)
end

local function cell_text(cell: { MarkdownRun }): string
	local flat: { string } = {}
	for _, run in cell do
		table.insert(flat, run.x)
	end
	return table.concat(flat)
end

local function is_number(text: string): boolean
	local body = string.match(text, "^%s*[~≈<>+%-−$€£]*([%d.,]*%d[%d.,]*)%s*[%a%%/°]*%s*$")
	if not body then
		return false
	end
	local unit = string.match(text, "([%a%%/°]*)%s*$") :: string
	return #unit <= 4
end

local TABLE_WIDTHS_MAX = 256
local table_widths: { [string]: number } = {}
local table_widths_n = 0

local TableBlock = ui.component(function(props: { b: any, ctx: Ctx?, veil_id: string? }): Node
	local b, ctx, veil_id = props.b, props.ctx, props.veil_id
	local count = #b.head
	local tracks: { string } = {}
	local aligns: { string } = {}
	local any_long = false
	local long: { boolean } = {}
	local heads: { string } = {}
	for c, head in b.head do
		local htext = cell_text(head)
		heads[c] = htext
		local longest = #htext
		local numbers, filled = true, 0
		for _, row in b.rows do
			local text = cell_text(row[c] or {})
			longest = math.max(longest, #text)
			if text ~= "" then
				filled += 1
				numbers = numbers and is_number(text)
			end
		end
		local said = if b.align then b.align[c] else nil
		aligns[c] = if said and said ~= "" then said elseif numbers and filled > 0 then "end" else "start"
		if longest <= TABLE_SHORT or (numbers and filled > 0) then
			tracks[c] = "max-content"
		else
			tracks[c] = `minmax(min-content, {math.clamp(longest, TABLE_SHORT, TABLE_SHARE)}fr)`
			long[c] = true
			any_long = true
		end
	end
	local key = table.concat(heads, "\31")
	if not any_long then
		tracks[count] = "minmax(max-content, 1fr)"
	end
	local function cell(content: { MarkdownRun }, c: number, head: boolean, last_row: boolean, cell_id: string?): Node
		local text: { [string]: any } = {
			class = "md-text",
			wrap = long[c] == true,
			text_size = "$zeron.prose.small.size",
			line_height = "$zeron.prose.small.line",
		}
		if head then
			text.weight = "$font.weight.medium"
			text.color = "$text.secondary"
		end
		return ui.column {
			class = "md-cell",
			min_w = if head and long[c] then ui.raw(TABLE_FLOOR, "a long column's least width") else nil,
			items = aligns[c],
			pl = if c == 1 then "$space.4" else "$space.3",
			pr = if c == count then "$space.4" else "$space.3",
			py = "$space.2",
			border_sides = { 0, 0, if last_row then 0 else 1, 0 },
			border_color = if head then "$zeron.divider.line" else "$zeron.divider.subtle",
			runs(content, text, ctx, cell_id),
		}
	end
	local cells: { Node } = {}
	for c, head in b.head do
		table.insert(cells, cell(head, c, true, #b.rows == 0, if veil_id then `{veil_id}.h{c}` else nil))
	end
	for r, row in b.rows do
		for c = 1, count do
			table.insert(cells, cell(row[c] or {}, c, false, r == #b.rows, if veil_id then `{veil_id}.r{r}.{c}` else nil))
		end
	end
	local box, content = ui.ref(), ui.ref()
	local offset = ui.use_state(0)
	local over = ui.use_state(false)
	return ui.column {
		relative = true,
		w_full = true,
		on_hover = function(inside: boolean)
			over:set(inside)
		end,
		ui.scroll_x {
			class = "md-table",
			ref = box,
			offset = offset,
			w_full = true,
			wheel_across = true,
			rounded = "$radius.xl",
			border = 1,
			border_color = "$border",
			fade_x = function(): { number }
				local at = offset:get()
				local more = (content.width or 0) - math.max(0, (box.width or 0) - 2) - at
				return { math.clamp(at, 0, 24), math.clamp(more, 0, 40) }
			end,
			ui.div {
				ref = content,
				grid = true,
				cols = function(): string
					local width = box.width
					if width and width > 2 then
						if table_widths[key] ~= width then
							if table_widths[key] == nil then
								if table_widths_n >= TABLE_WIDTHS_MAX then
									table_widths, table_widths_n = {}, 0
								end
								table_widths_n += 1
							end
							table_widths[key] = width
						end
					else
						width = table_widths[key]
					end
					return if width and width > 2 then `minmax(min-content, {width - 2})` else "max-content"
				end,
				ui.div {
					class = "md-table-grid",
					grid = true,
					justify = "stretch",
					cols = table.concat(tracks, " "),
					cells,
				},
			},
		},
		Rail {
			horizontal = true,
			offset = offset,
			extent = function(): number
				return content.width or 0
			end,
			view = function(): number
				return math.max(0, (box.width or 0) - 2)
			end,
			hint = function(): boolean
				return over:get()
			end,
		},
	}
end)

local fit = ui.persist("markdown_code_fit", false)

type CodeFind = { q: string, from: number, cur: number }
-- (`veil`, `fading`: what of it is still fading in, as it's written.)
type CodeVeil = { fading: { VeilChunk } }
local function code_text(text: string, lang: string, wrap: boolean?, find: CodeFind?, veil: CodeVeil?): Node
	local props: { [any]: any } = {
		wrap = wrap,
		font = "$font.mono",
		text_size = "$zeron.prose.code.size",
		line_height = "$zeron.prose.code.line",
		color = "$text.primary",
		literal = true,
		pl = "$space.4",
		pr = "$space.5",
		pb = "$space.3",
	}
	local marks = if find then MarkdownFind.occurrences(text, find.q) else {}
	local base = if find then find.from else 0
	local cur = if find then find.cur else 0
	local fading = if veil then veil.fading else {}
	if Syntax.highlighter(lang) == nil and #marks == 0 and #fading == 0 then
		props[1] = text
		return ui.text(props)
	end
	local pos = 0
	local function cut(t: string, color: any, fade: any)
		local from, to = pos + 1, pos + #t
		pos = to
		local cur_b = 0
		for i, m in marks do
			local s, e = math.max(m[1], from), math.min(m[2], to)
			if s <= e then
				local lo = math.max(utf8_floor(t, s - from), cur_b)
				local hi = utf8_ceil(t, e - from + 1)
				if lo > cur_b then
					table.insert(props, ui.span { string.sub(t, cur_b + 1, lo), color = color, literal = true, fade_in = fade })
					cur_b = lo
				end
				if hi > cur_b then
					table.insert(props, ui.span {
						string.sub(t, cur_b + 1, hi),
						color = color,
						literal = true,
						fade_in = fade,
						bg = if base + i == cur then "$zeron.editor.match_current" else "$zeron.editor.match",
					})
					cur_b = hi
				end
			end
		end
		if cur_b < #t then
			table.insert(props, ui.span { string.sub(t, cur_b + 1), color = color, literal = true, fade_in = fade })
		end
	end
	local function piece(t: string, color: string?)
		if #fading == 0 then
			cut(t, color)
			return
		end
		local from, to = pos + 1, pos + #t
		local cur_b = 0
		veil_pieces(fading, from, to, function(_s: number, e: number, c: VeilChunk?)
			local hi = if e >= to then #t else utf8_floor(t, e - from + 1)
			if hi <= cur_b then
				return
			end
			cut(string.sub(t, cur_b + 1, hi), color, if c then veil_fade(c) else nil)
			cur_b = hi
		end)
		if cur_b < #t then
			cut(string.sub(t, cur_b + 1), color)
		end
	end
	if Syntax.highlighter(lang) == nil then
		piece(text)
		return ui.rich(props)
	end
	for i, line in Syntax.lines(text, lang) do
		if i > 1 then
			piece("\n")
		end
		for _, run in line do
			piece(run.text, run.color)
		end
	end
	return ui.rich(props)
end

local function code_shown(text: string): string
	local shown = string.gsub(string.gsub(text, "\n$", ""), "\t", "    ")
	return shown
end

-- The fences a terminal runs: a shell's, or a session's.
local RUNS: { [string]: boolean } = {
	bash = true, sh = true, zsh = true, shell = true, console = true,
	fish = true, powershell = true, pwsh = true, ps1 = true,
}

-- A shell block as a terminal is to get it, nil for one it doesn't run: its
-- source without the trailing newline; a `console` block's commands only,
-- the lines after a prompt (`$ `, `% `, `❯ `) and their `> ` continuations,
-- its output left out. (The one Enter after it is the runner's.)
local function run_text(lang: string?, text: string): string?
	local kind = string.lower(lang or "")
	if not RUNS[kind] then
		return nil
	end
	local out = string.gsub(text, "\n+$", "")
	if kind ~= "console" then
		return out
	end
	local lines: { string } = {}
	local in_command = false
	for line in string.gmatch(out .. "\n", "([^\n]*)\n") do
		local command = string.match(line, "^%$ (.*)$") or string.match(line, "^%% (.*)$") or string.match(line, "^❯ (.*)$")
		local continued = if in_command then string.match(line, "^> (.*)$") else nil
		if command or continued then
			table.insert(lines, command or continued)
		end
		in_command = command ~= nil or continued ~= nil
	end
	return if #lines > 0 then table.concat(lines, "\n") else nil
end

-- Wrapping moves every line under the first it wraps. Pressed from the held
-- buttons, the line at the top of the view is put back where it was, whatever
-- the blocks over it did.
local function keep_line(window: Window, code: Ref, text: string, wraps: boolean)
	local el, view = code:peek(), window.view:peek()
	if not el or not view or el.y == nil or view.y == nil or (window.at_end and window.at_end:peek()) then
		return
	end
	local into = (view.y :: number) + CodeStrip.HOLD - (el.y :: number)
	if into <= 0 then
		return
	end
	local function points(name: string): number
		return ui.theme.get(name) :: number
	end
	local tall = points("zeron.prose.code.line")
	local ends: { number } = {}
	for at in string.gmatch(text, "()\n") do
		table.insert(ends, at :: any)
	end
	local style: any = {
		font = look.code_family(),
		size = points("zeron.prose.code.size"),
		line_height = tall,
		max_w = (el.width :: number) - points("space.4") - points("space.5"),
	}
	local function top_of(line: number, wrapped: boolean): number
		if not wrapped or line == 0 then
			return line * tall
		end
		return ui.measure_text(string.sub(text, 1, ends[line] - 1), style).h
	end
	local line, past = 0, #ends + 1
	while past - line > 1 do
		local mid = (line + past) // 2
		if top_of(mid, not wraps) <= into then
			line = mid
		else
			past = mid
		end
	end
	local was = top_of(line, not wraps)
	local at = (el.y :: number) + was + (into - was) // tall * tall
	local top = top_of(line, wraps)
	local function settle()
		local now = code:peek()
		if now and now.y ~= nil then
			window.offset:set(math.max(0, window.offset:peek() + (now.y :: number) + top - at))
		end
	end
	ui.after(0, settle)
	ui.after(16, settle)
end

-- The code block's controls: concentric with it, its corner less its edge and their inset.
local CONTROL_CORNER = look.corner(function(): any
	return ui.raw(control.nest("$radius.xl", 1, 5), "concentric with the code block")
end)

-- A code block: a strip with its language, Run (a shell's, in the chat's
-- terminal) and Copy over its lines, one quiet panel.
-- (`class` and `provide`: what plugins place it by, and read where they
-- do; `block` gives them.)
local CodeBlock = ui.component(function(props: { lang: string, text: string, class: string?, provide: { [string]: any }?, find: CodeFind?, veil: CodeVeil?, render: (() -> Node)?, run: RunCode?, live: (() -> boolean)?, window: Window? }): Node
	local python = if props.run and PythonRun.runs(props.lang) then props.run.python else nil
	local copied = ui.use_state(false)
	local rendered = ui.use_state(props.render ~= nil)
	-- (A find shows the source, where its matches are highlighted.)
	local function as_rendered(): boolean
		return rendered:get() and props.find == nil
	end
	local stop: (() -> ())? = nil
	local text = code_shown(props.text)
	local function copy()
		ui.clipboard.write((string.gsub(props.text, "\n$", "")))
		copied:set(true)
		if stop then
			stop()
		end
		stop = ui.after(1400, function()
			copied:set(false)
		end)
	end
	local code = ui.ref()
	return ui.column {
		class = props.class,
		provide = props.provide,
		w_full = true,
		min_w = 0,
		rounded = "$radius.xl",
		bg = "$zeron.prose.code.bg",
		border = 1,
		border_color = "$zeron.prose.code.edge",
		overflow = "hidden",
		relative = true,
		CodeStrip.Language(if Syntax.highlighter(props.lang) then Syntax.name(props.lang) elseif props.lang == "" then "text" else props.lang),
		CodeStrip.Buttons {
			if props.render
				then ToggleButton {
					on = rendered,
					label = locale.t("ds.markdown.render_markdown") :: any,
					icon = "eye",
					size = "sm",
					tooltip = locale.s("ds.markdown.render_markdown"),
					rounded = CONTROL_CORNER,
				}
				else nil,
			ui.show(function(): boolean
				return not as_rendered()
			end, ToggleButton {
				on = fit,
				label = locale.t("ds.markdown.fit_content") :: any,
				icon = "wrap-text",
				size = "sm",
				tooltip = locale.s("ds.markdown.fit_content"),
				rounded = CONTROL_CORNER,
				on_change = function(on: boolean)
					if props.window then
						keep_line(props.window, code, text, on)
					end
				end,
			}),
			if python
				then PythonRun.Controls(python, props.text, props.live)
				elseif props.run and run_text(props.lang, props.text) ~= nil
				then ui.show(props.run.can, ui.button {
					id = "md-code-run",
					label = locale.t("ds.markdown.run_code"),
					tooltip = locale.s("ds.markdown.run_code"),
					h = 24,
					px = "$space.2",
					gap = "$space.1",
					items = "center",
					rounded = CONTROL_CORNER,
					bg = "#00000000",
					color = "$text.tertiary",
					text_size = "$font.size.xs",
					hover = { bg = "$hover", color = "$text.primary" },
					active = { bg = "$pressed" },
					focus = { border = 0 },
					on_click = function()
						local run = props.run :: RunCode
						run.run(run_text(props.lang, props.text) :: string)
					end,
					Icon { name = "terminal", size = 12 },
					ui.text(function()
						return locale.s("ds.markdown.run")
					end),
				})
				else nil,
			ui.button {
				label = locale.t("ds.markdown.copy_code"),
				h = 24,
				px = "$space.2",
				gap = "$space.1",
				items = "center",
				rounded = CONTROL_CORNER,
				bg = "#00000000",
				color = "$text.tertiary",
				text_size = "$font.size.xs",
				hover = { bg = "$hover", color = "$text.primary" },
				active = { bg = "$pressed" },
				focus = { border = 0 },
				on_click = copy,
				Icon {
					name = function()
						return if copied:get() then "check" else "copy"
					end,
					size = 12,
				},
				ui.text(function()
					return if copied:get() then locale.s("ds.markdown.copied") else locale.s("common.copy")
				end),
			},
		},
		ui.presence(function(): string
			return if as_rendered() then "rendered" elseif fit:get() then "fit" else "code"
		end, function(shown: string): Node
			if shown == "rendered" and props.render then
				return ui.column { w_full = true, min_w = 0, px = "$space.4", pt = "$space.1", pb = "$space.4", props.render() }
			elseif shown == "fit" then
				return ui.column { w_full = true, min_w = 0, code_text(text, props.lang, true, props.find, props.veil) }
			end
			return ui.scroll_x {
				w_full = true,
				fade_x = { 16, 32 },
				fade_overflow = true,
				code_text(text, props.lang, nil, props.find, props.veil),
			}
		end, { ref = code, w_full = true, min_w = 0 }),
		if python then PythonRun.Output(python, props.text) else nil,
	}
end)

local Picture = ui.component(function(props: { src: string, name: string, w: number?, h: number? }): Node
	local ok, iw, ih = pcall(ui.image_size, props.src)
	local header = ok and type(iw) == "number" and type(ih) == "number" and iw > 0 and ih > 0
	local natural = ui.use_state(if header then { w = iw :: number, h = ih :: number } else { w = 0, h = 0 })
	local function known(): boolean
		local n = natural:get()
		return n.w > 0 and n.h > 0
	end
	return ui.div {
		w_full = true,
		relative = true,
		overflow = "hidden",
		ui.show(
			function(): boolean
				return not known()
			end,
			ui.image {
				src = props.src,
				aria_hidden = true,
				absolute = true,
				left = 0,
				top = 0,
				w = 1,
				h = 1,
				opacity = 0,
				pointer_events = "none",
				on_load = function(size: { w: number, h: number })
					if size.w > 0 and size.h > 0 then
						natural:set({ w = size.w, h = size.h })
					end
				end,
			}
		),
		ui.show(
			known,
			ui.div {
				w_full = true,
				max_w = function(): number
					local n = natural:get()
					if props.w then
						return props.w
					elseif props.h and n.h > 0 then
						return props.h * n.w / n.h
					end
					return n.w
				end,
				aspect = function(): number
					local n = natural:get()
					return if n.h > 0 then n.w / n.h else 1
				end,
				cursor = "zoom_in",
				role = "button",
				label = locale.t("ds.markdown.view_named", { name = props.name }),
				focusable = true,
				on_click = function()
					local n = natural:peek()
					Lightbox.open({ { src = props.src, name = props.name, w = n.w, h = n.h } }, 1, `markdown:{props.src}`)
				end,
				on_key = function(e: KeyEvent): boolean?
					if (e.key == "Enter" or e.key == " " or e.key == "Space") and not (e.cmd or e.ctrl or e.alt) then
						local n = natural:peek()
						Lightbox.open({ { src = props.src, name = props.name, w = n.w, h = n.h } }, 1, `markdown:{props.src}`)
						return true
					end
					return nil
				end,
				ui.image { src = props.src, aria_hidden = true, w_full = true, h_full = true, fit = "contain" },
			}
		),
	}
end)

local blocks: (list: { MarkdownBlock }, ink: string?, ctx: Ctx?, prefix: string?, top: boolean?) -> { Node }

local function marker(ordered: boolean, n: number, ctx: Ctx?): Node
	local size, line = size_of(ctx)
	if ordered then
		return ui.text {
			`{n}.`,
			aria_hidden = true,
			w = 24,
			shrink = 0,
			tabular = true,
			text_size = size,
			line_height = line,
			color = "$zeron.prose.marker",
		}
	end
	return ui.row {
		aria_hidden = true,
		w = 24,
		h = line,
		shrink = 0,
		items = "center",
		pl = "$space.1",
		ui.div { w = 5, h = 5, rounded = "$radius.full", bg = "$zeron.prose.marker" },
	}
end

local function pending_height(b: any): number
	local lines = math.max(1, b.lines or 1)
	local hint = b.hint
	if hint == "code" then
		return math.max(1, lines - 2) * 19 + 56
	elseif hint == "h" then
		return 34
	elseif hint == "hr" then
		return 24
	elseif hint == "table" then
		return math.max(1, lines - 1) * 36
	elseif hint == "p" then
		local bytes = math.max(1, (b.to or 0) - (b.from or 0) + 1)
		return math.max(lines, math.ceil(bytes / 85)) * 22
	end
	return lines * 22
end

local CARDS_MOST = 12
local MAX_NESTED_MARKDOWN = 4
local function file_refs(list: { MarkdownRun }, out: { FileCard.Item }, seen: { [string]: boolean }): boolean
	local function add(target: string, words: string): boolean
		if not seen[target] then
			seen[target] = true
			table.insert(out, { target = target, words = words })
		end
		return #out <= CARDS_MOST
	end
	local prev: string? = nil
	for _, r in list do
		if r.img or (r :: any).attached then
			return false
		end
		if r.a then
			if opens(r.a) or (string.match(r.a, "^zeron%-") and not string.match(r.a, "^zeron%-file:")) then
				return false
			end
			if r.a ~= prev and not add(r.a, r.x) then
				return false
			end
		else
			for line in string.gmatch(r.x, "[^\n]+") do
				local whole = string.match(line, "^%s*(/.-)%s*$") or string.match(line, "^%s*(%a:[\\/].-)%s*$")
				if whole and string.find(whole, "%s") and not string.find(whole, "%s/") and not string.find(whole, "%s%a:[\\/]") and string.match(whole, "%.%w+$") then
					if not add(whole, whole) then
						return false
					end
				else
					for word in string.gmatch(line, "%S+") do
						if not string.find(word, "[./]") or not add(word, word) then
							return false
						end
					end
				end
			end
		end
		prev = r.a
	end
	return true
end

local function file_runs(b: MarkdownBlock): { { b: MarkdownBlock, cards: boolean } }?
	if b.t ~= "ul" and b.t ~= "ol" then
		return nil
	end
	local pure: { boolean } = {}
	for i, item in b.items do
		local only = item[1]
		pure[i] = #item == 1 and only.t == "p" and file_refs(only.s, {}, {})
	end
	local carded: { boolean } = {}
	local any = false
	local i = 1
	while i <= #b.items do
		local j = i
		while j < #b.items and pure[j + 1] == pure[i] do
			j += 1
		end
		for k = i, j do
			carded[k] = pure[i] and j > i
		end
		any = any or carded[i]
		i = j + 1
	end
	if not any then
		return nil
	end
	local out: { { b: MarkdownBlock, cards: boolean } } = {}
	i = 1
	while i <= #b.items do
		local j = i
		while j < #b.items and carded[j + 1] == carded[i] do
			j += 1
		end
		local part = table.clone(b)
		part.items = table.move(b.items, i, j, 1, {})
		if b.t == "ol" then
			part.start = b.start + i - 1
		end
		table.insert(out, { b = part, cards = carded[i] })
		i = j + 1
	end
	return out
end

local function cards_of(b: MarkdownBlock): { FileCard.Item }?
	local out: { FileCard.Item } = {}
	local seen: { [string]: boolean } = {}
	local ok = true
	if b.t == "p" then
		ok = file_refs(b.s, out, seen)
	elseif b.t == "ul" or b.t == "ol" then
		for _, item in b.items do
			local only = item[1]
			if #item ~= 1 or only.t ~= "p" or not file_refs(only.s, out, seen) then
				ok = false
				break
			end
		end
	end
	return if ok and #out > 0 then out else nil
end

type FileChain = { first: number, cards: { { FileCard.Item } }, sig: string }
local runs_rev = ui.state("markdown_file_runs", 0)

local function link_runs(list: { MarkdownBlock }, ctx: Ctx)
	local chains = ctx.chains
	if not chains then
		return
	end
	local fresh: { [number]: FileChain } = {}
	local i = 1
	while i <= #list do
		local j = i
		if cards_of(list[i]) then
			while j < #list and cards_of(list[j + 1]) do
				j += 1
			end
			if j > i then
				local chain: FileChain = { first = i, cards = {}, sig = "" }
				local sigs: { string } = {}
				for k = i, j do
					local cards = cards_of(list[k]) :: { FileCard.Item }
					table.insert(chain.cards, cards)
					for _, it in cards do
						table.insert(sigs, it.target)
					end
					table.insert(sigs, "")
				end
				chain.sig = table.concat(sigs, "\0")
				for k = i, j do
					fresh[k] = chain
				end
			end
		end
		i = j + 1
	end
	local changed = false
	for k, was in chains do
		local now = fresh[k]
		if not (now and now.first == was.first and now.sig == was.sig) then
			changed = true
		end
	end
	for k in fresh do
		if not chains[k] then
			changed = true
		end
	end
	if changed then
		table.clear(chains)
		for k, chain in fresh do
			chains[k] = chain
		end
		runs_rev:set(runs_rev:peek() + 1)
	end
end

local function cards_sig(ctx: Ctx, cards: { FileCard.Item }): string
	local targets: { string } = {}
	for _, it in cards do
		table.insert(targets, it.target)
	end
	return `{ctx.group or ""}\0{table.concat(targets, "\0")}`
end

local function cards_alone(cards: { FileCard.Item }, ctx: Ctx): boolean
	if FileCard.shown[cards_sig(ctx, cards)] then
		return true
	elseif ctx.live ~= nil and ctx.live() then
		return false
	end
	local files = ctx.file_cards :: FileCard.Files
	local all = true
	for _, it in cards do
		if not files.find(it.target) then
			all = false
		end
	end
	return all
end

local function cards_state(n: number?, cards: { FileCard.Item }, ctx: Ctx): (string, { FileCard.Item })
	runs_rev:get()
	if not cards_alone(cards, ctx) then
		return "words", cards
	end
	local chain = if n and ctx.chains then ctx.chains[n] else nil
	if not (chain and n) then
		return "cards", cards
	end
	local at = n - chain.first + 1
	local from = at
	while from > 1 and cards_alone(chain.cards[from - 1], ctx) do
		from -= 1
	end
	local head, count, k = from, 0, from
	while k <= #chain.cards do
		if k > at and not cards_alone(chain.cards[k], ctx) then
			break
		end
		local more = #chain.cards[k]
		if k > head and count + more > CARDS_MOST then
			if k > at then
				break
			end
			head, count = k, 0
		end
		count += more
		k += 1
	end
	local last = k - 1
	if head == last then
		return "cards", cards
	elseif head ~= at then
		return "in_run", cards
	end
	local all: { FileCard.Item } = {}
	local seen: { [string]: boolean } = {}
	for at_k = head, last do
		for _, it in chain.cards[at_k] do
			if not seen[it.target] then
				seen[it.target] = true
				table.insert(all, it)
			end
		end
	end
	return `run:{last - head}`, all
end

local function in_run(b: MarkdownBlock, n: number?, ctx: Ctx?): (() -> boolean)?
	local cards = if ctx and ctx.file_cards and n then cards_of(b) else nil
	if not (cards and ctx) then
		return nil
	end
	return function(): boolean
		return (cards_state(n, cards, ctx)) == "in_run"
	end
end

local function no_cards(ctx: Ctx?): Ctx?
	if not (ctx and ctx.file_cards) then
		return ctx
	end
	local plain = table.clone(ctx)
	plain.files_known = ctx.file_cards
	plain.file_cards = nil
	return plain
end

-- "The mockup is in three files: /a.html /b.css /c.png": the words up to the colon, and the whole paths after it.
local function led_files(b: MarkdownBlock): (MarkdownBlock?, MarkdownBlock?)
	if b.t ~= "p" then
		return nil, nil
	end
	for i, r in b.s do
		if not r.a and not r.c and not r.img and type(r.x) == "string" then
			local at = 1
			while true do
				local p = string.find(r.x, ":", at, true)
				if not p then
					break
				end
				at = p + 1
				if p == #r.x or string.find(string.sub(r.x, p + 1, p + 1), "%s") then
					local lead = table.move(b.s, 1, i - 1, 1, {})
					local said = table.clone(r)
					said.x = string.sub(r.x, 1, p)
					table.insert(lead, said)
					local tail: { MarkdownRun } = {}
					local after = string.sub(r.x, p + 1)
					if string.find(after, "%S") then
						local rest = table.clone(r)
						rest.x = after
						table.insert(tail, rest)
					end
					table.move(b.s, i + 1, #b.s, #tail + 1, tail)
					local cards: { FileCard.Item } = {}
					local whole = #tail > 0 and file_refs(tail, cards, {}) and #cards > 0
					for _, it in cards do
						if not string.match(it.target, "^~?/") then
							whole = false
						end
					end
					local words = false
					for _, l in lead do
						if string.find(l.x, "%S") and l.x ~= ":" then
							words = true
						end
					end
					if whole and words then
						local head, list = table.clone(b), table.clone(b)
						head.s, list.s = lead, tail
						return head, list
					end
				end
			end
		end
	end
	return nil, nil
end

-- One block, by its kind; `ink`, its text's colour where not the primary (a
-- quote's). `veil_id`: stable path for the streaming veil.
local function block(b: MarkdownBlock, ink: string?, ctx: Ctx?, veil_id: string?, n: number?): Node
	local lead, listed
	if ctx and ctx.file_cards then
		lead, listed = led_files(b)
	end
	if lead and listed and ctx then
		local items = cards_of(listed) :: { FileCard.Item }
		return ui.presence(function(): string
			return if (cards_state(nil, items, ctx)) == "words" then "words" else "split"
		end, function(k: string): Node
			if k == "words" then
				return block(b, ink, no_cards(ctx), veil_id)
			end
			return ui.column {
				w_full = true,
				min_w = 0,
				gap = if ctx.small then "$space.3" else "$space.4",
				block(lead, ink, ctx, veil_id),
				block(listed, ink, ctx),
			}
		end, { w_full = true, min_w = 0 })
	end
	local cards = if ctx and ctx.file_cards then cards_of(b) else nil
	local parts = if ctx and ctx.file_cards and not cards then file_runs(b) else nil
	if parts and ctx then
		local held: { { FileCard.Item } } = {}
		for _, p in parts do
			local c = if p.cards then cards_of(p.b) else nil
			if c then
				table.insert(held, c)
			end
		end
		return ui.presence(function(): string
			for _, c in held do
				if (cards_state(nil, c, ctx)) == "words" then
					return "words"
				end
			end
			return "split"
		end, function(k: string): Node
			if k == "words" then
				return block(b, ink, no_cards(ctx), veil_id)
			end
			local nodes: { Node } = {}
			for i, p in parts do
				table.insert(nodes, block(p.b, ink, if p.cards then ctx else no_cards(ctx), if veil_id then `{veil_id}.p{i}` else nil))
			end
			return ui.column { w_full = true, min_w = 0, gap = if ctx.small then "$space.3" else "$space.4", nodes }
		end, { w_full = true, min_w = 0 })
	end
	if cards and ctx and ctx.file_cards then
		local files, plain = ctx.file_cards, no_cards(ctx)
		return ui.presence(function(): string
			return (cards_state(n, cards, ctx))
		end, function(k: string): Node
			if k == "words" then
				return block(b, ink, plain, veil_id)
			end
			local _, items = cards_state(n, cards, ctx)
			FileCard.remember(cards_sig(ctx, cards))
			local f = ctx.find
			if f then
				local paragraphs = if b.t == "p" then { b.s } else {}
				if b.t == "ul" or b.t == "ol" then
					for _, item in b.items do
						table.insert(paragraphs, (item[1] :: any).s)
					end
				end
				for _, s in paragraphs do
					f.n += #MarkdownFind.occurrences(MarkdownFind.words(s), f.q)
				end
			end
			if k == "in_run" then
				return ui.div {}
			end
			return FileCard.Row { files = files, items = items, open = ctx.open, pictures = ctx.pictures, menu = ctx.link_menu, group = ctx.group, hold = ctx.hold }
		end, { w_full = true, min_w = 0, hidden = in_run(b, n, ctx) })
	end
	if (b :: any).t == "pending" then
		return ui.div { w_full = true, h = pending_height(b) }
	end
	if b.t == "p" and n and ctx and ctx.mentions and Mentions.may_be_card(b.s, ctx.mentions) then
		local mine, mentions = ctx, ctx.mentions
		return ui.presence(function(): string
			return Mentions.card_target(b.s, mentions, mine.live) or ""
		end, function(target: string): Node
			if target == "" then
				return block(b, ink, mine, veil_id)
			end
			local f = mine.find
			if f then
				f.n += #MarkdownFind.occurrences(MarkdownFind.words(b.s), f.q)
			end
			return Mentions.Card { target = target, mentions = mentions }
		end, { w_full = true, min_w = 0 })
	end
	if b.t == "p" then
		local style = if ink then { color = ink } else nil
		local pictures = if ctx then ctx.pictures else nil
		if pictures then
			local pieces: { Node } = {}
			local words: { MarkdownRun } = {}
			local shown: { any } = {}
			local part = 0
			local function part_id(): string?
				if not veil_id then
					return nil
				end
				part += 1
				return if part == 1 then veil_id else `{veil_id}.p{part}`
			end
			local function worded(): boolean
				for _, w in words do
					if w.img or string.find(w.x, "%S") then
						return true
					end
				end
				return false
			end
			local function show()
				if #shown == 1 then
					table.insert(pieces, block(shown[1], ink, ctx, nil))
				elseif #shown > 1 then
					table.insert(pieces, block({ t = "pics", list = shown } :: any, ink, ctx, nil))
				end
				shown = {}
			end
			for _, r in b.s do
				if r.img and pictures.resolve(r.img) ~= nil then
					if worded() then
						show()
						table.insert(pieces, runs(words, style, ctx, part_id()))
					end
					words = {}
					table.insert(shown, { t = "img", src = r.img, alt = r.x })
				else
					table.insert(words, r)
				end
			end
			if #pieces > 0 or #shown > 0 then
				show()
				if worded() then
					table.insert(pieces, runs(words, style, ctx, part_id()))
				end
				return ui.column {
					w_full = true,
					min_w = 0,
					gap = if ctx and ctx.small then "$space.3" else "$space.4",
					pieces,
				}
			end
		end
		local file, linked = sole_file(b.s, ctx)
		if file then
			local path: string = file
			local function row(): Node
				local name = string.match(string.gsub(path, "[:#].*$", ""), "([^/]+)$") or path
				return ui.row {
					class = "md-file-row",
					w_full = true,
					min_w = 0,
					gap = ui.raw(4, "gpui's sole file row"),
					items = "center",
					ui.row {
						w = 20,
						h = 20,
						shrink = 0,
						items = "center",
						justify = "center",
						rounded = "$zeron.corner.4",
						bg = "$hover",
						aria_hidden = true,
						FileIcon { name = name, size = 14 },
					},
					ui.div { grow = 1, min_w = 0, runs(b.s, style, ctx, veil_id) },
				}
			end
			local files = if ctx and not linked then ctx.file_cards or ctx.files_known else nil
			if files then
				return ui.presence(function(): string
					return if files.find(path) then "file" else "words"
				end, function(k: string): Node
					return if k == "file" then row() else runs(b.s, style, ctx, veil_id)
				end, { w_full = true, min_w = 0 })
			end
			return row()
		end
		return runs(b.s, style, ctx, veil_id)
	elseif b.t == "h" then
		local level = math.min(b.l, 3)
		local key = `zeron.prose.h{level}`
		local small = ctx ~= nil and ctx.small == true
		return runs(b.s, {
			heading = b.l,
			weight = "$font.weight.semibold",
			text_size = if small then SMALL_SIZE else `${key}.size`,
			line_height = if small then SMALL_LINE else `${key}.line`,
			letter_spacing = if level == 1 then -0.3 else nil,
			color = ink,
			pt = if level < 3 then "$space.3" else "$space.1",
			mb = ui.raw(-6, "a heading sits closer to what it heads"),
			class = "md-heading",
		}, ctx, veil_id)
	elseif b.t == "code" and b.lang == "math" then
		return ui.div {
			provide = { tex = token.block(b.text) },
			w_full = true,
			min_w = 0,
			Math.Display(b.text, function(): Node
				return CodeBlock { lang = b.lang, text = b.text, class = "md-math" }
			end),
		}
	elseif b.t == "code" and n and ctx and ctx.visuals and string.lower(b.lang or "") == "visual" then
		local at, source, text = ctx.visuals, ctx.source, b.text
		local function code(): Node
			return CodeBlock { lang = b.lang, text = text, class = "md-code lang-visual" }
		end
		-- (Once closed it stays so: a later line of the reply may end as this fence did.)
		local closed = source == nil
		return ui.div {
			provide = { code = token.block({ lang = b.lang or "", source = text }) },
			w_full = true,
			min_w = 0,
			ui.presence(function(): string
				if not closed then
					if source and Mermaid.writing(source(), text) then
						-- (Left unclosed by a reply that has ended, it is the code it is.)
						return if at.live == nil or at.live() then "writing" else "code"
					end
					closed = true
				end
				return "closed"
			end, function(key: string): Node
				if key == "code" then
					return code()
				end
				return Visual { id = `b:{at.id}:{n}`, source = text, writing = key == "writing", code = code, on_send = at.on_send, hold = at.hold }
			end, { w_full = true, min_w = 0 }),
		}
	elseif b.t == "code" then
		local lang = string.gsub(string.lower(b.lang or ""), "[^%w_-]", "-")
		local f = if ctx then ctx.find else nil
		local find: CodeFind? = nil
		if f then
			find = { q = f.q, from = f.n, cur = f.cur }
			f.n += #MarkdownFind.occurrences(b.text, f.q)
		end
		local veil = if ctx then ctx.veil else nil
		local code_veil = if veil and veil_id then { fading = veil_chunks(veil, veil_id, code_shown(b.text), if ctx then ctx.veil_seed else nil) } else nil
		if lang == "mermaid" then
			local source = if ctx then ctx.source else nil
			local code = b.text
			return ui.div {
				provide = { code = token.block({ lang = b.lang or "", source = b.text }) },
				w_full = true,
				min_w = 0,
				Mermaid.Diagram {
					text = b.text,
					lang = b.lang,
					writing = if source
						then function(): boolean
							return Mermaid.writing(source(), code)
						end
						else nil,
					code = function(): Node
						return CodeBlock { lang = b.lang, text = b.text, find = find, veil = code_veil, class = `md-code lang-{lang}` }
					end,
				},
			}
		end
		return ui.div {
			provide = { code = token.block({ lang = b.lang or "", source = b.text }) },
			w_full = true,
			min_w = 0,
			CodeBlock {
				lang = b.lang,
				text = b.text,
				find = find,
				veil = code_veil,
				run = if ctx then ctx.run_code else nil,
				live = if ctx then ctx.live else nil,
				window = if ctx then ctx.window else nil,
				class = if lang ~= "" then `md-code lang-{lang}` else "md-code",
				-- (Deeper ones stay source: a tool's output can nest fences thousands deep.)
				render = if (lang == "markdown" or lang == "md") and (if ctx then ctx.depth or 0 else 0) < MAX_NESTED_MARKDOWN
					then function(): Node
						local inner: any = if ctx then table.clone(ctx) else { tasks = {} }
						inner.find, inner.veil, inner.source, inner.task, inner.tasks, inner.file_cards = nil, nil, nil, nil, {}, nil
						inner.depth = (if ctx then ctx.depth or 0 else 0) + 1
						local nodes: { [any]: any } = { w_full = true, min_w = 0, gap = if inner.small then "$space.3" else "$space.4" }
						for _, sub in parse(b.text, {}) do
							table.insert(nodes, block(sub, ink, inner))
						end
						return ui.column(nodes)
					end
					else nil,
			},
		}
	elseif b.t == "ul" or b.t == "ol" then
		local items: { Node } = {}
		local inner = no_cards(ctx)
		local ordered = b.t == "ol"
		local start = if b.t == "ol" then b.start else 1
		for i, item in b.items do
			local done = if ctx and ctx.task then task_of(item) else nil
			local k = if done ~= nil and ctx then ctx.tasks[item] else nil
			local lead = marker(ordered, start + i - 1, ctx)
			local body = item
			if done ~= nil and k and ctx and ctx.task then
				local tick, is_done = ctx.task, done
				body = without_box(item)
				lead = ui.row {
					w = 24,
					h = LINE,
					shrink = 0,
					items = "center",
					Checkbox {
						value = function(): boolean
							return is_done
						end,
						bare = true,
						name = locale.t("ds.markdown.done") :: any,
						on_change = function(on: boolean)
							tick(k, on)
						end,
					},
				}
			end
			table.insert(
				items,
				ui.row {
					role = "listitem",
					w_full = true,
					items = "start",
					lead,
					ui.column { grow = 1, min_w = 0, gap = "$space.2", blocks(body, ink, inner, if veil_id then `{veil_id}.i{i}` else nil) },
				}
			)
		end
		return ui.column { role = "list", w_full = true, gap = "$zeron.space.tight", items }
	elseif b.t == "quote" then
		return ui.row {
			class = "md-quote",
			w_full = true,
			ui.row {
				aria_hidden = true,
				w = 24,
				h = select(2, size_of(ctx)),
				shrink = 0,
				items = "center",
				color = "$text.tertiary",
				Icon { name = "quote", size = 14 },
			},
			ui.column { grow = 1, min_w = 0, gap = "$space.3", blocks(b.b, "$text.secondary", no_cards(ctx), if veil_id then `{veil_id}.q` else nil) },
		}
	elseif b.t == "hr" then
		return ui.div { w_full = true, h = 1, my = "$space.2", bg = "$zeron.divider.line" }
	elseif b.t == "table" then
		return TableBlock { b = b, ctx = ctx, veil_id = veil_id }
	elseif (b.t == "img" or b.t == "pics") and ctx and ctx.pictures then
		local pictures = ctx.pictures :: ReplyPicture.Pictures
		local group = ctx.group or "reply"
		local function set(): { ReplyPicture.Entry }
			return orders[group] or {}
		end
		local members: { any } = if b.t == "pics" then (b :: any).list else { b }
		local out: { Node } = {}
		local run: { ReplyPicture.Entry } = {}
		local function flush()
			if #run == 1 then
				table.insert(out, ReplyPicture.Single { pictures = pictures, src = run[1].src, alt = run[1].alt, group = group, set = set, open_link = ctx.open, link_menu = ctx.link_menu })
			elseif #run > 1 then
				local these = run
				table.insert(out, ReplyPicture.Run {
					pictures = pictures,
					items = function(): { ReplyPicture.Entry }
						return these
					end,
					group = group,
					set = set,
					open_link = ctx.open,
					link_menu = ctx.link_menu,
				})
			end
			run = {}
		end
		for idx, it in members do
			if pictures.resolve(it.src) ~= nil then
				enlist(group, it)
				table.insert(run, { src = it.src, alt = it.alt })
			else
				flush()
				local words = if it.alt ~= "" then it.alt else (string.match(it.src, "([^/]+)$") or it.src)
				table.insert(out, ui.div { class = "md-image", min_w = 0, runs({ { x = words, a = it.src } :: any }, nil, ctx, if veil_id then `{veil_id}.m{idx}` else nil) })
			end
		end
		flush()
		if #out == 1 then
			return out[1]
		end
		return ui.column { w_full = true, min_w = 0, gap = "$space.3", out }
	elseif b.t == "pics" then
		local out: { Node } = {}
		for _, it in (b :: any).list do
			table.insert(out, block(it, ink, ctx, nil))
		end
		return ui.column { w_full = true, min_w = 0, gap = "$space.3", out }
	elseif b.t == "img" then
		local alt = ui.text { b.alt, literal = true, italic = true, color = "$text.tertiary", text_size = SIZE, class = "md-image" }
		if not (ctx and ctx.image) then
			return alt
		end
		local resolve, wanted = ctx.image, b.src
		return ui.div {
			class = "md-image",
			min_w = 0,
			ui.presence(function(): string
			return resolve(wanted) or ""
		end, function(src: string): Node
			if src == "" then
				return alt
			end
			local name = if b.alt ~= "" then b.alt else (string.match(wanted, "([^/]+)$") or wanted)
			local w, h = nil :: number?, nil :: number?
			if ctx.image_size then
				w, h = ctx.image_size(wanted)
			end
			return Picture { src = src, name = name, w = w, h = h }
		end),
		}
	end
	return ui.div {}
end

function blocks(list: { MarkdownBlock }, ink: string?, ctx: Ctx?, prefix: string?, top: boolean?): { Node }
	local out: { Node } = {}
	local has_veil = ctx ~= nil and ctx.veil ~= nil
	for i, b in list do
		local id = if has_veil then (if prefix then `{prefix}.{i}` else tostring(i)) else nil
		table.insert(out, block(b, ink, ctx, id, if top then i else nil))
	end
	return out
end

local KEPT_MOST = 8192
local function kept<T>(key: string): { get: (string) -> T?, set: (string, T) -> () }
	local carried = ui.state(key, {} :: { [string]: T })
	local now: { [string]: T } = table.clone(carried:peek())
	local older: { [string]: T } = {}
	local count = 0
	for _ in now do
		count += 1
	end
	local function set(k: string, value: T)
		if now[k] == nil then
			if count >= KEPT_MOST then
				now, older, count = {}, now, 0
				carried:set({})
			end
			count += 1
		end
		now[k] = value
		carried:set_key(k, value)
	end
	return {
		get = function(k: string): T?
			local value = now[k]
			if value == nil then
				value = older[k]
				if value ~= nil then
					set(k, value)
				end
			end
			return value
		end,
		set = set,
	}
end
local HEIGHTS = kept("markdown_window_heights") :: { get: (string) -> number?, set: (string, number) -> () }
local NEAR = kept("markdown_window_near") :: { get: (string) -> boolean?, set: (string, boolean) -> () }
local EMPTY_BLOCKS: { MarkdownBlock } = {}
local OVERSCAN = 800
local CHUNK = 4

local function estimate(b: any): number
	local function chars(runs: any): number
		local n = 0
		for _, r in runs or {} do
			n += #(r.x or "")
		end
		return n
	end
	local t = b.t
	if t == "pending" then
		return pending_height(b)
	elseif t == "p" then
		return math.max(1, math.ceil(chars(b.s) / 85)) * 22
	elseif t == "h" then
		return 34
	elseif t == "code" then
		local lines = 1
		for _ in string.gmatch(b.text or "", "\n") do
			lines += 1
		end
		return lines * 19 + 56
	elseif t == "ul" or t == "ol" then
		local h = 0
		for _, item in b.items or {} do
			for _, inner in item do
				h += estimate(inner)
			end
		end
		return math.max(h, 22)
	elseif t == "quote" then
		local h = 0
		for _, inner in b.b or {} do
			h += estimate(inner)
		end
		return math.max(h, 22)
	elseif t == "table" then
		local h = 37
		for _, row in b.rows or {} do
			local longest = 0
			for _, cell in row do
				longest = math.max(longest, #cell_text(cell))
			end
			h += 17 + 20 * math.max(1, math.ceil(longest / 64))
		end
		return h
	elseif t == "img" then
		return 412
	elseif t == "pics" then
		return 240 * math.ceil(#((b :: any).list or {}) / 3)
	end
	return 24
end

local top_lists = 0
local free_lists: { number } = {}
local function own_list(): State<{ any }>
	local ok, made = pcall(function(): State<{ any }>
		return ui.use_state({} :: { any })
	end)
	if ok then
		return made
	end
	local id = table.remove(free_lists)
	if not id then
		top_lists += 1
		id = top_lists
	end
	local list = ui.state(`markdown_blocks_{id}`, {} :: { any })
	list:set({})
	pcall(ui.on_cleanup, function()
		list:set({})
		table.insert(free_lists, id)
	end)
	return list
end

return function(props: Props): Node
	local text = props.text
	local opts: MarkdownOptions = { key = props.key, breaks = props.breaks }
	local ctx: Ctx? = if props.image or props.open or props.link_menu or props.link_chip or props.attached or props.task or props.pictures or props.small or props.invocations or props.run_code or props.file_cards or props.mentions
		then { window = props.window, run_code = props.run_code, image = props.image, image_size = props.image_size, open = props.open, link_menu = props.link_menu, link_chip = props.link_chip, attached = props.attached, file_link = props.file_link, chat_mark = props.chat_mark, mentions = props.mentions, attachment_icon = props.attachment_icon, invocations = props.invocations, task = props.task, tasks = {}, pictures = props.pictures, group = props.group, small = props.small }
		else nil
	if ctx and (props.file_cards or props.mentions) then
		-- (A reply being written: its files stay words until it ends, so a paragraph turns to cards once.)
		local always = props.veil == true
		ctx.live = if props.window and props.window.live then props.window.live
			else function(): boolean
				return always
			end
	end
	if ctx and props.file_cards then
		ctx.file_cards = props.file_cards
		ctx.chains = {}
		local window = props.window
		local at_end = if window then window.at_end else nil
		-- A quick look opening at the transcript's end grows down from its file: off the end by a point, the list's follow lets the view be (ds/transcript's send glide steps off the same way).
		ctx.hold = if window and at_end
			then function()
				local off = window.offset:peek()
				if at_end:peek() and off >= 1 then
					window.offset:set(off - 1)
				end
			end
			else nil
	end
	-- A text that grows: what a ```mermaid fence reads to know whether
	-- it's still being written (ds/mermaid).
	if type(text) == "function" then
		ctx = ctx or { tasks = {} }
		;(ctx :: Ctx).source = text
	end
	if props.visuals then
		ctx = ctx or { tasks = {} }
		;(ctx :: Ctx).visuals = props.visuals
	end
	if props.veil and props.key and not Motion.reduced_now() then
		local v = veil_of(props.key, props.veil_seed == true)
		if v.seeding then
			ui.after(0, function()
				v.seeding = false
			end)
		end
		ctx = ctx or ({ tasks = {} } :: any)
		;(ctx :: any).veil = v
	end
	local ink = props.ink
	local column: { [any]: any } = { w_full = true, min_w = 0, gap = if props.small then "$space.3" else "$space.4" }
	local track = props.track
	local function boxed(node: Node, hide: (() -> boolean)?): Node
		if not track then
			return node
		end
		local r = ui.ref()
		ui.on_cleanup(track(r))
		return ui.div { ref = r, w_full = true, min_w = 0, hidden = hide, node }
	end
	local find = props.find
	local wash = props.wash
	-- A wash's text as a key's tail ("" for none), and back.
	local function wash_key(): string
		local t = if wash then wash() else nil
		return if t and string.find(t, "%S") then "\1" .. t else ""
	end
	local function split_wash(key: string): (string, Wash?)
		local at = string.find(key, "\1", 1, true)
		if not at then
			return key, nil
		end
		local lines: { string } = {}
		for line in string.gmatch(string.sub(key, at + 1) .. "\n", "([^\n]*)\n") do
			local t = string.match(line, "^%s*(.-)%s*$") or ""
			if t ~= "" then
				table.insert(lines, t)
			end
		end
		return string.sub(key, 1, at - 1), { lines = lines, used = {}, color = AnnotationLayer.wash_color() }
	end
	-- A top-level block, the `n`th, with a find's marks (`q`: the query, ""
	-- for none; `k`: the current match's place in it, 0 if it's elsewhere).
	-- Holding the current match, it's handed to `reveal` once laid out.
	local function marked(b: MarkdownBlock, n: number, q: string?, k: number, w: Wash?, seed: boolean?): Node
		local id = if ctx and ctx.veil then tostring(n) else nil
		local use_ctx = ctx
		if seed and ctx and ctx.veil then
			local seeded = table.clone(ctx)
			seeded.veil_seed = true
			use_ctx = seeded
		end
		local hide = in_run(b, n, use_ctx)
		if (not find or not q or q == "") and not w then
			return boxed(block(b, ink, use_ctx, id, n), hide)
		end
		local mine: Ctx = if use_ctx then table.clone(use_ctx) else { tasks = {} }
		mine.wash = w
		mine.find = if find and q and q ~= "" then { q = string.lower(q), cur = k, n = 0 } else nil
		local node = block(b, ink, mine, id, n)
		local reveal = if find then find.reveal else nil
		if k == 0 or not reveal then
			return boxed(node, hide)
		end
		local r = ui.ref()
		ui.after(0, function()
			reveal(r)
		end)
		return boxed(ui.div {
			ref = r,
			w_full = true,
			min_w = 0,
			hidden = hide,
			mb = if b.t == "h" then ui.raw(-6, "a heading sits closer to what it heads") else nil,
			node,
		}, hide)
	end
	local function run_find(at: number): string
		if not find then
			return ""
		end
		local f = find :: Find
		local q = f.query()
		if q == "" then
			return ""
		end
		local c = f.current()
		if c and c.key == f.key and (c.block - 1) // CHUNK + 1 == at then
			return `|{c.block}:{c.k}|{q}`
		end
		return `|0:0|{q}`
	end
	local function top(b: MarkdownBlock, n: number): Node
		local id = if ctx and ctx.veil then tostring(n) else nil
		local hide = in_run(b, n, ctx)
		if not find and not wash then
			return boxed(block(b, ink, ctx, id, n), hide)
		end
		local f = find
		local r = ui.ref()
		return boxed(ui.div {
			ref = r,
			w_full = true,
			min_w = 0,
			hidden = hide,
			-- (A heading's pull toward what it heads, which its own margin
			-- gives it only as the column's child.)
			mb = if b.t == "h" then ui.raw(-6, "a heading sits closer to what it heads") else nil,
			ui.presence(function(): string
				local q = if f then f.query() else ""
				if q == "" or not f then
					return "-" .. wash_key()
				end
				local c = f.current()
				local k = if c and c.key == f.key and c.block == n then c.k else 0
				return `{k}:{q}` .. wash_key()
			end, function(full: string): Node
				local sig, w = split_wash(full)
				local k, q = string.match(sig, "^(%d+):(.*)$")
				local mine: Ctx = if ctx then table.clone(ctx) else { tasks = {} }
				mine.find = if q and q ~= "" then { q = string.lower(q), cur = tonumber(k) or 0, n = 0 } else nil
				mine.wash = w
				if f and mine.find and mine.find.cur > 0 and f.reveal then
					local reveal = f.reveal
					ui.after(0, function()
						reveal(r)
					end)
				end
				return block(b, ink, mine, id, n)
			end, { w_full = true, min_w = 0 }),
		}, hide)
	end
	local window = props.window
	local judges: { [number]: () -> boolean } = {}
	local function windowed(run: State<{ MarkdownBlock }>, at: number, after: () -> number): Node
		local w = window :: Window
		local k = `{w.key}:{at}`
		local function last(): boolean
			return after() == 0
		end
		local was_near = NEAR.get(k)
		local near = ui.use_state(if was_near ~= nil then was_near else after() < 1)
		local function guess(): number
			local h = 0
			for _, b in run:peek() do
				h += estimate(b) + 16
			end
			return h
		end
		local held = ui.use_state(HEIGHTS.get(k) or guess())
		local r = ui.ref()
		local returning = false
		local seen: boolean? = nil
		local flips = 0
		local flip_reset = false
		local latched = ui.use_state(false)
		local latched_off, latched_vw, latched_vh = 0, 0, 0
		local viewport_moved = false
		local function judge(): boolean
			if seen == nil then
				return near:peek()
			end
			local live = w.live
			local c = if find then find.current() else nil
			local holds = c ~= nil and find ~= nil and c.key == w.key and (c.block - 1) // CHUNK + 1 == at
			local raw_shows = (live ~= nil and live() and last()) or holds or seen :: boolean
			local shows = raw_shows
			if near:peek() ~= shows then
				flips += 1
				if not flip_reset then
					flip_reset = true
					ui.after(0, function()
						flips = 0
						flip_reset = false
						if latched:peek() then
							local recheck = viewport_moved
							viewport_moved = false
							latched_off = w.offset:peek()
							latched_vw = w.view.width or 0
							latched_vh = w.view.height or 0
							if recheck and seen == false then
								latched:set(false)
								judge()
							end
						else
							viewport_moved = false
						end
					end)
				end
				if flips >= 6 then
					shows = true
					if not raw_shows then
						latched_off = w.offset:peek()
						latched_vw = w.view.width or 0
						latched_vh = w.view.height or 0
						viewport_moved = false
						if not latched:peek() then
							latched:set(true)
						end
					end
				end
			end
			if raw_shows and latched:peek() then
				viewport_moved = false
				latched:set(false)
			end
			if NEAR.get(k) ~= shows then
				NEAR.set(k, shows)
			end
			if near:peek() ~= shows then
				returning = shows
				near:set(shows)
			end
			return shows
		end
		ui.effect(function()
			if not latched:get() then
				return
			end
			local off = w.offset:get()
			local vw, vh = w.view.width or 0, w.view.height or 0
			local resized = math.abs(vw - latched_vw) >= 0.5 or math.abs(vh - latched_vh) >= 0.5
			local scrolled = math.abs(off - latched_off) >= 0.5
			if resized or scrolled then
				if flips == 0 then
					viewport_moved = false
					latched:set(false)
					judge()
				elseif resized then
					viewport_moved = true
				end
			end
		end)
		judges[at] = judge
		return ui.div {
			ref = r,
			w_full = true,
			min_w = 0,
			visible_margin = OVERSCAN,
			on_visible = function(visible: boolean)
				seen = visible
				judge()
			end,
			on_resize = function(size: { w: number, h: number })
				local was = held:peek()
				local back = returning
				returning = false
				local last_height = HEIGHTS.get(k)
				if last_height == nil or math.abs(size.h - last_height) >= 0.5 then
					HEIGHTS.set(k, size.h)
				end
				if math.abs(size.h - was) < 0.5 then
					return
				end
				held:set(size.h)
				if not back or (w.at_end and w.at_end:peek()) then
					return
				end
				local el, view = r:peek(), w.view:peek()
				local row = if w.row then w.row:peek() else nil
				local row_above = row ~= nil
					and view ~= nil
					and row.y ~= nil
					and row.height ~= nil
					and view.y ~= nil
					and (row.y :: number) + (row.height :: number) <= (view.y :: number)
				if el and view and el.y and view.y and (el.y :: number) < (view.y :: number) and not row_above then
					w.offset:set(math.max(0, w.offset:peek() + size.h - was))
				end
			end,
			ui.presence(function(): string
				return if near:get() then "built" .. run_find(at) .. wash_key() else "held"
			end, function(full: string): Node
				local kind, washed = split_wash(full)
				if string.sub(kind, 1, 5) == "built" then
					local cb, ck, q = string.match(kind, "^built|(%d+):(%d+)|(.*)$")
					local cur_block, cur_k = tonumber(cb) or 0, tonumber(ck) or 0
					local settled_run = after() > 0 or (w.live ~= nil and not w.live())
					return ui.column {
						w_full = true,
						min_w = 0,
						gap = "$space.4",
						ui.each(ui.computed(function(): { MarkdownBlock }
							return run:get() or EMPTY_BLOCKS
						end), function(b: MarkdownBlock, i: number)
							local n = (at - 1) * CHUNK + i
							return marked(b, n, q, if n == cur_block then cur_k else 0, washed, settled_run)
						end),
					}
				end
				return ui.div {
					w_full = true,
					h = function(): number
						return held:get()
					end,
				}
			end),
		}
	end

	if window and type(text) == "function" then
		opts.key = opts.key or `md:{window.key}`
		opts.lazy = true
	end
	if type(text) == "function" then
		local items = own_list()
		local shown: { any } = {}
		local shown_blocks: { MarkdownBlock } = {}
		ui.effect(function()
			if window and find then
				local c = find.current()
				opts.first = if c and c.key == window.key then c.block else nil
			end
			local list = parse(text(), opts)
			if ctx and ctx.task then
				ctx.tasks = {}
				number_tasks(list, ctx.tasks)
			end
			if ctx and ctx.file_cards and not (ctx.live ~= nil and ctx.live()) then
				link_runs(list, ctx)
			end
			-- The first block that may differ from those shown: past those
			-- the parse kept from the last (its very tables), the rest looked at.
			local from = math.min(MarkdownFind.settled(list), #shown_blocks) + 1
			if from > 1 and shown_blocks[from - 1] ~= list[from - 1] then
				from = 1
			end
			while from <= #list and shown_blocks[from] == list[from] do
				from += 1
			end
			local wanted: { any } = if window then {} else list
			local first = from
			if window then
				local at = (from - 1) // CHUNK + 1
				first = at
				for n = (at - 1) * CHUNK + 1, #list do
					local r = (n - 1) // CHUNK + 1
					if not wanted[r] then
						wanted[r] = { at = r, blocks = {} }
					end
					table.insert(wanted[r].blocks, list[n])
				end
			end
			local count = if window then (#list + CHUNK - 1) // CHUNK else #list
			if first > count and #shown == count then
				shown_blocks = list
				return
			end
			ui.batch(function()
				for i = first, count do
					local item = wanted[i]
					if i <= #shown then
						if shown[i] ~= item then
							items:set_key(i, item)
						end
					else
						items:push(item)
					end
					shown[i] = item
				end
				for i = #shown, count + 1, -1 do
					items:remove(i)
					shown[i] = nil
				end
			end)
			shown_blocks = list
		end)
		if window then
			local runs = items
			local live = (window :: any).live :: (() -> boolean)?
			ui.effect(function()
				if find then
					find.current()
				end
				if live then
					live()
				end
				for at = 1, runs:len() do
					local j = judges[at]
					if j then
						j()
					end
				end
			end)
			column[1] = ui.each(runs, function(run: any, _i: any, row: State<any>)
				return windowed(ui.computed(function(): { MarkdownBlock }
					local r = row:get()
					return if r then r.blocks else EMPTY_BLOCKS
				end) :: any, run.at, function(): number
					return runs:len() - run.at
				end)
			end, {
				key = function(run: any): string
					return tostring(run.at)
				end,
			})
		else
			column[1] = ui.each(items, function(b: MarkdownBlock, i: number)
				return top(b, i)
			end)
		end
	elseif track then
		local out: { Node } = {}
		local list = parse(text, opts)
		if ctx and ctx.task then
			number_tasks(list, ctx.tasks)
		end
		if ctx and ctx.file_cards then
			link_runs(list, ctx)
		end
		for i, b in list do
			table.insert(out, top(b, i))
		end
		column[1] = out
	else
		local list = parse(text, opts)
		if ctx and ctx.task then
			number_tasks(list, ctx.tasks)
		end
		if ctx and ctx.file_cards then
			link_runs(list, ctx)
		end
		if find or wash then
			local out: { Node } = {}
			for i, b in list do
				table.insert(out, top(b, i))
			end
			column[1] = out
		else
			column[1] = blocks(list, ink, ctx, nil, true)
		end
	end
	return ui.column(column)
end
