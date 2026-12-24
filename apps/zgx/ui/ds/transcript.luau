-- A conversation: what a person sent and what the agent did and said, as
-- Zeron's transcript shows it (crates/ui/src/transcript.rs), virtualized so
-- a chat of thousands of turns costs what the few in view cost.
--
-- Each message is a row of a `ui.list`, measured as it mounts and keyed by
-- its id; only the rows in view (and a couple past each edge) are built. A
-- reply's row is built once and follows its message as it grows: only the
-- block being written is parsed and drawn again (`ui.markdown`'s `key`),
-- and no other row runs.
--
-- Reading:
-- - Both sides keep to one measure (`$zeron.prose.measure`), centred, so a
--   wide window doesn't stretch a reply's lines past easy reading; the
--   person's bubbles hold its right edge.
-- - A turn opens with more room above it than lies between a reply's parts,
--   so the conversation reads in turns.
-- - Text selects across messages, as a page's does, and copies rows scrolled
--   away (`row_text`).
--
-- Scrolling:
-- - Resting at the end, it stays there as a reply grows and rows arrive;
--   scrolled up, it stays where it was (a reply streaming below doesn't
--   pull the reader down).
-- - Away from the end, "Jump to latest" floats over its foot ("New reply"
--   while one is being written); taking it goes to the end and follows again.
-- - Rows measured above the view (scrolling up into rows not yet seen, a
--   bubble opening) don't move the rows in it.
--
-- Quoting:
-- - A selection (one message or several; a code block, a tool's row) offers
--   upstream's glass pill under its last line (ds/annotation_layer): Mention
--   quotes it into the draft, Add to chat opens Zeron's comment input over
--   its first line, then a numbered badge marks the line, and Ask in side
--   chat seeds a side chat. A scroll takes the pill away. zgx gives scripts
--   no selection, so the host reads it (`read_selection`), each time a press
--   lets go in the list. Its context menu (ds/selection_menu) offers the
--   same words.
--
-- `Transcript { messages = state, offset = state }`; `latest()`
-- goes to the end (a person sending goes there too, whatever they were
-- reading).

-- When a transcript was last made: a reply already streaming then keeps what it shows,
-- only what comes after fading in.
local opened_at = 0
local Icon = require("@self/icon")
local Figure = require("@self/figure")
local Markdown = require("@self/markdown")
local UserMessage = require("@self/user_message")
local AskCard = require("@self/ask_card")
local Lightbox = require("@self/lightbox")
local ReplyPicture = require("@self/reply_picture")
local Visual = require("@self/visual")
local Activity = require("@self/activity")
local Delegation = require("@self/delegation")
local tree_line = require("@self/tree_line")
local status = require("@self/status")
local VisualBuilding = require("@self/visual_building")
local Working = require("@self/working")
local Mark = require("@self/mark")
local Tooltip = require("@self/tooltip")
local control = require("@self/control")
local Quote = require("@self/quote")
local PromptClip = require("@self/prompt_clip")
local SelectionMenu = require("@self/selection_menu")
local AnnotationLayer = require("@self/annotation_layer")
local Rail = require("@self/rail")
local motion = require("@self/motion")
local locale = require("@self/locale")
local Compaction = require("@self/compaction")
local Tandem = require("@self/tandem")
local ContextCard = require("@self/compaction_context")
local Threads = require("@self/transcript_threads")
local Mentions = require("@self/chat_mentions")
local Pills = require("@self/pills")
local HtmlCard = require("@self/html_card")
local Rows = require("@self/transcript_rows")
local MessageEdit = require("@self/message_edit")
local toast = require("@self/toast")

export type Tool = Activity.Tool
export type Message = {
	id: string,
	-- A person's, a reply, or the seam where the chat moved to another
	-- agent (`[mark] From → [mark] To` over the prompt that moved it).
	-- ("wake": Zeron's, not a person's: its subagents came to something, and
	-- the agent goes on. Nothing of it shows but the working line while its
	-- turn starts, as a native subagent's return shows nothing.)
	role: "user" | "assistant" | "switch" | "system" | "wake",
	text: string,
	attachments: { UserMessage.Attachment }?,
	at: string?,
	copy: string?,
	model: string?,
	tools: { Tool }?,
	blocks: { Block }?,
	runs: { { key: string, n: number, guess: number, sum: string } }?,
	streaming: boolean?,
	started: number?,
	worked: number?,
	turn_from: number?,
	waiting: ("sending" | "working" | "failed")?,
	since: number?,
	compact: { Block }?,
	from: string?,
	to: string?,
	from_mark: Mark.Name?,
	to_mark: Mark.Name?,
	line: string?,
	title: string?,
	hint: string?,
	-- A person's that another chat sent: which, and its title when it was sent.
	sender: { chat: string, title: string }?,
	forwarded: boolean?,
	note: string?,
	from_chat: string?,
	wake: { string }?,
	steps: { string }?,
	reports: { { chat: string, note: string } }?,
	clock: string?,
	continued_on: string?,
	relay: string?,
	created: number?,
	-- A Tandem hand-off's record (line "tandem"; ds/tandem), and its place among the chat's others as the host tells it.
	tandem: Tandem.Record?,
	standing: Tandem.Standing?,
	-- Who plans and who runs (line "tandem_start").
	start: Tandem.Start?,
	-- The page of another thread the person answered from here, with that answer (line "page_answer").
	page_from: HtmlCard.From?,
}

export type Props = {
	messages: State<{ Message }>,
	offset: State<number>?,
	name: string?,
	ref: Ref?,
	draft: State<Draft>?,
	-- A selection's annotations, staged on a chat's draft
	-- (ds/annotation_layer's `Notes`). None: a selection offers nothing.
	annotate: any?,
	-- A prompt that wasn't delivered, sent again (by its id).
	on_retry: ((id: string) -> ())?,
	turn_state: ((m: Message, sending: boolean) -> TurnLine?)?,
	on_jump: (() -> ())?,
	-- The way back's button: its width while it shows, nil once it goes (the
	-- composer's own pill moves aside for it).
	on_jump_width: ((w: number?) -> ())?,
	beside: (() -> number?)?,
	keep: State<Anchor?>?,
	compact: (() -> boolean)?,
	-- The compaction the chat waits on (ds/compaction's Wait): it stands in
	-- the working trailer's place at the conversation's end.
	compaction_wait: (() -> any)?,
	under_reply: (() -> Node)?,
	-- A `/context` card's Compact now and Context settings.
	on_compact: (() -> ())?,
	on_context_settings: (() -> ())?,
	-- The widest the conversation runs (points; a function follows a
	-- setting as it changes); by default the theme's measure.
	measure: (number | () -> number)?,
	side: number?,
	lead: (() -> Node)?,
	-- How far over what floats at its foot its fade starts. (A fade's first fifth
	-- hardly shows: this has it show from where it should start.)
	fade_lead: number?,
	foot: (() -> number)?,
	-- Whether the view this one is made for rested at its end (a chat
	-- switched back to: the session page keeps each chat's place); else the
	-- last transcript's, as a reload's rebuild has it. (With `session`, asked
	-- of each chat as it's shown, by its id: nil, as without one.)
	was_at_end: (boolean | (id: string) -> boolean?)?,
	session: State<string?>?,
	pictures: ReplyPicture.Pictures?,
	sent_pictures: ReplyPicture.Pictures?,
	-- The chat its messages were sent to (where a sent file is read from).
	sent_from: (() -> string?)?,
	-- A link in the conversation that isn't the web's (a file a reply
	-- names, a prompt's file mention): what opens it. Without it, it's
	-- styled only.
	open_link: ((target: string) -> ())?,
	chat_of: ((id: string) -> Listed?)?,
	open_sender: ((chat: string, title: string) -> ())?,
	-- Compare's card under the person's message that asked (its id `compare-<compare>`).
	compare_card: ((compare: string) -> Node)?,
	open_work: ((chat: string) -> ())?,
	-- Those links' context menus where they aren't the web's (ds/markdown's
	-- `link_menu`).
	link_menu: ((target: string, selected: boolean?) -> { Markdown.LinkEntry }?)?,
	-- What a link is drawn as: one of the chat's files or its agent's
	-- skills, as a chip (ds/markdown `link_chip`).
	link_chip: ((target: string) -> { file: boolean?, skill: string? }?)?,
	file_cards: Markdown.FileCards?,
	-- A find over the conversation (screens/chat/find): its matches marked
	-- in every message, the current one's message scrolled to and its block
	-- into view. `current().row` is its message's place in `messages`.
	find: TranscriptFind?,
	on_open_subagent: ((sub: { ref: string, title: string?, status: string? }) -> ())?,
	threads: Threads.Threads?,
	-- None: pages show, their options do nothing.
	pages: HtmlCard.Pages?,
	-- A secret card's answer: the secret, or nil to decline (a promise).
	on_secret: ((request: string, secret: string?) -> any)?,
	ask_card: { asked: (request: string) -> boolean, answer: (request: string, answer: any) -> any }?,
	-- A computer card's answer (a promise); whether its first-use words show, and that one was allowed.
	on_computer: ((request: string, question: string, answer: string) -> any)?,
	computer_disclosure: (() -> boolean)?,
	on_computer_approved: (() -> ())?,
	-- A "Computer is off" card's Use for this request.
	on_computer_enable: (() -> ())?,
	-- A Claude Code command card's Retry.
	on_claude_command: ((command: string) -> ())?,
	on_config_reopen: (() -> ())?,
	-- An error that signing in fixes: its Log in.
	on_sign_in: (() -> ())?,
	-- The chat's model, and a pick from Claude Code's `/model` card.
	current_model: (() -> string?)?,
	on_model: ((model: string) -> ())?,
	-- Whether a link's target is a file of the chat's that opens.
	file_link: ((target: string) -> boolean)?,
	-- A shell block's Run: the chat's terminal (ds/markdown's `run_code`).
	run_code: Markdown.RunCode?,
	on_visual_send: ((text: string, title: string) -> boolean)?,
	-- A review's findings, where the host put its `review` row (screens/chat/review's Block); without it the row is empty.
	review_block: ((m: Message) -> Node)?,
	relay_caption: ((m: Message, now: State<Message>) -> Node)?,
	over: ((t: Handle) -> Node)?,
	branch: Branch?,
	-- The agents and models the chat knows (the composer's catalog), for the names a Tandem hand-off shows.
	catalog: (() -> any)?,
	device_look: ((id: string) -> { name: string, icon: string, ink: string, offline: boolean? }?)?,
}
export type Branch = {
	blocked: (m: Message, kind: "edit" | "rewind" | "fork") -> string?,
	fork: (m: Message) -> (),
	rewind: (m: Message, fold: { start: (done: () -> ()) -> (), back: () -> () }) -> (),
	edit: (m: Message, text: string, back: () -> (), sent: () -> ()) -> (),
	edit_lead: (() -> Node)?,
}
export type Handle = {
	messages: State<{ Message }>,
	offset: State<number>,
	list: Ref,
	sized: State<number>,
	draft: State<Draft>?,
	chat_of: ((id: string) -> { title: string, mark: Mark.Name? }?)?,
	foot: () -> number,
	rows: (visit: (id: string, index: number, top: number, bottom: number) -> ()) -> (),
	go: (id: string) -> (),
}
export type Anchor = { id: string, dy: number }
export type TranscriptFind = {
	query: () -> string,
	current: () -> { key: string, block: number, k: number, row: number }?,
}
export type Draft = { id: string, text: string, part: string?, part_text: string?, thought: string?, thought_text: string? }
export type Block = {
	id: string,
	kind: "text" | "tools" | "work" | "visual" | "display_failed" | "images" | "line" | "html" | "delegated",
	text: string?,
	line: string?,
	-- Pictures an agent showed (`show_image`, a generated image), one after
	-- another: each a path on the chat's host and its name (ds/reply_picture).
	images: { { id: string, path: string, name: string? } }?,
	path: string?,
	source: string?,
	title: string?,
	device: string?,
	tools: { Tool }?,
	summary: string?,
	live: boolean?,
	blocks: { Block }?,
	height: number?,
	url: string?,
	closed: boolean?,
	-- The thread an agent's page belongs to, when that is another's.
	from: HtmlCard.From?,
	targets: { { dest: string, linked: boolean } }?,
	-- Work handed to other chats ("delegated"): how, and to which.
	what: ("subagents" | "chats" | "message")?,
	tasks: { Handed }?,
}
export type Handed = { title: string?, chat: string?, agent: Mark.Name?, pending: boolean?, failed: boolean? }

local ESTIMATE = 96

local TAIL = 32
local TURN_GAP = 16
local SEAM_GAP = 6
local JUMP_H = 30
local LAND_GAP = 12
local SETTLE_TRIES = 12
local DIM, DIM_MS = 0.38, 160
local WAIT_GRACE_MS = 500
local FOLD_MS, FOLD_FADE_MS, FOLD_EASE = 240, 160, "cubicBezier(0.4, 0, 0.2, 1)"
-- A prompt landing in place: its room opens as the queue's row goes (the deck folds then, and a later start read as a step down and back up), what came with it rises a beat in.
local LAND_ROOM_MS, LAND_RISE_AT = 220, 80
local LAND_EASE = "cubicBezier(0.2, 0.8, 0.2, 1)"
-- (A thread's row: its card comes up from the pills as its room opens.)
local PEER_ROOM_MS = 240
ui.theme.tokens {
	zeron = { transcript = { latest = { bg = "over({zeron.window}, {zeron.inset.bg})" } } },
}
-- (A figure, as three moving dots redrew the whole window for as long as a chat at work was read further up.)
local RIPPLE: Figure.Loop = { cycle = 1, frames = 30, fps = 30, still = { { 0.74, 1 } }, rest = 0.9 }
local RIPPLE_DOTS = ui.shader([[
fn fill(input:FillInput)->vec4<f32> {
 let ink=input.params[0];
 let q=input.p-input.size*.5;
 var a=0.;
 for (var i=0;i<3;i++) {
  let up=1.-min(abs(fract(input.time-f32(i)*.15)/.22-1.),1.);
  let rise=select(2.*up*up,1.-2.*(1.-up)*(1.-up),up>.5);
  let d=length(q-vec2(f32(i-1)*8.,-1.5*rise));
  a=max(a,clamp(.5-(d-2.)*input.scale,0.,1.));
 }
 return vec4(ink.rgb,ink.a*a);
}
]])

local TRACING = ui.shared("trace.transcript", false):peek() == true
local function trace(what: string, ...: any)
	if TRACING then
		print(`zeron-zgx: transcript {math.floor(ui.now())} {what}`, ...)
	end
end

local LANE = 32
local LANE_TOP = 8

local COPIED = ui.state("transcript_copied", {} :: { [string]: boolean })

local function strip(m: Message, row: State<Message>, hovered: () -> boolean, actions: (() -> Node?)?): Node
	local mine = m.role == "user"
	local function set_copied(on: boolean)
		local all = table.clone(COPIED:peek())
		all[m.id] = if on then true else nil
		COPIED:set(all)
	end
	local function is_copied(): boolean
		return COPIED:get()[m.id] == true
	end
	local stop: (() -> ())? = nil
	local function copy()
		local now = row:peek()
		local words = now.copy
		if not words then
			return
		end
		ui.clipboard.write(PromptClip.content(words, words, if mine then PromptClip.sent_files(words, now.attachments) else {}))
		set_copied(true)
		if stop then
			stop()
		end
		stop = ui.after(1200, function()
			stop = nil
			set_copied(false)
		end)
	end
	local function settled(): boolean
		local now = row:get()
		-- (A time missing, as on a platform that couldn't read one, mustn't take Copy with it.)
		return (now.at ~= nil or now.copy ~= nil) and not now.streaming
	end
	-- (Settled, the lane is a Tab stop: focus there shows the strip, its Copy the next stop. gpui's has no way by keys.)
	return ui.presence(function(): string
		return if settled() then "stop" else "lane"
	end, function(kind: string): Node
		return ui.row {
			w_full = true,
			h = LANE,
			pt = ui.raw(LANE_TOP, "Zeron's 8 over the lane's 24-point line"),
			items = "center",
			justify = if mine then "end" else "start",
			selectable = false,
			focusable = kind == "stop",
			role = if kind == "stop" then "group" else nil,
			label = if kind == "stop" then locale.t("ds.transcript.message_actions") else nil,
			focus = if kind == "stop" then control.ring else nil,
			ui.presence(function(): string?
				-- (Never while a reply is written: it has no time yet.)
				return if hovered() and settled() then "shown" else nil
			end, function(): Node
				return ui.row {
					class = "message-actions",
					gap = "$space.2",
					items = "center",
					ui.text {
						function(): string
							return row:get().at or ""
						end,
						text_size = "$font.size.sm",
						color = "$text.secondary",
						opacity = ui.raw(0.55, "Zeron's timestamp: the muted ink at 55%"),
					},
					ui.show(
						function(): boolean
							return row:get().copy ~= nil
						end,
						ui.button {
							label = locale.t("ds.transcript.copy_message"),
							tooltip = locale.s("ds.transcript.copy_message"),
							w = 24,
							h = 24,
							p = 0,
							items = "center",
							justify = "center",
							rounded = "$radius.md",
							bg = "#00000000",
							color = "$text.secondary",
							hover = { bg = "$zeron.secondary.bg" },
							active = { bg = "$zeron.secondary.hover" },
							focus = control.ring,
							cursor = "pointer",
							on_click = copy,
							Icon {
								name = function()
									return if is_copied() then "check" else "copy"
								end,
								size = 14,
							},
						}
					),
					if actions then actions() else nil,
					-- Where plugins add a message's actions: beside Copy.
					ui.row { hook = "chat.message.actions", gap = "$space.2", items = "center" },
				}
			end, { enter = { opacity = { 0, 1 }, duration = 150 } }),
		}
	end, { w_full = true })
end

local function switch_side(name: string?, mark: Mark.Name?): Node
	return ui.row {
		gap = ui.raw(5, "Zeron's caption mark-to-name gap"),
		items = "center",
		min_w = 0,
		if mark then ui.div { aria_hidden = true, Mark { name = mark, size = 14, bare = true } } else nil,
		ui.text { name or "", literal = true, truncate = true, weight = "$font.weight.medium" },
	}
end

local function seam(m: Message): Node
	return ui.row {
		role = "group",
		label = locale.t("ds.transcript.switched", { from = m.from or "?", to = m.to or "?" }),
		w_full = true,
		justify = "end",
		ui.row {
			gap = ui.raw(6, "Zeron's caption gap"),
			items = "center",
			min_w = 0,
			text_size = "$font.size.md",
			color = "$text.secondary",
			selectable = false,
			switch_side(m.from, m.from_mark),
			ui.div {
				aria_hidden = true,
				opacity = ui.raw(0.7, "Zeron's caption arrow, fainter than its names"),
				Icon { name = "arrow-right", size = 12 },
			},
			switch_side(m.to, m.to_mark),
		},
	}
end

local line_words = Rows.line_words

local function line_row(hint: string?, now: () -> any, key: string?, find: Rows.Find?): Node
	local function rule(): Node
		return ui.div { grow = 1, min_w = 12, h = 1, bg = "$zeron.divider.subtle", aria_hidden = true }
	end
	return ui.row {
		class = "transcript-line",
		w_full = true,
		gap = "$space.2",
		items = "center",
		selectable = false,
		tooltip = hint,
		rule(),
		Rows.Found {
			key = `{key or ""}:0`,
			text = function(): string
				return line_words(now())
			end,
			find = if key then find else nil,
			truncate = true,
			min_w = 0,
			text_size = "$font.size.xs",
			color = "$text.tertiary",
		},
		rule(),
	}
end

local RELAY_EASE = "cubicBezier(0.33, 1, 0.68, 1)"
-- Once per message: a row built again (scrolled back, reopened) stands still.
local risen: { [string]: boolean } = {}
local function rise_once(id: string, created: number?): ((el: any) -> ())?
	if risen[id] or created == nil or ui.now() / 1000 - created > 3 then
		return nil
	end
	return function(el)
		risen[id] = true
		if motion.reduced_now() then
			anime.animate(el, motion.params({ opacity = { 0, 1 }, duration = motion.FADE }))
		else
			anime.animate(el, motion.params({ opacity = { 0, 1 }, y = { 6, 0 }, duration = 220, ease = RELAY_EASE }))
		end
	end
end

local function relay_line(m: Message, find: Rows.Find?): Node
	local said = locale.s("ds.transcript.relay", { title = "\u{E000}", text = "\u{E001}" })
	local before, middle, after = string.match(said, "^(.-)\u{E000}(.-)\u{E001}(.*)$")
	return ui.row {
		class = "transcript-relay",
		w_full = true,
		gap = ui.raw(6, "the mockup's .fwd-row gap"),
		items = "start",
		text_size = "$font.size.xs",
		color = "$text.secondary",
		on_mount = rise_once(m.id, m.created),
		ui.div { shrink = 0, mt = ui.raw(2, "the mockup's .fwd-row icon offset"), aria_hidden = true, Icon { name = "lucide-corner-down-right", size = 12 } },
		Rows.Found {
			key = `{m.id}:row:0`,
			text = function(): string
				return m.text or ""
			end,
			find = find,
			head = function(): { Node }
				return {
					ui.span { before or "", literal = true },
					ui.span { if before then m.title or "" else "", literal = true, color = "$text.primary" },
					ui.span { middle or "", literal = true },
				}
			end,
			tail = after,
			min_w = 0,
			shrink = 1,
		},
	}
end

-- A chat as it's listed now (the chat page's `chat_of`).
type Listed = {
	title: string,
	mark: Mark.Name?,
	status: string?,
	detail: string?,
	device: { name: string, icon: string, ink: string, offline: boolean? }?,
	since: number?,
	took: number?,
	agent_name: string?,
	work: { branch: string?, commit: string?, error: string? }?,
}
type ChatOf = ((id: string) -> Listed?)?
type OpenChat = ((chat: string, title: string) -> ())?

local function standing_note(rows: { Delegation.Row }): string?
	local running, asks = 0, 0
	for _, r in rows do
		if r.state == "input" or r.state == "approval" then
			asks += 1
		elseif r.state == "working" or r.state == "waiting" or r.state == "connecting" then
			running += 1
		end
	end
	if asks > 0 then
		return locale.s("ds.transcript.delegated.need_you", { n = asks })
	elseif running > 0 then
		return locale.s("ds.transcript.delegated.running", { n = running })
	end
	return nil
end

local DELEGATED: { [string]: { string } } = {
	subagents = { "ds.transcript.delegated.delegating", "ds.transcript.delegated.delegated" },
	chats = { "ds.transcript.delegated.starting", "ds.transcript.delegated.started" },
	message = { "ds.transcript.delegated.messaging", "ds.transcript.delegated.messaged" },
}
local function handed_state(t: Handed, live: Listed?): Delegation.Standing
	if t.failed then
		return "failed"
	elseif not live then
		return if t.pending then "connecting" else "gone"
	end
	local st = live.status
	if st == nil or st == "done" then
		return "done"
	elseif st == "limited" or st == "plan" or st == "woke" then
		return "working"
	end
	return st :: any
end
local function delegated_row(now: () -> Block, chat_of: ChatOf, open: OpenChat, open_work: ((chat: string) -> ())?): Node
	local rows = ui.computed(function(): { Delegation.Row }
		local out: { Delegation.Row } = {}
		for i, t in now().tasks or {} do
			local live = if chat_of and t.chat then chat_of(t.chat) else nil
			local device = live and live.device
			local work = if device then live and live.work else nil
			local detail = live and live.detail
			if device then
				detail = if work and work.error then locale.s("ds.transcript.delegated.not_back", { why = work.error }) elseif live and live.agent_name ~= "" then live.agent_name else nil
			end
			table.insert(out, {
				id = tostring(i),
				title = (live and live.title) or t.title or locale.s("ds.transcript.delegated.untitled"),
				agent = (live and live.mark) or t.agent,
				state = handed_state(t, live),
				detail = detail,
				chat = if live then t.chat else nil,
				device = device,
				since = live and live.since,
				took = live and live.took,
				branch = if work and not work.error then work.branch else nil,
				diff = work ~= nil and work.commit ~= nil and not work.error,
			})
		end
		return out
	end)
	return Delegation.Delegation {
		key = now().id,
		hook = "chat.message.delegated",
		class = "delegated",
		said = function(): string
			local b = now()
			local words = DELEGATED[b.what or "subagents"] or DELEGATED.subagents
			return locale.s(words[if b.live then 1 else 2], { n = #(b.tasks or {}) })
		end,
		note = function(): string?
			local b = now()
			return if b.live or b.what == "message" then nil else standing_note(rows:get())
		end,
		rows = function(): { Delegation.Row }
			return rows:get()
		end,
		on_open = open,
		on_diff = open_work,
	}
end

local function sender_line(m: Message, props: Props): Node
	local from = m.sender :: { chat: string, title: string }
	local function now(): { title: string, mark: Mark.Name? }?
		return if props.chat_of then props.chat_of(from.chat) else nil
	end
	return ui.presence(function(): string
		local c = now()
		return if c then `known:{c.mark or ""}` else "unknown"
	end, function(kind: string): Node
		local known = kind ~= "unknown"
		local c = now()
		local mark = if c then c.mark else nil
		local line: { [any]: any } = {
			gap = ui.raw(6, "Zeron's caption gap"),
			items = "center",
			min_w = 0,
			max_w = "80%",
			text_size = "$font.size.md",
			color = "$text.secondary",
			selectable = false,
			ui.text { locale.t(if m.forwarded then "ds.transcript.forwarded_by" else "ds.transcript.message_from"), shrink = 0 },
			ui.row {
				gap = ui.raw(5, "Zeron's caption mark-to-name gap"),
				items = "center",
				min_w = 0,
				ui.div {
					aria_hidden = true,
					if mark then Mark { name = mark, size = 14, bare = true } else Icon { name = "chat-round-line", size = 14 },
				},
				ui.text {
					function(): string
						local live = now()
						return if live then live.title else from.title
					end,
					literal = true,
					truncate = true,
					weight = "$font.weight.medium",
				},
			},
		}
		if known then
			line.label = function(): string
				local live = now()
				return `{locale.s(if m.forwarded then "ds.transcript.forwarded_by" else "ds.transcript.message_from")} {if live then live.title else from.title}`
			end
			line.cursor = "pointer"
			line.h, line.px, line.py, line.bg = "auto" :: any, 0, 0, "#00000000"
			line.hover = { color = "$text.primary" }
			line.active = { color = "$text.primary" }
			line.on_click = function()
				if props.open_sender then
					local live = now()
					props.open_sender(from.chat, if live then live.title else from.title)
				elseif props.open_link then
					props.open_link(`zeron-chat:{from.chat}`)
				end
			end
			return ui.row { w_full = true, justify = "end", ui.button(line) }
		end
		return ui.row { w_full = true, justify = "end", ui.row(line) }
	end, { w_full = true, pb = ui.raw(6, "Zeron's USER_CAPTION_GAP") })
end

-- Zeron's user row: "self", "wake", "report", "peer", or nil for the person's own.
local function voice_of(m: Message, props: Props): string?
	local from = m.from_chat
	if not from then
		return nil
	end
	local here = if props.sent_from then props.sent_from() else nil
	if from == here then
		return "self"
	end
	if m.wake and #m.wake > 0 and props.threads then
		local c = props.threads.child(from)
		if c and (c :: any).delegated_by == here then
			return "wake"
		end
	end
	if m.reports and #m.reports > 0 and props.threads then
		for _, r in m.reports do
			local c = props.threads.child(r.chat)
			if not c or (c :: any).delegated_by ~= here then
				return "peer"
			end
		end
		return "report"
	end
	return "peer"
end

-- A reply's row: its tools, its text, and while it waits for either, that it
-- is working.
-- Where a turn's working words start: from its message's id, so the word
-- shown is the same however often the line is made (a reload, a row
-- scrolled back), as Zeron seeds it per chat (transcript.rs
-- `flavour_seed`).
local function seed_of(id: string): number
	local n = 0
	for i = 1, #id do
		n = (n * 31 + string.byte(id, i)) % 9973
	end
	return n
end

-- What a reply under way is at (ds/working's `doing`): its last block's words, or the last of its calls still running.
local NEWEST = 8
local function doing_of(m: Message): string?
	local blocks = m.blocks
	local last = if blocks then blocks[#blocks] else nil
	if last and last.kind == "text" then
		return "text"
	end
	local tools: { Tool }? = if last then last.tools else m.tools
	if not tools then
		return nil
	end
	for i = #tools, math.max(1, #tools - NEWEST), -1 do
		local tool = tools[i]
		if tool.pending then
			return tool.kind
		end
		for _, call in tool.tools or {} do
			if call.pending then
				return call.kind
			end
		end
	end
	return nil
end

-- (`step`: said as a setup step's tool row, `summary` its group's line.)
export type TurnLine = { text: string, spinner: boolean?, step: string?, summary: string? }

-- The line said in a working word's place: a ring while it's still on its
-- way, then its words, in the working word's quiet ink.
local function turn_line(line: () -> TurnLine?): Node
	return ui.row {
		gap = "$space.2",
		items = "center",
		role = "status",
		ui.show(function(): boolean
			local l = line()
			return l ~= nil and l.spinner == true
		end, status.StatusIcon { kind = "working", size = 14 }),
		ui.text {
			function(): string
				local l = line()
				return if l then l.text else ""
			end,
			text_size = "$font.size.sm",
			line_height = "$font.line.sm",
			color = "$text.tertiary",
		},
	}
end

-- Under a person's newest prompt while its reply hasn't begun, in that
-- reply's place: "Sending…" while it is on its way, then the turn's working
-- word and clock, as Zeron's working trailer (transcript.rs); not
-- delivered, a line to send it again. The reply's own row takes over once
-- it comes.
local function waiting_line(row: State<Message>, on_retry: ((id: string) -> ())?, working: any, wait: (() -> any)?, since: () -> number, turn_state: ((m: Message, sending: boolean) -> TurnLine?)?): Node
	local function said(): TurnLine?
		local m = row:get()
		return if turn_state and m.waiting and m.waiting ~= "failed" then turn_state(m, m.waiting == "sending") else nil
	end
	return ui.presence(function(): string?
		local w = row:get().waiting
		if w == "failed" then
			return "failed"
		end
		local s = if w then said() else nil
		return if w and wait and wait() then "compaction" elseif s and s.step then "step" elseif s then "said" elseif w then "waiting" else nil
	end, function(kind: string): Node
		if kind == "compaction" then
			return Compaction.Wait { wait = wait :: any, since = since }
		end
		if kind == "said" then
			return ui.row { w_full = true, mt = "$space.4", turn_line(said) }
		end
		if kind == "step" then
			local id = row:peek().id
			return ui.column {
				w_full = true,
				mt = "$space.4",
				Activity {
					key = `{id}.cloud-setup:g:{id}.cloud-machine`,
					live = function(): boolean
						return true
					end,
					tools = function(): { Tool }
						local s = said()
						return {
							{
								id = `{id}.cloud-machine`,
								kind = "cloud",
								verb = if s then s.text else "",
							} :: Tool,
						}
					end,
					summary = function(): string?
						local s = said()
						return s and s.summary
					end,
				},
			}
		end
		if kind == "failed" then
			return ui.button {
				label = locale.t("ds.transcript.not_delivered"),
				self = "start",
				mt = "$space.4",
				p = 0,
				bg = "#00000000",
				active = { bg = "#00000000" },
				hover = { bg = "#00000000", underline = true },
				cursor = "pointer",
				selectable = false,
				text_size = "$font.size.sm",
				color = "$danger",
				on_click = function()
					if on_retry then
						on_retry(row:peek().id)
					end
				end,
				on_press = function() end,
				on_release = function() end,
				locale.t("ds.transcript.not_delivered"),
			}
		end
		return ui.row {
			w_full = true,
			mt = "$space.4",
			Working {
				since = function(): number
					return row:get().since or ui.now() / 1000
				end,
				sending = function(): boolean
					return row:get().waiting == "sending"
				end,
				says = if working then working.says else nil,
				rate = if working then working.rate else nil,
				tokens = if working then working.tokens else nil,
				seed = seed_of(row:peek().id),
			},
		}
	end, { w_full = true, exit = { opacity = 0, duration = 120 } })
end

local BLOCKS: { [string]: { [Ref]: boolean } } = {}
local function track(id: string): (block: Ref) -> () -> ()
	return function(block: Ref): () -> ()
		local set = BLOCKS[id]
		if not set then
			set = {}
			BLOCKS[id] = set
		end
		set[block] = true
		return function()
			local now = BLOCKS[id]
			if now then
				now[block] = nil
				if next(now) == nil then
					BLOCKS[id] = nil
				end
			end
		end
	end
end

-- Where a reply's words are windowed: the transcript's list and its scroll
-- (Markdown's `window`), so a long reply builds only what's near the view.
-- (And the pictures its replies show: Props' `pictures`.)
-- (`at_end`: whether the list rests at its end, the end then what it holds.)
type View = {
	turn_state: ((m: Message, sending: boolean) -> TurnLine?)?,
	actions: (() -> Node?)?,
	view: Ref,
	offset: State<number>,
	at_end: State<boolean>?,
	row: Ref?,
	pictures: ReplyPicture.Pictures?,
	shown_pictures: ReplyPicture.Pictures?,
	open: ((target: string) -> ())?,
	link_menu: ((target: string) -> { Markdown.LinkEntry }?)?,
	open_subagent: ((sub: any) -> ())?,
	threads: Threads.Threads?,
	plan_call: (() -> string?)?,
	plan: (() -> any?)?,
	plan_lookup: (() -> any?)?,
	plan_closed: (() -> { [string]: any })?,
	plan_ref: Ref?,
	plan_place: ((step: string, ref: Ref, gone: boolean?) -> ())?,
	handback: ((step: string) -> Threads.Handback?)?,
	plan_body: ((text: string, key: string?) -> Node)?,
	plan_found: ((key: string) -> boolean)?,
	-- A chat work was handed to: as it's listed now, and what opens it.
	chat_of: ((id: string) -> Listed?)?,
	open_chat: ((chat: string, title: string) -> ())?,
	open_work: ((chat: string) -> ())?,
	find: ((key: string) -> any)?,
	-- The text an open annotation input washes in it.
	wash: (() -> string?)?,
	working: any?,
	pages: HtmlCard.Pages?,
	page_selection: ((s: any?) -> ())?,
	page_mention: ((text: string, who: string) -> ())?,
	on_secret: ((request: string, secret: string?) -> any)?,
	ask_card: { asked: (request: string) -> boolean, answer: (request: string, answer: any) -> any }?,
	on_computer: ((request: string, question: string, answer: string) -> any)?,
	computer_disclosure: (() -> boolean)?,
	on_computer_approved: (() -> ())?,
	on_computer_enable: (() -> ())?,
	file_link: ((target: string) -> boolean)?,
	file_cards: Markdown.FileCards?,
	mentions: Mentions.Resolver?,
	folds: ((ref: string) -> boolean)?,
	folds_any: (() -> boolean)?,
	open_file: ((path: string, at: Activity.At?) -> ())?,
	file_opens: ((path: string) -> boolean)?,
	on_sign_in: (() -> ())?,
	run_code: Markdown.RunCode?,
	on_visual_send: ((text: string, title: string) -> boolean)?,
	hold: ((of: Ref, within: Ref, grows: boolean) -> ())?,
}

local function thought_of(m: Message, now: () -> Message, draft: State<Draft>?): Activity.Writing
	return {
		words = function(id: string): string?
			if not (draft and now().streaming) then
				return nil
			end
			local d = draft:get()
			return if d.id == m.id and d.thought == id then d.thought_text else nil
		end,
		seeded = function(): boolean
			return ui.now() - opened_at < 300
		end,
	}
end

local RUN = 8
local RUN_MOST = 8
local RUN_OVERSCAN = 800
local LONG_REPLY = 12
local OPENING_VIEW = 1000
local KEPT_RUNS = 8192
local function kept_runs<T>(): { get: (string) -> T?, set: (string, T) -> () }
	local now: { [string]: T }, older: { [string]: T }, count = {}, {}, 0
	local function set(k: string, value: T)
		if now[k] == nil then
			if count >= KEPT_RUNS then
				now, older, count = {}, now, 0
			end
			count += 1
		end
		now[k] = value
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
local RUN_HEIGHTS = kept_runs() :: { get: (string) -> number?, set: (string, number) -> () }
local RUN_NEAR = kept_runs() :: { get: (string) -> boolean?, set: (string, boolean) -> () }

local function guess_block(b: Block): number
	if b.kind == "text" then
		local h, chars, code, fenced = 0, 0, 0, false
		local function paragraph()
			if chars > 0 then
				h += math.ceil(chars / 85) * 24 + 16
				chars = 0
			end
		end
		for line in string.gmatch((b.text or "") .. "\n", "(.-)\n") do
			if string.match(line, "^%s*```") then
				if fenced then
					h += code * 19 + 56 + 16
					code = 0
				else
					paragraph()
				end
				fenced = not fenced
			elseif fenced then
				code += 1
			elseif string.match(line, "^%s*$") then
				paragraph()
			else
				chars += #line + 1
			end
		end
		paragraph()
		return math.max(24, h - 16)
	elseif b.kind == "tools" or b.kind == "work" then
		return if b.live then 26 * math.max(1, #(b.tools or {})) else 26
	elseif b.kind == "delegated" then
		return tree_line.TREE.header + tree_line.TREE.row * #(b.tasks or {})
	end
	return 240
end
local function guess_run(blocks: { Block }): number
	local h = 0
	for _, b in blocks do
		h += guess_block(b) + 12
	end
	return math.max(0, h - 12)
end

local function run_blocks(id: string, key: string): { Block }
	local ok, list = pcall(ui.call_sync, "chat.reply_run", { id = id, key = key })
	return if ok and type(list) == "table" then list else {}
end
local function aside_blocks(id: string): { Block }
	local ok, list = pcall(ui.call_sync, "chat.reply_blocks", id)
	return if ok and type(list) == "table" then list else {}
end

-- (`aside`: the reply's blocks are the host's, its runs said by its row.)
local function blocks_of(list: () -> { Block }, m: Message, now: () -> Message, draft: State<Draft>?, view: View?, aside: boolean?, top: boolean?, sub_key: string?): Node
	local function made(b: Block, brow: State<Block>): Node
		if (b.kind == "tools" or b.kind == "work") and top and view and view.plan_call and view.threads then
			local plan_call, threads = view.plan_call, view.threads
			local function closed(): { [string]: any }
				return if view.plan_closed then view.plan_closed() else {}
			end
			local function card(of: string): Node
				if of == "" then
					return Threads.Plan { id = "plan-card", ref = view.plan_ref, place = view.plan_place, threads = threads, card = view.plan, handback = view.handback, body = view.plan_body, found = view.plan_found, find = view.find }
				end
				local first = closed()[of]
				return Threads.ClosedPlan {
					id = `plan-closed-{first.number or 0}`,
					key = of,
					plan = function(): any?
						return closed()[of]
					end,
					threads = threads,
					handback = view.handback,
					body = view.plan_body,
				}
			end
			return ui.presence(function(): string
				local now_b = brow:get()
				local id = plan_call()
				local of: string? = nil
				if id and Threads.holds(now_b, id) then
					of = ""
				else
					for tid in closed() do
						if Threads.holds(now_b, tid) then
							of = tid
							break
						end
					end
				end
				if of == nil then
					return ""
				end
				return (if now_b.kind == "tools" and #(now_b.tools or {}) == 1 then "only\0" else "after\0") .. of
			end, function(which: string): Node
				local sep = string.find(which, "\0", 1, true)
				local how = if sep then string.sub(which, 1, sep - 1) else nil
				local of = if sep then string.sub(which, sep + 1) else nil
				if how == "only" then
					return card(of :: string)
				end
				local group = blocks_of(function(): { Block }
					return { brow:get() }
				end, m, now, draft, view)
				if how == nil then
					return group
				end
				return ui.column { w_full = true, min_w = 0, gap = "$space.3", group, card(of :: string) }
			end, { w_full = true, min_w = 0 })
		end
		if b.kind == "tools" or b.kind == "work" then
			return Activity {
				key = `{m.id}:{b.id}`,
				open_subagent = if view then view.open_subagent else nil,
				open_file = if view then view.open_file else nil,
				file_opens = if view then view.file_opens else nil,
				pictures = if view then view.shown_pictures else nil,
				threads = if view then view.threads else nil,
				agent = if view and view.threads then view.threads.agent else nil,
				plan = if view then view.plan_lookup else nil,
				folds = if view then view.folds else nil,
				-- (A long group builds only what's near the view, as a long
				-- reply does.)
				window = if view
					then { key = `{m.id}:{b.id}`, view = view.view, offset = view.offset, at_end = view.at_end, row = view.row }
					else nil,
				thought = thought_of(m, now, draft),
				tools = function()
					return brow:get().tools or {}
				end,
				live = function()
					return brow:get().live == true
				end,
				summary = function()
					return brow:get().summary
				end,
				body = if b.kind == "work"
					then function(): Node
						return ui.column {
							w_full = true,
							pt = "$space.2",
							blocks_of(function(): { Block }
								return brow:get().blocks or {}
							end, m, now, draft, view),
						}
					end
					else nil,
			}
		end
		if b.kind == "html" then
			return HtmlCard.Card {
				key = `{m.id}-{b.id}`,
				message = m.id,
				title = b.title or "",
				path = b.path,
				url = b.url,
				height = b.height or 600,
				device = b.device,
				source = b.source,
				from = b.from,
				chat_of = if view then view.chat_of else nil,
				pages = if view then view.pages else nil,
				on_select = if view then view.page_selection else nil,
				on_mention = if view then view.page_mention else nil,
			}
		end
		if b.kind == "delegated" then
			return delegated_row(function(): Block
				return brow:get()
			end, if view then view.chat_of else nil, if view then view.open_chat else nil, if view then view.open_work else nil)
		end
		if b.kind == "visual" then
			local send = if view then view.on_visual_send else nil
			return Visual {
				id = b.id,
				path = b.path,
				source = b.source,
				title = b.title,
				caption = (b :: any).caption,
				device = b.device,
				on_send = if send
					then function(text: string): boolean
						return send(text, b.title or "")
					end
					else nil,
				hold = if view then view.hold else nil,
			}
		end
		if (b :: any).kind == "visual_pending" then
			return VisualBuilding(b.title)
		end
		if b.kind == "images" and view and view.shown_pictures then
			local shown = view.shown_pictures :: ReplyPicture.Pictures
			local group = `reply:{m.id}`
			local function entries(): { ReplyPicture.Entry }
				local out = {}
				for _, it in brow:get().images or {} do
					table.insert(out, { src = it.path, alt = it.name or "" })
				end
				return out
			end
			return ui.presence(function(): string
				return if #(brow:get().images or {}) > 1 then "run" else "one"
			end, function(kind: string): Node
				if kind == "run" then
					return ReplyPicture.Run { pictures = shown, items = entries, group = group, set = entries }
				end
				local first = entries()[1] or { src = "", alt = "" }
				return ReplyPicture.Single { pictures = shown, src = first.src, alt = first.alt, group = group, set = entries }
			end, { w_full = true, min_w = 0 })
		end
		if b.kind == "display_failed" then
			local tool = (b :: any).tool
			return ReplyPicture.Line {
				icon = if tool == "visual" then "widget" else "gallery",
				words = locale.s(if tool == "visual"
					then "ds.transcript.visual_failed"
					elseif tool == "image" then "ds.transcript.image_failed"
					else "ds.transcript.display_failed"),
				reason = ReplyPicture.plain(b.text),
			}
		end
		if b.kind == "line" then
			local key = `{m.id}:{b.id}`
			local find = if view then view.find else nil
			local function now_b(): any
				return brow:get()
			end
			-- (An ask's row can name its kind only once its questions come: a secret's first publish may be a plain question.)
			return ui.presence(function(): string
				return brow:get().line or ""
			end, function(line: string): Node
				if line == "input" then
					local card = if view then view.ask_card else nil
					return ui.presence(function(): string
						local n = now_b()
						if n.outcome == "pending" and n.question and n.request and card and card.asked(n.request) then
							return `card:{n.request}`
						elseif n.quick and n.reply then
							return "quick"
						end
						return "row"
					end, function(mode: string): Node
						local n = now_b()
						if string.sub(mode, 1, 5) == "card:" then
							return AskCard.Card {
								request = n.request,
								question = n.question,
								answer = function(a: any): any
									return card.answer(n.request, a)
								end,
							}
						elseif mode == "quick" then
							return ui.column {
								w_full = true,
								pb = ui.raw(14, "a quick reply in the reply, as the design's"),
								UserMessage { id = `quick-{key}`, text = n.reply, plain = true, label = locale.s("ds.ask_card.quick_reply") },
							}
						end
						return Rows.Question { key = key, now = now_b, find = find }
					end, { w_full = true, min_w = 0 })
				elseif line == "secret" then
					return Rows.Secret { key = key, now = now_b, find = find, on_answer = if view then view.on_secret else nil }
				elseif line == "computer_consent" or line == "computer_foreground" then
					return Rows.ComputerApproval {
						key = key,
						now = now_b,
						find = find,
						on_answer = if view then view.on_computer else nil,
						disclosure = if view then view.computer_disclosure else nil,
						on_approved = if view then view.on_computer_approved else nil,
					}
				elseif line == "computer_notice" then
					return Rows.ComputerNotice { key = key, now = now_b, find = find, on_enable = if view then view.on_computer_enable else nil }
				elseif line == "error" then
					return Rows.Error { key = key, now = now_b, find = find, on_sign_in = if view then view.on_sign_in else nil }
				end
				return line_row(nil, now_b, key, find)
			end, { w_full = true, min_w = 0 })
		end
		if b.kind == "sent" then
			return Threads.Sent {
				id = `sent-{b.id}`,
				now = function(): any
					return brow:get()
				end,
				threads = if view then view.threads else nil,
			}
		end
		if b.kind == "native_route" then
			return Threads.Delegate { id = `native-{b.id}`, title = (b :: any).title, route = (b :: any).route, native = true, threads = if view then view.threads else nil }
		end
		-- Its words: the draft's while this is the text being written.
		local function words(): string
			local n = now()
			if n.streaming and draft then
				local d = draft:get()
				if d.id == m.id and d.part == b.id and d.part_text then
					return d.part_text
				end
			end
			return brow:get().text or ""
		end
		local streaming = now().streaming == true
		return Markdown {
			text = words,
			key = if streaming then `reply:{m.id}:{b.id}` else nil,
			veil = streaming,
			veil_seed = ui.now() - opened_at < 300,
			track = track(m.id),
			window = if view
				then {
					key = `{m.id}:{b.id}`,
					view = view.view,
					offset = view.offset,
					live = function(): boolean
						return now().streaming == true
					end,
					at_end = view.at_end,
					row = view.row,
				}
				else nil,
			pictures = if view then view.pictures else nil,
			open = if view then view.open else nil,
			run_code = if view then view.run_code else nil,
			file_link = if view then view.file_link else nil,
			link_menu = if view then view.link_menu else nil,
			link_chip = if view then view.link_chip else nil,
			file_cards = if view then view.file_cards else nil,
			mentions = if view then view.mentions else nil,
			find = if view and view.find then view.find(`{m.id}:{b.id}`) else nil,
			wash = if view then view.wash else nil,
			group = `reply:{m.id}`,
			visuals = {
				id = `{m.id}:{b.id}`,
				live = function(): boolean
					return now().streaming == true
				end,
				on_send = if view and view.on_visual_send
					then function(text: string): boolean
						return view.on_visual_send(text, "")
					end
					else nil,
				hold = if view then view.hold else nil,
			},
		}
	end
	local function block(b: Block, brow: State<Block>): Node
		local folds = if view then view.folds else nil
		local any = if view then view.folds_any else nil
		if not (folds and any and b.kind == "tools") then
			return made(b, brow)
		end
		local limit = if view and view.threads then view.threads.limit else nil
		local plan = if view then view.plan_lookup else nil
		local gone = ui.computed(function(): boolean
			if not any() then
				return false
			end
			local tools = brow:get().tools or {}
			if not Mentions.cards_only(tools) then
				return false
			end
			if plan and plan() ~= nil then
				for _, t in tools do
					if t.kind == "delegate" then
						return false
					end
				end
			end
			return Mentions.folded(tools, folds, limit)
		end)
		local tucked = ui.use_state(gone:peek())
		local waiting: (() -> ())? = nil
		ui.effect(function()
			local now_gone = gone:get()
			if waiting then
				waiting()
				waiting = nil
			end
			if not now_gone then
				tucked:set(false)
				return
			end
			waiting = ui.after(Mentions.FOLD_MS, function()
				waiting = nil
				tucked:set(true)
			end)
		end)
		return ui.column {
			w_full = true,
			min_w = 0,
			hidden = function(): boolean
				return tucked:get()
			end,
			made(b, brow),
		}
	end
	local function key(b: Block): string
		return b.id
	end
	if aside and not view then
		list = function(): { Block }
			local _ = now().runs
			return aside_blocks(m.id)
		end
	end
	if not view or (not aside and not sub_key and #(m.blocks or {}) <= LONG_REPLY and not m.streaming) then
		return ui.each(ui.computed(list), function(b: Block, _i: number, brow: State<Block>): Node
			return block(b, brow)
		end, { key = key, w_full = true, gap = "$space.3" })
	end
	local w = view :: View
	local starts: { [string]: boolean } = {}
	local function starts_run(id: string): boolean
		local yes = starts[id]
		if yes == nil then
			local h = 0
			for i = 1, #id do
				h = (h * 31 + string.byte(id, i)) % 1000003
			end
			yes = h % RUN == 0
			starts[id] = yes
		end
		return yes
	end
	type Run = { key: string, blocks: { Block }?, guess: number?, sum: string?, n: number? }
	local made: { [string]: Run } = {}
	local fetched: { [string]: { sum: string?, blocks: { Block } } } = {}
	local function blocks_in(run: Run): { Block }
		if run.blocks ~= nil then
			return run.blocks :: { Block }
		end
		local got = fetched[run.key]
		if got == nil or got.sum ~= run.sum then
			got = { sum = run.sum, blocks = run_blocks(m.id, run.key) }
			fetched[run.key] = got
		end
		return got.blocks
	end
	local function guess_of(run: Run): number
		return run.guess or guess_run(run.blocks or {})
	end
	local reach: { [string]: boolean } = {}
	local runs = ui.computed(function(): { Run }
		local out: { Run } = {}
		local now_made: { [string]: Run } = {}
		if aside then
			for _, r in now().runs or {} do
				local was = made[r.key]
				local run = if was and was.sum == r.sum and was.n == r.n
					then was
					else { key = r.key, guess = r.guess, sum = r.sum, n = r.n }
				table.insert(out, run)
				now_made[r.key] = run
			end
		end
		local all = if aside then {} else list()
		local function take(from: number, to: number)
			local first = all[from].id
			local was = made[first]
			local same = was ~= nil and #was.blocks == to - from + 1
			if same then
				for i = from, to do
					if (was :: Run).blocks[i - from + 1] ~= all[i] then
						same = false
						break
					end
				end
			end
			local run = if same then was :: Run else { key = first, blocks = table.move(all, from, to, 1, {}) }
			table.insert(out, run)
			now_made[first] = run
		end
		local from = 1
		for i = 2, if aside then 0 else #all do
			if i - from >= RUN_MOST or starts_run(all[i].id) then
				take(from, i - 1)
				from = i
			end
		end
		if not aside and #all >= from then
			take(from, #all)
		end
		made = now_made
		reach = {}
		local fill_end = not sub_key or (w.at_end ~= nil and w.at_end:peek() == true)
		if fill_end then
			local list_el = w.view:peek()
			local opening = (if list_el and list_el.height and list_el.height > 0 then list_el.height else OPENING_VIEW) + RUN_OVERSCAN
			local h = 0
			for i = #out, 1, -1 do
				if h > opening then
					break
				end
				reach[out[i].key] = true
				local rk = if sub_key then `{m.id}:sub:{out[i].key}` else `{m.id}:{out[i].key}`
				h += RUN_HEIGHTS.get(rk) or guess_of(out[i])
			end
		end
		return out
	end)
	local found = if w.find then w.find("") else nil
	local function current_key(): string?
		local c = if found then found.current() else nil
		return if c then c.key else nil
	end
	local judges: { [string]: () -> () } = {}
	ui.effect(function()
		current_key()
		local _ = now().streaming
		for _, judge in judges do
			judge()
		end
	end)
	return ui.each(runs, function(run: Run, _i: number, row: State<any>): Node
		local k = if sub_key then `{m.id}:sub:{run.key}` else `{m.id}:{run.key}`
		local was_near = RUN_NEAR.get(k)
		local near = ui.use_state(was_near == true or reach[run.key] == true)
		local held = ui.use_state(RUN_HEIGHTS.get(k) or guess_of(run))
		local r = ui.ref()
		local returning = false
		local seen: boolean? = nil
		local flips = 0
		local flip_reset = false
		local latched = ui.use_state(false)
		local latched_off, latched_vw, latched_vh = 0, 0, 0
		local viewport_moved = false
		local function judge()
			if seen == nil then
				return
			end
			local all = runs:peek()
			local live = now().streaming == true and #all > 0 and all[#all].key == run.key
			local c = current_key()
			local holds = false
			if c and aside and string.sub(c, 1, #m.id + 1) == `{m.id}:` then
				local ok, at = pcall(ui.call_sync, "chat.reply_run_of", { id = m.id, block = string.sub(c, #m.id + 2) })
				holds = ok and at == run.key
			elseif c and not aside then
				for _, b in row:peek().blocks do
					if c == `{m.id}:{b.id}` then
						holds = true
						break
					end
				end
			end
			local raw_shows = live or holds or seen :: boolean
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
			if RUN_NEAR.get(k) ~= shows then
				RUN_NEAR.set(k, shows)
			end
			if near:peek() ~= shows then
				returning = shows
				near:set(shows)
			end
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
		local Blocks = ui.component(function(_: {}): Node
			if aside then
				return blocks_of(function(): { Block }
					return blocks_in(row:get())
				end, m, now, draft, view, false, nil, run.key)
			end
			return ui.each(ui.computed(function(): { Block }
				return row:get().blocks
			end), function(b: Block, _j: number, brow: State<Block>): Node
				return block(b, brow)
			end, { key = key, w_full = true, gap = "$space.3" })
		end)
		judges[run.key] = judge
		ui.on_cleanup(function()
			if judges[run.key] == judge then
				judges[run.key] = nil
			end
		end)
		return ui.div {
			ref = r,
			w_full = true,
			min_w = 0,
			visible_margin = RUN_OVERSCAN,
			on_visible = function(visible: boolean)
				if seen == nil and not visible and near:peek() then
					seen = false
					return
				end
				seen = visible
				judge()
			end,
			on_resize = function(size: { w: number, h: number })
				local before = held:peek()
				local back = returning
				returning = false
				local last_height = RUN_HEIGHTS.get(k)
				if last_height == nil or math.abs(size.h - last_height) >= 0.5 then
					RUN_HEIGHTS.set(k, size.h)
				end
				if math.abs(size.h - before) < 0.5 then
					return
				end
				held:set(size.h)
				if aside or not back or (w.at_end and w.at_end:peek()) then
					return
				end
				local el, list_el = r:peek(), w.view:peek()
				local outer = if w.row then w.row:peek() else nil
				local row_above = outer ~= nil
					and list_el ~= nil
					and outer.y ~= nil
					and outer.height ~= nil
					and list_el.y ~= nil
					and (outer.y :: number) + (outer.height :: number) <= (list_el.y :: number)
				if el and list_el and el.y and list_el.y and (el.y :: number) < (list_el.y :: number) and not row_above then
					w.offset:set(math.max(0, w.offset:peek() + size.h - before))
				end
			end,
			min_h = function(): number
				return if near:get() then 0 else held:get()
			end,
			ui.show(near, Blocks {}),
		}
	end, {
		key = function(run: Run): string
			return run.key
		end,
		w_full = true,
		gap = "$space.3",
	})
end

local function reply(
	m: Message,
	row: State<Message>,
	draft: State<Draft>?,
	hovered: () -> boolean,
	compact: (() -> boolean)?,
	view: View?
): Node
	local function now(): Message
		return row:get()
	end
	local function text(): string
		local n = now()
		if n.streaming and draft then
			local d = draft:get()
			if d.id == m.id then
				return d.text
			end
		end
		return n.text
	end
	local mentions = if view then view.mentions else nil
	if view and mentions then
		local mentioned = ui.computed(function(): { [string]: boolean }
			local n = now()
			if n.streaming then
				return {}
			end
			return Mentions.mentioned(Mentions.text_of(n), mentions)
		end)
		view = table.clone(view)
		;(view :: View).folds = function(ref: string): boolean
			return mentioned:get()[ref] == true
		end
		;(view :: View).folds_any = function(): boolean
			return next(mentioned:get()) ~= nil
		end
	end
	return ui.column {
		role = "article",
		label = locale.t("ds.transcript.reply"),
		hook = "chat.message.reply",
		class = "message message-assistant",
		provide = { message = m.id },
		w_full = true,
		gap = "$space.3",
		if m.runs ~= nil or (m.blocks ~= nil and m.streaming)
			then ui.presence(function(): string
				local n = now()
				if compact and compact() and n.compact then
					return "compact"
				end
				return if n.runs ~= nil then "runs" else "blocks"
			end, function(kind: string): Node
				return blocks_of(function(): { Block }
					local n = now()
					if kind == "compact" then
						return n.compact or {}
					end
					return n.blocks or {}
				end, m, now, draft, view, kind == "runs", true)
			end, { w_full = true, min_w = 0 })
			elseif m.blocks ~= nil
			then blocks_of(function(): { Block }
				local n = now()
				if compact and compact() and n.compact then
					return n.compact
				end
				return n.blocks or {}
			end, m, now, draft, view, nil, true)
			else ui.show(
			function()
				local tools = now().tools
				return tools ~= nil and #tools > 0
			end,
			Activity {
				key = m.id,
				open_subagent = if view then view.open_subagent else nil,
				threads = if view then view.threads else nil,
				agent = if view and view.threads then view.threads.agent else nil,
				plan = if view then view.plan_lookup else nil,
				folds = if view then view.folds else nil,
				pictures = if view then view.shown_pictures else nil,
				thought = thought_of(m, now, draft),
				tools = function()
					return now().tools or {}
				end,
				live = function()
					return now().streaming == true and text() == ""
				end,
				worked = function()
					return now().worked
				end,
			}
		),
		if m.blocks ~= nil or m.runs ~= nil then nil else Markdown {
			text = text,
			key = if row:peek().streaming == true then `reply:{m.id}` else nil,
			veil = row:peek().streaming == true,
			veil_seed = ui.now() - opened_at < 300,
			pictures = if view then view.pictures else nil,
			open = if view then view.open else nil,
			run_code = if view then view.run_code else nil,
			file_link = if view then view.file_link else nil,
			link_menu = if view then view.link_menu else nil,
			link_chip = if view then view.link_chip else nil,
			file_cards = if view then view.file_cards else nil,
			mentions = if view then view.mentions else nil,
			find = if view and view.find then view.find(`{m.id}:r`) else nil,
			wash = if view then view.wash else nil,
			group = `reply:{m.id}`,
			track = track(m.id),
		},
		ui.overlay {
			w_full = true,
			h = LANE,
			mt = ui.raw(-12, "the lane sits under the text, not a block gap below it"),
			ui.presence(function()
				if not now().streaming then
					return nil
				end
				local said = view and view.turn_state and view.turn_state(now(), false)
				return if said then "said" else "working"
			end, function(kind: string)
				if kind == "said" then
					return ui.column {
						mt = ui.raw(8, "the block gap less the indicator's own line spacing"),
						turn_line(function(): TurnLine?
							return view and view.turn_state and view.turn_state(now(), false)
						end),
					}
				end
				return ui.column {
					mt = ui.raw(8, "the block gap less the indicator's own line spacing"),
					Working {
						since = function(): number
							local m = now()
							return m.turn_from or m.started or ui.now() / 1000
						end,
						doing = function(): string?
							return doing_of(now())
						end,
						says = if view and view.working then view.working.says else nil,
						rate = if view and view.working then view.working.rate else nil,
						tokens = if view and view.working then view.working.tokens else nil,
						seed = seed_of(m.id),
					},
				}
			end, { exit = { opacity = 0, duration = 160 } }),
			strip(m, row, hovered, if view then view.actions else nil),
		},
	}
end

local PAST_END = 1e9
local GLIDE_MS = 380
local GLIDE_CLEAR = 1
-- How long a pressed control is held: the layouts its change runs, a frame or three.
local HOLD_MS = 60
local LANDING_MS = 2000
local GO_MS = 500
local function to_end(list: Ref, offset: State<number>, rows: number)
	local el = list:peek()
	if el and rows > 0 then
		el:scroll_to_row(rows, { align = "end" })
	end
	offset:set(PAST_END)
end
local SENT = ui.state("transcript_sent_here", {} :: { [string]: boolean })
local function sent_here(id: string): boolean
	return SENT:get()[id] == true
end
local function mark_sent(id: string)
	if SENT:peek()[id] then
		return
	end
	local all = table.clone(SENT:peek())
	all[id] = true
	SENT:set(all)
end
local shown: (() -> ())? = nil
local sending: ((push: () -> (), landing: string?) -> ())? = nil
local named_shown: { [string]: () -> () } = {}
local named_sending: { [string]: (push: () -> (), landing: string?) -> () } = {}
-- (Made with the switch row's, below.)
local harness_side: (catalog: any, id: string) -> (string, Mark.Name?)

local function Transcript(props: Props): Node
	opened_at = ui.now()
	local messages = props.messages
	local threads = props.threads
	local placed = if threads and threads.plan
		then ui.computed(function(): Threads.Placed?
			local c = (threads.plan :: any)()
			return if c then Threads.place_plans(messages:get(), c) else nil
		end)
		else nil
	local plan_call = if placed
		then function(): string?
			local p = placed:get()
			return if p then p.live else nil
		end
		else nil
	local function plan_closed(): { [string]: any }
		local p = if placed then placed:get() else nil
		return if p then p.closed else {}
	end
	local function plan_lookup(): any
		local p = if placed then placed:get() else nil
		return if p then p.lookup else nil
	end
	-- (Its own kept states, by its name: a side chat's beside the chat
	-- page's never shares the chat page's glide, runway or hover.)
	local kept = if props.name then `.{props.name}` else ""
	local function foot(): number
		return if props.foot then props.foot() else 0
	end
	local function fades(): { number }
		return { 24, math.max(24, foot()) + (props.fade_lead or 0) }
	end
	local offset = props.offset or ui.state(`transcript_offset{kept}`, 0)
	local list = props.ref or ui.ref()
	local at_end = ui.state(`transcript_at_end{kept}`, true)
	-- A find's: each text's marks, and its current match brought into view
	-- (its message scrolled to, if it's away; then the block holding it).
	-- (A tool's file as a link's target, read by the same resolver: absolute as `file://`, a Windows
	-- host's drive path as `file:///C:/`, relative as a mention. Off a Unix path, `\` is a
	-- Windows host's separator: `C:\x\y.rs`, `src\y.rs`.)
	local function file_target(path: string): string
		local unix = string.sub(path, 1, 1) == "/"
		local slashed = if unix then path else (string.gsub(path, "\\", "/"))
		local encoded = string.gsub(slashed, "[^%w%-%._~/]", function(c: string): string
			return string.format("%%%02X", string.byte(c))
		end)
		return if unix then "file://" .. encoded elseif string.match(slashed, "^%a:/") then "file:///" .. encoded else "zeron-file:" .. encoded
	end
	local open_link, file_link = props.open_link, props.file_link
	local tool_open = if open_link and file_link
		then function(path: string, at: { line: number, end_line: number? }?)
			local place = if at and at.end_line then `#L{at.line}-L{at.end_line}` elseif at then `#L{at.line}` else ""
			open_link(file_target(path) .. place)
		end
		else nil
	local tool_opens = if open_link and file_link
		then function(path: string): boolean
			return file_link(file_target(path))
		end
		else nil
	local function chat_mark(chat: string): string?
		local c = if props.chat_of then props.chat_of(chat) else nil
		return if c then c.mark else nil
	end
	local mentions = if threads
		then Mentions.resolver { threads = threads, chat_of = props.chat_of, open_subagent = props.on_open_subagent }
		else nil
	local find_for: ((key: string) -> any)? = nil
	local find = props.find
	if find then
		local f = find :: TranscriptFind
		local function reveal(block: Ref)
			local el, view = block:peek(), list:peek()
			if not el or not view or el.y == nil or view.y == nil or el.height == nil or view.height == nil then
				return
			end
			local top, h = view.y :: number, view.height :: number
			local y, bh = el.y :: number, el.height :: number
			local foot = if props.foot then props.foot() else 0
			if y >= top + 8 and y + math.min(bh, 120) <= top + h - foot - 8 then
				return
			end
			offset:set(math.max(0, offset:peek() + (y - top) - h / 3))
		end
		find_for = function(key: string): any
			-- (The plan card's own words land with the card's step, not by a reveal from before its row is laid out.)
			local shown = if string.sub(key, 1, 10) == "plan-card:" then nil else reveal
			return { key = key, query = f.query, current = f.current, reveal = shown }
		end
	end
	local card = ui.computed(function(): any
		return if plan_call and plan_call() and threads and threads.plan then (threads.plan :: any)() else nil
	end)
	local plan_ref = ui.ref()
	local step_refs: { [string]: Ref } = {}
	local land_on_step: ((step: string) -> ())? = nil
	local function plan_card(): any
		return card:get()
	end
	local handbacks = ui.computed(function(): { [string]: Threads.Handback }
		local p = plan_lookup()
		return if p then Threads.step_handbacks(messages:get(), p) else {}
	end)
	local function step_back(x: Message): boolean
		local p = plan_lookup()
		return p ~= nil and Threads.step_back(x, p, if props.sent_from then props.sent_from() else nil)
	end
	local function said_of(x: Message): string
		return if x.steps and #x.steps > 0 then Threads.handback_text(x.text or "") else x.text or ""
	end
	local function plan_body(text: string, key: string?): Node
		return Markdown {
			text = text,
			small = true,
			ink = "$text.secondary",
			breaks = true,
			open = props.open_link,
			chat_mark = chat_mark,
			link_menu = props.link_menu,
			find = if find_for and key then find_for(key) else nil,
		}
	end
	local function tandem_named(side: Tandem.Side?): Tandem.Named
		local catalog = if props.catalog then props.catalog() else nil
		local harness = side and side.harness
		local model = side and side.model
		local label: string?, mark: Mark.Name? = nil, nil
		if harness and harness ~= "" then
			label, mark = harness_side(catalog, harness)
		end
		if model and model ~= "" then
			local bare = string.match(model, "^[^/]+/(.+)$") or model
			label = bare
			for _, c in (catalog and catalog.models) or {} do
				if (harness == nil or c.harness == nil or c.harness == harness) and (string.match(c.value, "^[^/]+/(.+)$") or c.value) == bare then
					label = c.label or bare
					break
				end
			end
		end
		return { name = label or "?", mark = mark }
	end
	local plan_found = if find
		then function(key: string): boolean
			local c = (find :: TranscriptFind).current()
			return c ~= nil and c.key == key
		end
		else nil
	-- The chat shown (`session`): the one it's made for, then each shown in
	-- it (`fresh`).
	local showing: string? = if props.session then props.session:peek() else nil
	local function was_at_end_of(id: string?): boolean
		local given: any = props.was_at_end
		if type(given) == "function" then
			local said = if id ~= nil then given(id) else nil
			return if said ~= nil then said else at_end:peek()
		end
		return if given ~= nil then given else at_end:peek()
	end
	local was_at_end = was_at_end_of(showing)
	local restoring = props.keep ~= nil and props.keep:peek() ~= nil and not was_at_end
	at_end:set(not restoring)
	local placing = ui.use_state(restoring)
	local here: { id: string, dy: number, index: number }? = nil
	local waiting: Anchor? = nil
	local writing = ui.computed(function(): boolean
		local n = messages:len()
		local last = if n > 0 then messages:at(n) else nil
		return last ~= nil and last.streaming == true
	end)
	local count = ui.computed(function(): number
		return messages:len()
	end)
	-- (The wait is held a moment after the session lets it go: its row can come a publish later.)
	local waits_live = false
	local wait_last: any = nil
	local wait_since = ui.now()
	local wait_held = ui.use_state(false)
	local handed = ui.use_state(false)
	local handoffs: { [string]: Compaction.Handoff } = {}
	local function session_wait(): any
		return if props.compaction_wait then props.compaction_wait() else nil
	end
	ui.effect(function()
		local w = session_wait()
		if w then
			if not waits_live then
				waits_live = true
				wait_last = nil
				table.clear(handoffs)
				handed:set(false)
				wait_held:set(false)
			end
			if w.phase == "compacting" and (not wait_last or wait_last.phase ~= "compacting") then
				wait_since = w.since or ui.now()
			end
			wait_last = w
		elseif waits_live then
			waits_live = false
			wait_held:set(true)
		end
	end)
	-- (Its own effect: the one above runs again as the session says anything, which would end this timer.)
	ui.effect(function()
		if not wait_held:get() then
			return
		end
		ui.after(WAIT_GRACE_MS, function()
			-- (A row landed out of view isn't built: shown later, it is settled.)
			table.clear(handoffs)
			wait_held:set(false)
		end)
	end)
	local function trailing_wait(): any
		if handed:get() then
			return nil
		end
		local w = session_wait()
		if w then
			return w
		end
		return if wait_held:get() then wait_last else nil
	end
	local compaction_wait = if props.compaction_wait then trailing_wait else nil
	local function wait_since_of(): number
		return wait_since
	end
	-- (The room at its foot as a glide began, held until its prompt is in: a composer shrinking meanwhile, a steered row leaving its queue, would bring the list back to its end, to follow the new rows there.)
	local foot_held = ui.use_state(0)
	-- The foot's room falling (the composer's pill row folds as a thread ends, just before its row lands here) eases off at the end: in a step, the view dropped by it under the row's own opening.
	local foot_now = foot()
	local foot_easing = ui.use_state(0)
	local foot_eases = 0
	ui.effect(function()
		local f = foot()
		local was = foot_now
		foot_now = f
		if f >= was or not at_end:peek() or motion.reduced_now() then
			return
		end
		foot_eases += 1
		local turn = foot_eases
		local from = math.max(was, foot_easing:peek())
		foot_easing:set(from)
		anime.animate(foot_easing, { value = { from, f }, duration = PEER_ROOM_MS, ease = LAND_EASE })
		ui.after(PEER_ROOM_MS + 20, function()
			if turn == foot_eases then
				foot_easing:set(0)
			end
		end)
	end)
	-- A prompt the host adds at the end on its own (a queued message, as a turn or a compaction ends) lands in place.
	local landing: { id: string, at: number }? = nil
	local arrived: { [string]: number } = {}
	local tail: string? = nil
	local tail_read = false
	local function hand_to(x: any)
		if not x or x.role ~= "system" or x.line ~= "compaction" or handoffs[x.id] then
			return
		end
		local xid = x.id
		handoffs[xid] = {
			phase = wait_last.phase,
			since = wait_since,
			held = function(): boolean
				return session_wait() and true or false
			end,
			landed = function()
				handoffs[xid] = nil
			end,
		}
		handed:set(true)
	end
	-- (A compaction inside a prompt's turn lands above that prompt, the tail as it was.)
	local over: string? = nil
	local function over_prompts(at: number?): any
		for i = at or 0, 1, -1 do
			local x = messages:at(i)
			if not x or (x.role ~= "user" and x.role ~= "wake") then
				return x
			end
		end
		return nil
	end
	ui.effect(function()
		local n = count:get()
		local last = if n > 0 then messages:at(n) else nil
		local id = if last then last.id else nil
		local waits = wait_last and (waits_live or wait_held:peek())
		if tail_read and waits then
			local x = over_prompts(if tail then messages:index_of("id", tail) else nil)
			if x and x.id ~= over then
				hand_to(x)
			end
		end
		local x = over_prompts(n)
		over = if x then x.id else nil
		if tail_read and id == tail then
			return
		end
		local was, first = tail, not tail_read
		tail, tail_read = id, true
		if not first and was and waits then
			for i = (messages:index_of("id", was) or n) + 1, n do
				hand_to(messages:at(i))
			end
		end
		if not first and was and last and last.from_chat ~= nil then
			local at = messages:index_of("id", was)
			if at and at < n then
				arrived[id :: string] = ui.now()
				Pills.arrivals:set(Pills.arrivals:peek() + 1)
			end
		end
		if first or not last or not was or last.role ~= "user" or SENT:peek()[id] or not at_end:peek() or motion.reduced_now() then
			return
		end
		local at = messages:index_of("id", was)
		if at and at < n then
			landing = { id = id :: string, at = ui.now() }
		end
	end)

	local sizes: { [string]: number } = {}
	local known, seen_n = 0, 0
	local sized = ui.state(`transcript_sized{kept}`, 0)
	local function size_row(id: string, h: number)
		local was = sizes[id]
		if was ~= nil and math.abs(was - h) < 0.5 then
			return
		end
		if was then
			known += h - was
		else
			known += h
			seen_n += 1
		end
		sizes[id] = h
		sized:set(sized:peek() + 1)
	end
	local function extent(): number
		sized:get()
		return known + math.max(0, count:get() - seen_n) * ESTIMATE
	end

	local pin = ui.state(`transcript_pin{kept}`, { id = "", h = 0 })
	local runways: { [string]: { need: () -> number, own: () -> number, outer_h: () -> number } } = {}
	local tops: { [string]: Ref } = {}
	local rows: { [string]: { outer: Ref, inner: Ref, index: State<number>, m: Message, state: State<Message> } } = {}

	local function switch_above_index(prompt_idx: number): Message?
		if prompt_idx <= 1 then
			return nil
		end
		local prev = messages:at(prompt_idx - 1)
		if prev and prev.role == "switch" then
			return prev
		end
		return nil
	end
	local function switch_height_above(prompt_idx: number): number
		sized:get()
		local sw = switch_above_index(prompt_idx)
		if not sw then
			return 0
		end
		local mounted = rows[sw.id]
		if mounted and mounted.outer.height and mounted.outer.height > 0 then
			return mounted.outer.height
		end
		return sizes[sw.id] or 0
	end
	local function anchor_id_for(prompt_id: string): string
		local idx = messages:index_of("id", prompt_id)
		if idx then
			local sw = switch_above_index(idx)
			if sw then
				return sw.id
			end
		end
		return prompt_id
	end

	local function show_end()
		waiting = nil
		to_end(list, offset, count:peek())
	end
	if props.name then
		named_shown[props.name] = show_end
	else
		shown = show_end
	end
	local held = ui.state(`transcript_held{kept}`, { id = "", h = 0 })
	local gliding = ui.state(`transcript_gliding{kept}`, false)
	local glide: any = nil
	local freeze_at: number? = nil
	local freeze_budget = 0
	ui.effect(function()
		if not gliding:get() then
			return
		end
		local pin_off = freeze_at
		if pin_off == nil or freeze_budget <= 0 then
			return
		end
		local cur = offset:get()
		if cur > pin_off + 0.5 then
			freeze_budget -= 1
			offset:set(pin_off)
		end
	end)
	local glides = 0
	local shown_turn = 0
	local wheeled_at = -math.huge
	local glide_from: (push: () -> (), from: number, last: Message, r: any, landing: string?) -> ()
	local function send_here(push: () -> (), landing: string?)
		waiting = nil
		local n = count:peek()
		local from = offset:peek()
		local last = if n > 0 then messages:at(n) else nil
		local r = last and runways[last.id]
		if not at_end:peek() or not r or not last then
			push()
			to_end(list, offset, count:peek())
			return
		end
		if from < PAST_END / 2 then
			glide_from(push, from, last, r, landing)
			return
		end
		if glide then
			glide:pause()
			glide = nil
		end
		glides += 1
		local turn = glides
		local view = shown_turn
		gliding:set(true)
		local el = list:peek()
		if el then
			el:scroll_to_row(n, { align = "end" })
		end
		local tries = 0
		local function resolve_offset()
			if shown_turn ~= view then
				push()
				return
			end
			if glides ~= turn then
				return
			end
			local real = offset:peek()
			if real < PAST_END / 2 then
				glide_from(push, real, last :: Message, r, landing)
				return
			end
			tries += 1
			if tries >= 2 then
				local list_el = list:peek()
				local last_row = rows[(last :: Message).id]
				local last_el = last_row and last_row.outer:peek()
				if list_el and last_el and list_el.y ~= nil and list_el.height ~= nil and last_el.y ~= nil and last_el.height ~= nil then
					if (last_el.y :: number) + (last_el.height :: number) <= (list_el.y :: number) + (list_el.height :: number) + 1 then
						glide_from(push, 0, last :: Message, r, landing)
						return
					end
				end
			end
			if tries >= 6 then
				gliding:set(false)
				push()
				to_end(list, offset, count:peek())
				return
			end
			local list_now = list:peek()
			if list_now then
				list_now:scroll_to_row(count:peek(), { align = "end" })
			end
			ui.after(16, resolve_offset)
		end
		ui.after(16, resolve_offset)
	end
	if props.name then
		named_sending[props.name] = send_here
	else
		sending = send_here
	end
	glide_from = function(push: () -> (), from: number, last: Message, r: any, landing: string?)
		if glide then
			glide:pause()
			glide = nil
		end
		glides += 1
		local turn = glides
		local view = shown_turn
		local base_h = math.max(r.need(), r.outer_h())
		local start = math.max(0, from - GLIDE_CLEAR)
		-- (No pull-back armed here: this view's list has shown a jump to its
		-- end by the time `freeze_at` could take it back, a flicker; a short
		-- chat's send lands at once instead, see `glide_start`.)
		ui.batch(function()
			gliding:set(true)
			held:set { id = last.id, h = base_h }
			foot_held:set(foot())
			offset:set(start)
		end)
		local function let_go()
			if shown_turn ~= view or glides ~= turn then
				return
			end
			freeze_at = nil
			freeze_budget = 0
			ui.batch(function()
				held:set { id = "", h = 0 }
				foot_held:set(0)
				gliding:set(false)
			end)
			to_end(list, offset, count:peek())
		end
		local function rise(prompt: Message?)
			if not prompt then
				let_go()
				return
			end
			local prompt_id = prompt.id
			local rise_tries = 0
			local function start_rise()
				if shown_turn ~= view or glides ~= turn then
					return
				end
				local anchor_id = anchor_id_for(prompt_id)
				local row_el = tops[anchor_id] and tops[anchor_id]:peek()
				local list_el = list:peek()
				if not row_el or not list_el or row_el.y == nil or list_el.y == nil then
					rise_tries += 1
					-- (Its list gone, this view was left for another chat's:
					-- no waiting on a layout that won't come.)
					if not list_el or rise_tries >= 15 then
						let_go()
					else
						ui.after(16, start_rise)
					end
					return
				end
				freeze_at = nil
				freeze_budget = 0
				local cur_off = offset:peek()
				local target = cur_off + (row_el.y :: number) - (list_el.y :: number)
				-- From where the view is: one the list already took to its end
				-- (a short chat, whose `from == 0` can't step clear of it) has
				-- shown the prompt there, and lands (below) rather than going
				-- back down to glide.
				local glide_start = cur_off
				if target <= glide_start + 0.5 then
					local h = held:peek()
					local old = runways[h.id]
					local excess = if old then math.max(0, h.h - old.own()) else 0
					local landed_at = ui.now()
					ui.batch(function()
						held:set { id = "", h = 0 }
						gliding:set(false)
						offset:set(if old then math.max(0, target - excess) else PAST_END)
					end)
					local function verify_short()
						if shown_turn ~= view or glides ~= turn or wheeled_at >= landed_at then
							return
						end
						local a_id = anchor_id_for(prompt_id)
						local a_el = tops[a_id] and tops[a_id]:peek()
						local l_now = list:peek()
						if not a_el or not l_now or a_el.y == nil or l_now.y == nil then
							return
						end
						local delta = (a_el.y :: number) - (l_now.y :: number)
						if at_end:peek() and delta < 0 then
							return
						end
						if math.abs(delta) >= 0.5 then
							offset:set(math.max(0, offset:peek() + delta))
						end
					end
					ui.after(0, verify_short)
					ui.after(16, verify_short)
					return
				end
				glide = anime.animate(offset, {
					value = { glide_start, target },
					duration = motion.ms(GLIDE_MS),
					ease = "outQuad",
					onComplete = function()
						if shown_turn ~= view or glides ~= turn then
							return
						end
						local h = held:peek()
						local old = runways[h.id]
						local excess = if old then math.max(0, h.h - old.own()) else 0
						local live_target = offset:peek()
						local a_id = anchor_id_for(prompt_id)
						local a_el = tops[a_id] and tops[a_id]:peek()
						local l_el = list:peek()
						if a_el and l_el and a_el.y ~= nil and l_el.y ~= nil then
							local d = (a_el.y :: number) - (l_el.y :: number)
							if not (at_end:peek() and d < 0) then
								live_target = offset:peek() + d
							end
						end
						local landed_at = ui.now()
						ui.batch(function()
							held:set { id = "", h = 0 }
							gliding:set(false)
							if math.abs(offset:peek() - target) < 2 then
								offset:set(if old then math.max(0, live_target - excess) else PAST_END)
							end
						end)
						local function verify_landing()
							if shown_turn ~= view or glides ~= turn or wheeled_at >= landed_at then
								return
							end
							local cur_id = anchor_id_for(prompt_id)
							local cur_el = tops[cur_id] and tops[cur_id]:peek()
							local list_now = list:peek()
							if not cur_el or not list_now or cur_el.y == nil or list_now.y == nil then
								return
							end
							local delta = (cur_el.y :: number) - (list_now.y :: number)
							if at_end:peek() and delta < 0 then
								return
							end
							if math.abs(delta) >= 0.5 then
								offset:set(math.max(0, offset:peek() + delta))
							end
						end
						ui.after(0, verify_landing)
						ui.after(16, verify_landing)
						ui.after(48, verify_landing)
					end,
				})
			end
			ui.after(16, start_rise)
		end
		ui.after(16, function()
			if shown_turn ~= view or glides ~= turn then
				return
			end
			ui.batch(function()
				push()
				if not landing then
					local cur = offset:peek()
					offset:set(if cur >= 0.02 then cur - 0.01 else 0.01)
				end
			end)
			if landing then
				local waited = 0
				local function look()
					if shown_turn ~= view or glides ~= turn then
						return
					end
					local at = messages:index_of("id", landing)
					if at then
						foot_held:set(0)
						rise(messages:at(at))
					elseif waited >= LANDING_MS then
						let_go()
					else
						waited += 16
						ui.after(16, look)
					end
				end
				look()
				return
			end
			foot_held:set(0)
			-- The prompt sent: the newest of the person's.
			local prompt: Message? = nil
			for i = count:peek(), 1, -1 do
				local m = messages:at(i)
				if m and m.role == "user" then
					prompt = m
					break
				end
			end
			rise(prompt)
		end)
	end
	local away = ui.state(`transcript_away{kept}`, false)
	-- The way back's width, said while it shows.
	ui.effect(function()
		local shown = away:get()
		if props.on_jump_width then
			props.on_jump_width(if shown then JUMP_H else nil)
		end
	end)
	if props.on_jump_width then
		local say = props.on_jump_width
		ui.on_cleanup(function()
			say(nil)
		end)
	end
	if find then
		local f = find :: TranscriptFind
		ui.effect(function()
			local c = f.current()
			if not c then
				return
			end
			local step = string.match(c.key, "^plan%-card:(.+):%a+$")
			if step then
				local r = step_refs[step]
				local el, view = if r then r:peek() else nil, list:peek()
				if el and view and el.y ~= nil and view.y ~= nil and view.height ~= nil and el.y >= view.y and el.y < view.y + view.height - foot() then
					return
				end
				ui.after(0, function()
					if land_on_step then
						land_on_step(step)
					end
				end)
				return
			end
			local m = messages:at(c.row)
			local row = if m then rows[m.id] else nil
			if row and row.outer:peek() then
				return
			end
			ui.after(0, function()
				local el = list:peek()
				if el then
					el:scroll_to_row(c.row, { align = "center" })
				end
			end)
		end)
	end
	-- A pressed control kept where it is on screen while what the press changed is laid out (`within`: what holds it, once it's gone itself).
	local holding: { of: Ref, y: number, within: Ref, top: number, grows: boolean, offset: number, undone: boolean }? = nil
	-- Room under the last row, for a held control that what's left under it no longer reaches the foot.
	local room_under = ui.use_state({ id = "", h = 0 })
	local function settle_hold()
		local h = holding
		if not h or not h.grows then
			return
		end
		local el, at = h.of:peek(), h.y
		if not el then
			el, at = h.within:peek(), h.top
		end
		if not el or el.y == nil then
			return
		end
		local off = (el.y :: number) - at
		-- (Off the end by a point until a layout has seen it: put back before, the list goes on following it.)
		if math.abs(off) >= 0.5 and not (at_end:peek() and math.abs(off) <= GLIDE_CLEAR) then
			h.offset = math.max(0, offset:peek() + off)
			offset:set(h.offset)
		end
	end
	-- (A list brings what takes the focus clear of its edges, once its `on_focus` is heard: out from under the pointer, a click lost. Undone before a frame shows it.)
	ui.effect(function()
		local now, h = offset:get(), holding
		if not h or h.undone or now == h.offset then
			return
		end
		if now > h.offset and at_end:peek() then
			h.offset = now
		else
			h.undone = true
			offset:set(h.offset)
		end
	end)
	local function own_height(id: string): number
		local r = runways[id]
		return if r then r.own() + TAIL + math.max(foot(), foot_held:peek(), foot_easing:peek()) else 0
	end
	local function fit_room()
		local r, view = room_under:peek(), list:peek()
		if r.id == "" or not view or view.y == nil then
			return
		end
		local row = rows[r.id] and rows[r.id].outer:peek()
		local h = if row and row.y ~= nil then (view.y :: number) + (view.height or 0) - (row.y :: number) else 0
		if h < r.h - 0.5 then
			room_under:set(if h > own_height(r.id) then { id = r.id, h = h } else { id = "", h = 0 })
		end
	end
	local returning: { id: string, dy: number }? = nil
	local function hold_on(at: { id: string, dy: number }): boolean
		local r = rows[at.id]
		local row_el = r and r.outer:peek()
		local list_el = list:peek()
		if not row_el or not list_el or row_el.y == nil or list_el.y == nil then
			return false
		end
		local off = ((row_el.y :: number) - (list_el.y :: number)) - at.dy
		if math.abs(off) >= 0.5 then
			offset:set(math.max(0, offset:peek() + off))
		end
		return true
	end
	local function put_back(id: string): boolean
		local back = returning
		if not back or back.id ~= id then
			return false
		end
		return hold_on(back)
	end
	local function go_back(at: Anchor): boolean
		local index = messages:index_of("id", at.id)
		local el = list:peek()
		if not index or not el then
			return false
		end
		if not el.height or el.height <= 0 then
			waiting = { id = at.id, dy = at.dy }
			return true
		end
		here = { id = at.id, dy = at.dy, index = index }
		el:scroll_to_row(index, { align = "start" })
		local back = { id = at.id, dy = at.dy }
		returning = back
		local function correct()
			if returning ~= back then
				return
			end
			put_back(at.id)
		end
		ui.after(16, correct)
		ui.after(48, correct)
		ui.after(80, function()
			if returning == back then
				placing:set(false)
				returning = nil
			end
		end)
		return true
	end
	ui.effect(function()
		local target: any = waiting or here
		if not target then
			count:get()
			return
		end
		local index = messages:index_of("id", target.id)
		if not index then
			return
		end
		if waiting then
			local w = waiting :: Anchor
			waiting = nil
			go_back(w)
		elseif index ~= target.index and not at_end:peek() and not gliding:peek() then
			local at = { id = target.id, dy = target.dy }
			here = { id = target.id, dy = target.dy, index = index }
			ui.after(0, function()
				if here == nil or here.id ~= at.id or at_end:peek() or gliding:peek() then
					return
				end
				if not hold_on(at) then
					go_back(at)
				end
			end)
		end
	end)
	local hover = ui.state(`transcript_hover{kept}`, "")
	local function set_hover(id: string)
		if hover:peek() ~= id then
			trace("hover", id)
			hover:set(id)
		end
	end
	local keep = props.keep
	local function measure(): number
		local given: any = props.measure
		if type(given) == "function" then
			local follow: () -> number = given
			return follow()
		elseif type(given) == "number" then
			return given
		end
		return ui.theme.get("zeron.prose.measure") :: number
	end
	local function remember()
		if waiting then
			return
		end
		local el = list:peek()
		if not el or not el.y or not el.height or el.height <= 0 then
			return
		end
		local best: any = nil
		if not at_end:peek() then
			for id, r in rows do
				local row = r.outer:peek()
				if row and row.y and row.height and row.y + row.height > el.y and (not best or row.y < best.y) then
					best = { id = id, y = row.y, index = r.index:peek() }
				end
			end
		end
		here = if best then { id = best.id, dy = best.y - el.y, index = best.index } else nil
		if keep then
			keep:set(if best then { id = best.id, dy = best.y - el.y } else nil)
		end
	end
	local reading: { row: string, block: Ref, within: number, view: number? }? = nil
	local last_w: number? = nil
	local last_h: number? = nil
	local end_held = at_end:peek()
	ui.effect(function()
		if at_end:get() and not placing:get() then
			end_held = true
		end
	end)
	-- When a person last scrolled the list (a wheel or trackpad over its
	-- rows, heard before the list takes it): what tells their scroll from
	-- the list moving itself as rows measure.
	local going: any = nil
	local function wheeled(): boolean?
		wheeled_at = ui.now()
		holding = nil
		if going then
			going:pause()
			going = nil
		end
		-- (Taken somewhere of their own: a place still to come back to is
		-- let go.)
		waiting = nil
		if gliding:peek() then
			glides += 1
			freeze_at = nil
			freeze_budget = 0
			if glide then
				glide:pause()
				glide = nil
			end
			gliding:set(false)
		end
		return nil
	end
	local focused_at = -math.huge
	local resizing_until = 0
	local resized_at = -math.huge
	local function find_reading()
		reading = nil
		local el = list:peek()
		if not el or not el.y or not el.height or el.height <= 0 then
			return
		end
		local top = el.y :: number
		local shown: { { id: string, el: any } } = {}
		for id, r in rows do
			local row = r.outer:peek()
			if row and row.y and row.height and row.y + row.height > top and row.y < top + el.height then
				table.insert(shown, { id = id, el = row })
			end
		end
		table.sort(shown, function(a, b)
			return a.el.y < b.el.y
		end)
		local crossing: { row: string, block: Ref, at: number, row_y: number }? = nil
		for _, r in shown do
			local set = BLOCKS[r.id]
			if not set then
				if r.el.y >= top then
					reading = { row = r.id, block = rows[r.id].outer, within = 0, view = r.el.y - top }
					return
				end
			else
				local pick: Ref? = nil
				local at: number? = nil
				for b in set do
					local be = b:peek()
					if be and be.y and be.height and be.y + be.height > top then
						if be.y >= top and (not at or be.y < at) then
							pick, at = b, be.y
						elseif be.y < top and not crossing then
							crossing = { row = r.id, block = b, at = be.y, row_y = r.el.y }
						end
					end
				end
				if pick and at then
					reading = { row = r.id, block = pick, within = at - r.el.y, view = at - top }
					return
				end
			end
		end
		if crossing then
			reading = { row = crossing.row, block = crossing.block, within = crossing.at - crossing.row_y, view = crossing.at - top }
		end
	end
	local function keep_reading()
		local r = reading
		if not r or at_end:peek() then
			return
		end
		local row = rows[r.row]
		local row_el = row and row.outer:peek()
		local be = r.block:peek()
		if not row_el or not be or row_el.y == nil or be.y == nil then
			return
		end
		local within = (be.y :: number) - (row_el.y :: number)
		local d = within - r.within
		if math.abs(d) >= 0.5 then
			offset:set(math.max(0, offset:peek() + d))
		end
		r.within = within
	end
	local function rested()
		remember()
		find_reading()
		if not holding then
			fit_room()
		end
		if not at_end:peek() and not gliding:peek() and (ui.now() >= resizing_until or wheeled_at >= resized_at) then
			end_held = false
		end
		local h = held:peek()
		if h.id ~= "" and not gliding:peek() then
			local r = rows[h.id]
			local row_el = r and r.outer:peek()
			local el = list:peek()
			local away_from_view = not row_el
				or not el
				or row_el.y == nil
				or row_el.height == nil
				or el.y == nil
				or el.height == nil
				or (row_el.y :: number) + (row_el.height :: number) <= (el.y :: number)
				or (row_el.y :: number) >= (el.y :: number) + (el.height :: number)
			if away_from_view then
				held:set { id = "", h = 0 }
			end
		end
	end
	local rest = ui.debounced(offset, 150, { every = true })
	ui.after(150, rested)
	local first = true
	ui.effect(function()
		rest:get()
		if first then
			first = false
			return
		end
		rested()
	end)
	local function row_at(y: number): any
		for _, r in rows do
			local el = r.outer:peek()
			if el and el.y and el.height and y >= el.y and y < el.y + el.height then
				return r
			end
		end
		return nil
	end
	-- Who said it, for Mention's line: one name, two, or how many messages it
	-- runs across (upstream's). With an end scrolled out of reach, there's no
	-- telling how many.
	local function who(s: any): string
		local first = if s.top then row_at(s.top.y + s.top.h / 2) else nil
		local final = if s.bottom then row_at(s.bottom.y + s.bottom.h / 2) else nil
		local function name(r: any): string
			return if r.m.role == "user" then locale.s("ds.transcript.you") else r.m.model or locale.s("ds.transcript.agent")
		end
		if not first or not final then
			return locale.s("ds.transcript.several_messages")
		end
		if first == final then
			return name(first)
		end
		local span = math.abs(final.index:peek() - first.index:peek()) + 1
		if span == 2 and name(first) ~= name(final) then
			return locale.s("ds.transcript.two_names", { first = name(first), final = name(final) })
		end
		return locale.s("ds.transcript.n_messages", { n = tostring(span) })
	end
	-- What a selection quotes: from its first word (a drag begun inside a word still quotes the word).
	local function text_of(s: any): string
		local first = if s.top then row_at(s.top.y + s.top.h / 2) else nil
		local said: Message? = if first then first.state:peek() else nil
		return (if said then Quote.lead(s.text, said.text) else "") .. s.text
	end
	-- Annotations (ds/annotation_layer): the selection's pill, a comment's
	-- input, and each annotated line's badge in its row.
	local layer = AnnotationLayer.new {
		name = `transcript{kept}`,
		notes = props.annotate,
		view = list,
		who = who,
		-- (Clear of the composer, and of the way back to the end while it shows.)
		floor = function(): number
			return foot() + (if away:peek() then 46 else 8)
		end,
		holder_at = function(y: number): (string?, Ref?)
			local r = row_at(y)
			return if r then r.m.id else nil, if r then r.inner else nil
		end,
		holder = function(key: string): Ref?
			local r = rows[key]
			return if r then r.inner else nil
		end,
		scroll = function(): number
			return offset:get()
		end,
		reveal = function(a: any, over: number)
			local index = messages:index_of("id", a.key)
			local function go()
				local r = rows[a.key]
				local el, view = if r then r.inner:peek() else nil, list:peek()
				if not el or not view or el.y == nil or view.y == nil or view.height == nil then
					if index then
						local l = list:peek()
						if l then
							l:scroll_to_row(index, { align = "center" })
						end
					end
					return false
				end
				local top = (el.y :: number) + a.dy - (view.y :: number)
				local room = (view.height :: number) - foot() - 8
				if top - over < 8 then
					offset:set(math.max(0, offset:peek() + top - over - 8))
				elseif top + a.lh > room then
					offset:set(offset:peek() + top + a.lh - room)
				end
				return true
			end
			if not go() then
				ui.after(32, function()
					go()
				end)
			end
		end,
	}
	local from_page, page_at = false, 0
	local function settle()
		from_page = false
		layer.settle(text_of)
	end
	local function page_selection(s: any?)
		if s then
			from_page, page_at = true, ui.now()
			layer.offer(s)
		elseif from_page then
			from_page = false
			layer.clear()
		end
	end
	local function page_mention(text: string, who: string)
		local notes = props.annotate
		if notes and notes.mention then
			notes.mention({ text = text, who = who })
		end
	end
	local function selected_file(s: any): { any }
		local link_menu = props.link_menu
		local words = if link_menu and #s.text <= 1024 then string.match(s.text, "^[ \t\r\n`'\"(<%[]*(.-)[ \t\r\n`'\")>%].,;:]*$") else nil
		if not link_menu or not words or words == "" or string.find(words, "[ \t\r\n]") then
			return {}
		end
		return link_menu(words, true) or {}
	end
	local function offers(s: any): { any }
		local out = layer.offers(s, text_of)
		local file = selected_file(s)
		if #file > 0 then
			if #out > 0 then
				table.insert(out, { separator = true })
			end
			table.move(file, 1, #file, #out + 1, out)
		end
		return out
	end
	-- Away from the end long enough to mean it: a moment's leaving isn't,
	-- nor a send's glide (it steps off the end to rise to it again).
	local pending: (() -> ())? = nil
	ui.effect(function()
		local here = (at_end:get() and not placing:get()) or gliding:get()
		if pending then
			pending()
			pending = nil
		end
		if here then
			away:set(false)
		else
			pending = ui.after(150, function()
				pending = nil
				away:set(true)
			end)
		end
	end)

	local function row_top(id: string, above: { string }): number
		local r = rows[id]
		local row_el = r and r.outer:peek()
		local list_el = list:peek()
		if row_el and list_el and row_el.y ~= nil and list_el.y ~= nil then
			return offset:peek() + (row_el.y :: number) - (list_el.y :: number)
		end
		local at = 0
		for _, above_id in above do
			at += sizes[above_id] or ESTIMATE
		end
		return at
	end
	local go_progress = ui.use_state(0)
	local go_step: ((eased: number) -> ())? = nil
	ui.effect(function()
		local eased = go_progress:get()
		if go_step then
			go_step(eased)
		end
	end)
	local function glide_to(goal: () -> number, land: () -> ())
		if going then
			going:pause()
			going = nil
		end
		go_step = nil
		waiting = nil
		returning = nil
		placing:set(false)
		if glide then
			glide:pause()
			glide = nil
		end
		if gliding:peek() then
			ui.batch(function()
				held:set { id = "", h = 0 }
				foot_held:set(0)
				gliding:set(false)
			end)
		end
		end_held = false
		if offset:peek() >= PAST_END / 2 then
			offset:set(math.max(0, extent() - (list.height or 0)))
		end
		if motion.reduced_now() then
			land()
			return
		end
		local eased_prev = 0
		go_progress:set(0)
		go_step = function(eased: number)
			if eased <= eased_prev then
				return
			end
			local frac = if eased >= 1 then 1 else (eased - eased_prev) / (1 - eased_prev)
			eased_prev = eased
			local now = offset:peek()
			offset:set(math.max(0, now + frac * (goal() - now)))
		end
		local this: any
		this = anime.animate(go_progress, {
			value = { 0, 1 },
			duration = GO_MS,
			ease = "cubicBezier(0.42, 0, 0.58, 1)",
			onComplete = function()
				if going == this then
					going = nil
					go_step = nil
					land()
				end
			end,
		})
		going = this
	end
	local function go_to(id: string, within: (() -> any)?)
		local index = messages:index_of("id", id)
		if not index or not list:peek() then
			return
		end
		local above: { string } = {}
		for i = 1, index - 1 do
			local m = messages:at(i)
			if m then
				table.insert(above, m.id)
			end
		end
		local function goal(): number
			local top = row_top(id, above)
			local r = rows[id]
			local row_el, el = r and r.outer:peek(), within and within()
			if row_el and el and row_el.y ~= nil and el.y ~= nil then
				return math.max(0, top + (el.y :: number) - (row_el.y :: number) - LAND_GAP)
			end
			return top
		end
		-- (The part's place moves while the rows around it are first laid out: followed until it holds.)
		local function settle(left: number)
			local r = rows[id]
			if r and r.outer:peek() and within and within() then
				local to = goal()
				if math.abs(to - offset:peek()) >= 0.5 then
					offset:set(to)
				end
			end
			if within and left > 0 then
				ui.after(16, function()
					settle(left - 1)
				end)
			end
		end
		glide_to(goal, function()
			local r = rows[id]
			if r and r.outer:peek() then
				offset:set(math.max(0, goal()))
				settle(SETTLE_TRIES)
				return
			end
			local now, el = messages:index_of("id", id), list:peek()
			if now and el then
				el:scroll_to_row(now, { align = "start" })
				settle(SETTLE_TRIES)
			end
		end)
	end
	local function go_end()
		if not list:peek() then
			show_end()
			return
		end
		local view = list.height or 0
		local function goal(): number
			return math.max(0, extent() - view)
		end
		-- (From far up, the last view's worth alone: a glide across a long way would build every row on it.)
		if offset:peek() < PAST_END / 2 and goal() - offset:peek() > 2 * view then
			offset:set(goal() - view)
		end
		glide_to(goal, show_end)
	end
	local handle: Handle = {
		messages = messages,
		offset = offset,
		list = list,
		sized = sized,
		draft = props.draft,
		chat_of = props.chat_of,
		foot = foot,
		rows = function(visit: (id: string, index: number, top: number, bottom: number) -> ())
			local list_el = list:peek()
			if not list_el or list_el.y == nil then
				return
			end
			for id, r in rows do
				local el = r.outer:peek()
				if el and el.y ~= nil and el.height ~= nil then
					local top = (el.y :: number) - (list_el.y :: number)
					visit(id, r.index:peek(), top, top + (el.height :: number))
				end
			end
		end,
		go = go_to,
	}
	local function go_plan(step: string?)
		local id = if plan_call then plan_call() else nil
		if not id then
			return
		end
		for i = messages:len(), 1, -1 do
			local x = messages:at(i)
			if x and Threads.holds({ blocks = x.blocks, tools = x.tools }, id) then
				go_to(x.id, function(): any
					local r = if step then step_refs[step] else nil
					return (r or plan_ref):peek()
				end)
				return
			end
		end
	end
	land_on_step = go_plan

	local branch = props.branch
	local editing = ui.use_state(nil :: { id: string, index: number, phase: MessageEdit.Phase, at_end: boolean }?)
	local edit_text = ui.use_state("")
	local dim = ui.use_state(0)
	local fold = ui.use_state(nil :: { first: string, from: number, holds: boolean, inners: { [string]: number }, lost: number }?)
	local runway = ui.use_state(nil :: { id: string, dy: number }?)
	local fold_h = ui.use_state(0)
	local fold_o = ui.use_state(0)
	local fold_runs: { any } = {}
	local dimming: any = nil
	local function dim_to(to: number)
		if dimming then
			dimming:pause()
		end
		dimming = anime.animate(dim, { value = { dim:peek(), to }, duration = motion.ms(DIM_MS), ease = "linear" })
	end
	local function run_fold(to: number, done: (() -> ())?)
		for _, a in fold_runs do
			a:pause()
		end
		fold_runs = {}
		if motion.reduced_now() then
			fold_h:set(to)
			fold_o:set(to)
			if done then
				done()
			end
			return
		end
		local this: any
		this = anime.animate(fold_h, {
			value = { fold_h:peek(), to },
			duration = FOLD_MS,
			ease = FOLD_EASE,
			onComplete = function()
				if fold_runs[1] == this and done then
					done()
				end
			end,
		})
		fold_runs = { this, anime.animate(fold_o, { value = { fold_o:peek(), to }, duration = FOLD_FADE_MS, ease = "linear" }) }
	end
	local function fold_from(from: number, holds: boolean, done: () -> ())
		local first = messages:at(from)
		if not first then
			done()
			return
		end
		local inners, lost = {}, 0
		for id, r in rows do
			if r.index:peek() >= from then
				inners[id] = r.inner.height or 0
				lost += (r.inner.height or 0) + TURN_GAP
			end
		end
		fold_h:set(0)
		fold_o:set(0)
		fold:set { first = first.id, from = from, holds = holds, inners = inners, lost = lost }
		run_fold(1, done)
	end
	local function unfold(done: (() -> ())?)
		run_fold(0, function()
			fold:set(nil)
			if done then
				done()
			end
		end)
	end
	ui.effect(function()
		local f, e = fold:get(), editing:get()
		if f and messages:index_of("id", f.first) == nil then
			fold:set(nil)
		end
		if e and e.phase ~= "send" and messages:index_of("id", e.id) == nil then
			editing:set(nil)
			dim:set(0)
		end
	end)
	local function step_off_end(): boolean
		if not at_end:peek() then
			return false
		end
		if offset:peek() >= PAST_END / 2 then
			offset:set(math.max(0, extent() - (list.height or 0)))
		end
		offset:set(math.max(0, offset:peek() - GLIDE_CLEAR))
		end_held = false
		return true
	end
	-- (Its timers are this effect's: set in the visual's own, which asks for the hold, they'd go as that runs again.)
	local holds = ui.use_state(0)
	ui.effect(function()
		if holds:get() == 0 then
			return
		end
		ui.after(0, settle_hold)
		ui.after(HOLD_MS, function()
			settle_hold()
			holding = nil
			fit_room()
		end)
	end)
	-- (`grows` false: a press alone, whose control takes the focus.)
	local function hold_still(of: Ref, within: Ref, grows: boolean)
		local whole, view = within:peek(), list:peek()
		local el = of:peek() or whole
		if gliding:peek() or not el or not whole or not view or el.y == nil or whole.y == nil or view.y == nil then
			return
		end
		local y, top = el.y :: number, whole.y :: number
		-- (Held still for what came before: from where it was then, a step off the end since not laid out.)
		if holding and holding.grows and holding.of == of then
			y, top = holding.y, holding.top
		end
		if y >= (view.y :: number) + (view.height or 0) or y + (el.height or 0) <= (view.y :: number) then
			return
		end
		if grows then
			step_off_end()
			local last = messages:at(count:peek())
			if last and runways[last.id] then
				room_under:set { id = last.id, h = own_height(last.id) + (view.height or 0) }
			end
		end
		holding = { of = of, y = y, within = within, top = top, grows = grows, offset = offset:peek(), undone = false }
		holds:set(holds:peek() + 1)
	end
	local function phase_to(phase: MessageEdit.Phase)
		local e = editing:peek()
		if e then
			editing:set { id = e.id, index = e.index, phase = phase, at_end = e.at_end }
		end
	end
	local function start_edit(m: Message)
		if editing:peek() or fold:peek() then
			return
		end
		local index = messages:index_of("id", m.id)
		if not index then
			return
		end
		local was_end = step_off_end()
		edit_text:set(m.text)
		local function open()
			editing:set { id = m.id, index = index, phase = "open", at_end = was_end }
			set_hover("")
			dim_to(1)
		end
		if was_end then
			ui.after(16, open)
		else
			open()
		end
	end
	local function cancel_edit()
		phase_to("cancel")
		dim_to(0)
	end
	local function send_edit()
		local e = editing:peek()
		if not e or e.phase ~= "open" or not branch then
			return
		end
		local text = edit_text:peek()
		if string.match(text, "^%s*$") then
			return
		end
		phase_to("send")
		local r = rows[e.id]
		local row_el, list_el = r and r.outer:peek(), list:peek()
		local dy = if row_el and list_el and row_el.y ~= nil and list_el.y ~= nil then (row_el.y :: number) - (list_el.y :: number) else 0
		local b = branch :: Branch
		fold_from(e.index + 1, true, function()
			local m = messages:at(e.index)
			if not m or m.id ~= e.id then
				return
			end
			ui.batch(function()
				runway:set { id = e.id, dy = math.max(0, dy) }
				mark_sent(e.id)
			end)
			b.edit(m, text, function()
				phase_to("open")
				runway:set(nil)
				unfold()
			end, function()
				local now = editing:peek()
				if now and now.id == e.id then
					editing:set(nil)
					dim:set(0)
				end
			end)
		end)
	end
	local function edit_done(phase: MessageEdit.Phase)
		local e = editing:peek()
		if phase == "cancel" and e and e.phase == "cancel" then
			editing:set(nil)
			if e.at_end then
				show_end()
			end
		end
	end
	local function editing_this(id: string): boolean
		local e = editing:get()
		return e ~= nil and e.id == id
	end
	local function dimmed(index: number): boolean
		local e = editing:get()
		return e ~= nil and e.phase ~= "cancel" and index > e.index
	end
	local function act(row: State<Message>, kind: "edit" | "rewind" | "fork", icon: Icon.Name, key: string, go: () -> ()): Node
		local function why(): string
			return (branch :: Branch).blocked(row:get(), kind) or ""
		end
		return ui.presence(why, function(reason: string): Node
			local blocked = reason ~= ""
			return ui.button {
				label = locale.t(key),
				tooltip = if blocked then reason else locale.s(key),
				description = if blocked then reason else nil,
				w = 24,
				h = 24,
				p = 0,
				items = "center",
				justify = "center",
				rounded = "$radius.md",
				bg = "#00000000",
				color = "$text.secondary",
				hover = { bg = "$zeron.secondary.bg" },
				active = { bg = "$zeron.secondary.hover" },
				focus = control.ring,
				cursor = "pointer",
				on_click = function()
					if blocked then
						toast.show { title = reason, tone = "warning" }
					else
						go()
					end
				end,
				ui.div { opacity = if blocked then 0.4 else 1, Icon { name = icon, size = 14 } },
			}
		end)
	end
	local function branch_actions(m: Message, row: State<Message>): (() -> Node?)?
		local b = branch
		if not b then
			return nil
		end
		if m.role == "assistant" then
			return function(): Node?
				return act(row, "fork", "branch-chat", "ds.transcript.fork_here", function()
					b.fork(row:peek())
				end)
			end
		end
		-- (A Compare's prompt went to its agents: nothing to edit or send again here.)
		if m.role ~= "user" or string.sub(m.id, 1, 8) == "compare-" then
			return nil
		end
		return function(): Node?
			local w = row:peek().waiting
			if w == "sending" or w == "failed" then
				return nil
			end
			return ui.row {
				gap = "$space.2",
				items = "center",
				if m.text ~= "" then act(row, "edit", "pen", "ds.transcript.edit_message", function()
					start_edit(row:peek())
				end) else nil,
				act(row, "rewind", "restart", "ds.transcript.rewind_here", function()
					b.rewind(row:peek(), {
						start = function(done: () -> ())
							local index = messages:index_of("id", m.id)
							if index then
								fold_from(index, false, done)
							end
						end,
						back = unfold,
					})
				end),
			}
		end
	end

	local function placed(id: string): number
		local r = runway:get()
		return if r and r.id == id then r.dy else 0
	end

	local function peer_of(x: Message): string?
		if x.role ~= "user" or not x.from_chat or x.continued_on ~= nil or x.wake or (x.steps and #x.steps > 1) or step_back(x) then
			return nil
		end
		return if voice_of(x, props) == "peer" then x.from_chat else nil
	end
	local cards_open: { [string]: boolean } = {}
	local function peer_card(m: Message, index: State<number>, shape: () -> string, hovered: () -> boolean): Node
		local ids = ui.computed(function(): { string }
			local s = shape()
			return if string.sub(s, 1, 5) == "card\0" then string.split(string.sub(s, 8), "\0") else { m.id }
		end)
		local function at(id: string): Message?
			local k = table.find(ids:get(), id)
			local x = if k then messages:at(index:get() + k - 1) else nil
			return if x and x.id == id then x else nil
		end
		local function lane(id: string, hov: () -> boolean): Node
			local now = ui.computed(function(): Message
				return at(id) or ({ id = id, role = "user", text = "" } :: Message)
			end)
			return ui.column {
				provide = { message = id },
				w_full = true,
				strip({ id = id, role = "user", text = "" } :: Message, now :: any, hov),
			}
		end
		local open = ui.use_state(cards_open[m.id] == true)
		ui.effect(function()
			cards_open[m.id] = if open:get() then true else nil
		end)
		local function newest(): string
			local l = ids:get()
			return l[#l] or m.id
		end
		return ui.column {
			w_full = true,
			min_w = 0,
			Threads.Card {
				id = `card-{m.id}`,
				from = m.from_chat :: string,
				threads = props.threads,
				ids = function(): { string }
					return ids:get()
				end,
				text = function(id: string): string
					local x = at(id)
					return if x then said_of(x) else ""
				end,
				clock = function(id: string): string?
					local x = at(id)
					return if x then x.clock else nil
				end,
				open = open,
				fresh = function(): boolean
					local came = arrived[m.id]
					return came ~= nil and ui.now() - came < 1500
				end,
				woken = function(): boolean
					return string.sub(shape(), 6, 6) == "w"
				end,
				found = if find
					then function(): boolean
						local c = (find :: TranscriptFind).current()
						if not c then
							return false
						end
						local i = index:get()
						return c.row >= i and c.row < i + #ids:get()
					end
					else nil,
				body = function(id: string): Node
					return ui.column {
						class = "message message-peer",
						provide = { message = id },
						w_full = true,
						min_w = 0,
						Markdown {
							text = function(): string
								local x = at(id)
								return if x then said_of(x) else ""
							end,
							breaks = true,
							open = props.open_link,
							chat_mark = chat_mark,
							link_menu = props.link_menu,
							find = if find_for then find_for(`{id}:u`) else nil,
						},
					}
				end,
				lane = lane,
				hovered = hovered,
			},
			ui.show(
				function(): boolean
					return not open:get()
				end,
				ui.presence(newest, function(id: string): Node
					return lane(id, hovered)
				end, { w_full = true })
			),
		}
	end

	local function row(m: Message, index: State<number>, state: State<Message>): Node
		local mine = m.role == "user"
		local function need(): number
			local h = held:get()
			if h.id == m.id then
				return h.h
			end
			local i = index:get()
			if i ~= count:get() then
				return 0
			end
			if mine then
				if sent_here(m.id) then
					return math.max(0, (list.height or 0) - placed(m.id) - switch_height_above(i))
				end
				if state:get().continued_on == nil then
					return 0
				end
			end
			-- (Rows landing under the reply keep its room: dropping it threw the whole view down by the room, 437 pt at a compaction.)
			local p = pin:get()
			local used = 0
			for k = i - 1, 1, -1 do
				local x = messages:at(k)
				if not x then
					return 0
				end
				if x.role == "user" and x.continued_on == nil then
					if not sent_here(x.id) then
						return 0
					end
					local r = runways[x.id]
					local h = if x.id == p.id
						then p.h + (if switch_above_index(k) then SEAM_GAP else TURN_GAP)
						elseif r then r.own()
						else nil
					return if h then math.max(0, (list.height or 0) - placed(x.id) - h - used - switch_height_above(k)) else 0
				end
				local r = runways[x.id]
				if not r then
					return 0
				end
				used += r.own()
			end
			return 0
		end
		local function last(): boolean
			return index:get() == count:get()
		end
		local inner = ui.ref()
		local outer = ui.ref()
		local pointer_in, focus_in = false, false
		local row_w: number? = nil
		local function washed(): string?
			return layer.wash(m.id)
		end
		local land = if mine and landing and landing.id == m.id and ui.now() - landing.at < 500 then landing else nil
		local room: State<number>? = nil
		local natural: State<number>? = nil
		if land then
			landing = nil
			room = ui.use_state(0)
			natural = ui.use_state(0)
			anime.animate(room, { value = { 0, 1 }, duration = if m.from_chat ~= nil and m.continued_on == nil then PEER_ROOM_MS else LAND_ROOM_MS, ease = LAND_EASE })
		end
		local function opened(): number
			return if room then room:get() else 1
		end
		local function landed(body: Node): Node
			if not room or not natural then
				return body
			end
			local r, h = room, natural
			return ui.column {
				w_full = true,
				overflow = function(): string
					return if r:get() < 1 then "hidden" else "visible"
				end,
				max_h = function(): number
					return if r:get() < 1 then r:get() * h:get() else 1e6
				end,
				ui.column {
					w_full = true,
					shrink = 0,
					on_resize = function(size: { w: number, h: number })
						h:set(size.h)
					end,
					body,
				},
			}
		end
		-- (`state`: the message as it is now; `m`, as the row was made.)
		rows[m.id] = { outer = outer, inner = inner, index = index, m = m, state = state }
		ui.on_cleanup(function()
			rows[m.id] = nil
		end)
		-- (A row the chat sent itself can be told on a compaction above it only once that row comes, as a chat opens with its newest rows.)
		local foldable = (mine and m.from_chat ~= nil) or m.line == "resumed"
		local function told(): boolean
			return foldable and state:get().continued_on ~= nil
		end
		local voice = if mine then voice_of(m, props) else nil
		local woken = if voice == "wake" and m.wake and #m.wake == 1 then m.wake[1] else nil
		local grouped = voice == "peer" and m.role == "user" and m.from_chat ~= nil and m.continued_on == nil and not m.wake and not (m.steps and #m.steps > 1)
		local function hidden(): boolean
			return voice == "peer" and step_back(state:get())
		end
		local shape: (() -> string)? = nil
		if grouped or woken then
			local from = m.from_chat
			local made = ui.computed(function(): string
				if hidden() then
					return "hidden"
				end
				local i = index:get()
				local prev = if i > 1 then messages:at(i - 1) else nil
				local before = if prev then peer_of(prev) else nil
				if woken then
					return if before == woken then "gone" else "wake"
				end
				if before == from then
					return "gone"
				end
				local ids = { m.id }
				local k = i + 1
				while true do
					local nx = messages:at(k)
					if not nx or peer_of(nx) ~= from then
						break
					end
					table.insert(ids, nx.id)
					k += 1
				end
				local after = messages:at(k)
				local woke = after ~= nil and after.role == "user" and after.from_chat ~= nil and after.wake ~= nil and #after.wake == 1 and after.wake[1] == from and voice_of(after, props) == "wake"
				return `card\0{if woke then "w" else "-"}\0` .. table.concat(ids, "\0")
			end)
			shape = function(): string
				return made:get()
			end
		end
		local function gone(): boolean
			if shape == nil then
				return hidden()
			end
			local sh = (shape :: () -> string)()
			return sh == "gone" or sh == "hidden"
		end
		-- Zeron's gaps: a message opens 16 under the lane of the one before;
		-- a prompt sits 6 under the switch seam over it.
		local function pt(): number
			if gone() then
				return 0
			end
			-- (A wake takes no room of its own: the reply after it goes on
			-- from the one before.)
			if m.role == "wake" then
				return 0
			end
			if told() then
				return 0
			end
			if mine and index:get() > 1 then
				local prev = messages:at(index:get() - 1)
				if prev and prev.role == "switch" then
					return SEAM_GAP
				end
			end
			return TURN_GAP
		end
		local function hovered(): boolean
			return hover:get() == m.id and not editing_this(m.id) and not dimmed(index:get())
		end
		local function fold_or(body: Node): Node
			if not foldable then
				return body
			end
			return ui.show(function(): boolean
				return not told()
			end, body, landed(ui.column {
				w_full = true,
				if mine then waiting_line(state, props.on_retry, props.working, compaction_wait, wait_since_of, props.turn_state) else nil,
			}))
		end
		local function folded(): number?
			local f = fold:get()
			return if f and index:get() >= f.from then fold_h:get() else nil
		end
		local function collapsed(): number
			local p = folded()
			return if p then 1 - p else 1
		end
		if mine or m.role == "switch" then
			tops[m.id] = outer
			ui.on_cleanup(function()
				tops[m.id] = nil
			end)
		end
		runways[m.id] = {
			need = need,
			own = function(): number
				return (inner.height or 0) + pt()
			end,
			outer_h = function(): number
				return outer.height or sizes[m.id] or 0
			end,
		}
		ui.on_cleanup(function()
			runways[m.id] = nil
		end)
		return ui.row {
			ref = outer,
			on_wheel = wheeled,
			on_resize = function(size: { w: number, h: number })
				if TRACING then
					trace("row", m.id, size.h, need())
				end
				size_row(m.id, size.h)
				put_back(m.id)
				settle_hold()
				local width_changed = row_w ~= nil and math.abs(size.w - (row_w :: number)) >= 0.5
				row_w = size.w
				if not end_held and reading and reading.row == m.id and (width_changed or ui.now() < resizing_until) then
					keep_reading()
				end
			end,
			w_full = true,
			justify = "center",
			items = "start",
			px = if props.side then ui.raw(props.side, "a little wider than the composer") else "$space.5",
			pt = function(): number
				local o = if props.lead and index:get() == 1 then 1 else opened()
				return ui.raw(pt() * collapsed() * o, "Zeron's gaps over a message (transcript.rs top_gap_for)")
			end,
			pb = function(): number
				return if last() then ui.raw(TAIL + math.max(foot(), foot_held:get(), foot_easing:get()), "the air at its end, and the room held for what floats over its foot") else 0
			end,
			relative = true,
			min_h = function(): number
				local p = folded()
				local f = fold:get()
				if p and f then
					return if f.holds and last() then ((f.inners[m.id] or 0) + TURN_GAP) * (1 - p) + TAIL + math.max(foot(), foot_held:get(), foot_easing:get()) + f.lost * p else 0
				end
				local r = room_under:get()
				return if r.id == m.id and last() then math.max(need(), r.h) else need()
			end,
			opacity = function(): number
				local e = editing:get()
				local o = if e and index:get() > e.index then 1 - (1 - DIM) * dim:get() else 1
				return if folded() then o * (1 - fold_o:get()) else o
			end,
			ui.column {
				ref = inner,
				max_h = function(): number
					local p = folded()
					local f = fold:peek()
					return if p and f then (f.inners[m.id] or 0) * (1 - p) else 1e6
				end,
				overflow = function(): string
					return if folded() then "hidden" else "visible"
				end,
				relative = true,
				-- A prompt's own inner height (its words and strip, excluding
				-- its top gap and any runway): `need()` adds the live top gap
				-- (SEAM_GAP or TURN_GAP) so a switch seam arriving above never
				-- stales the pin.
				on_resize = if mine
					then function(size: { w: number, h: number })
						if index:peek() >= count:peek() - 1 then
							local prev = pin:peek()
							if prev.id ~= m.id or math.abs(prev.h - size.h) >= 0.5 then
								pin:set { id = m.id, h = size.h }
							end
						end
					end
					else nil,
				w_full = true,
				max_w = measure,
				min_w = 0,
				-- Anywhere on a message shows its lane (Zeron's entry hover).
				on_hover = if m.role == "switch" or m.role == "system" or m.role == "wake"
					then nil
					else function(inside: boolean)
						pointer_in = inside
						if inside then
							set_hover(m.id)
						elseif hover:peek() == m.id and not focus_in then
							set_hover("")
						end
					end,
				-- (Focus coming into a message shows its lane too, so its Copy is the next stop; gone with it unless the pointer is there.)
				on_focus = if m.role == "switch" or m.role == "system" or m.role == "wake"
					then nil
					else function()
						focus_in = true
						set_hover(m.id)
					end,
				on_blur = if m.role == "switch" or m.role == "system" or m.role == "wake"
					then nil
					else function()
						focus_in = false
						ui.after(0, function()
							if not focus_in and not pointer_in and hover:peek() == m.id then
								set_hover("")
							end
						end)
					end,
				if props.lead
					then ui.show(function(): boolean
						return index:get() == 1
					end, props.lead())
					else nil,
				fold_or(if m.role == "switch" then seam(m)
					elseif m.role == "wake" then ui.column {
						w_full = true,
						provide = { message = m.id },
						waiting_line(state, nil, props.working, nil, wait_since_of, props.turn_state),
					}
					elseif m.role == "system" and m.line == "compaction" then Compaction.Divider {
						id = m.id,
						m = function(): any
							return state:get()
						end,
						from = handoffs[m.id],
					}
					elseif m.role == "system" and m.line == "claude_command" and m.context then ContextCard {
						report = function(): any
							return state:get().context
						end,
						on_compact = props.on_compact,
						on_settings = props.on_context_settings,
					}
					elseif m.role == "system" and m.line == "claude_command" and m.card then Rows.ClaudeCard {
						key = `{m.id}:row`,
						now = function(): any
							return state:get()
						end,
						find = find_for,
						on_retry = props.on_claude_command,
						current_model = props.current_model,
						on_model = props.on_model,
					}
					elseif m.role == "system" and m.line == "claude_config" then Rows.ConfigSummary {
						key = `{m.id}:row`,
						now = function(): any
							return state:get()
						end,
						find = find_for,
						on_reopen = props.on_config_reopen,
					}
					elseif m.role == "system" and m.line == "computer_notice" then Rows.ComputerNotice {
						key = `{m.id}:row`,
						now = function(): any
							return state:get()
						end,
						find = find_for,
						on_enable = props.on_computer_enable,
					}
					elseif m.role == "system" and m.line == "review" then (if props.review_block then props.review_block(m) else ui.div {})
					elseif m.role == "system" and m.line == "relay" then relay_line(m, find_for)
					elseif m.role == "system" and m.line == "page" then blocks_of(function(): { Block }
						return state:get().blocks or {}
					end, m, function(): Message
						return state:get()
					end, nil, { pages = props.pages, chat_of = props.chat_of, page_selection = if props.annotate then page_selection else nil, page_mention = if props.annotate then page_mention else nil } :: any)
					elseif m.role == "system" and m.line == "page_answer" and m.page_from then HtmlCard.Answered {
						id = `page-answer-{m.id}`,
						from = m.page_from,
						listed = props.chat_of,
						open = if props.pages then props.pages.open_page else nil,
					}
					elseif m.role == "system" and m.line == "tandem_start" and m.start then Tandem.Start {
						id = m.id,
						start = function(): Tandem.Start
							return state:get().start or {}
						end,
						named = tandem_named,
						device = props.device_look,
					}
					elseif m.role == "system" and m.line == "tandem" and m.tandem then Tandem.Divider {
						id = m.id,
						m = function(): any
							return state:get()
						end,
						named = tandem_named,
						standing = function(): Tandem.Standing
							return state:get().standing or {}
						end,
						prose = function(text: () -> string, ink: string?): Node
							return Markdown { text = text, small = true, ink = ink, breaks = true, open = props.open_link, chat_mark = chat_mark, link_menu = props.link_menu }
						end,
						device = props.device_look,
						chat_title = function(chat: string): string?
							local c = if props.chat_of then props.chat_of(chat) else nil
							return c and c.title
						end,
						can_diff = function(chat: string): boolean
							local c = if props.chat_of then props.chat_of(chat) else nil
							local w = c and c.work
							return w ~= nil and w.commit ~= nil and not w.error
						end,
						on_open = props.open_sender,
						on_diff = props.open_work,
					}
					elseif m.role == "system" then line_row(m.hint, function(): any
						return state:get()
					end, `{m.id}:row`, find_for)
					elseif voice == "wake" and shape then landed(ui.presence(function(): string?
						return if (shape :: () -> string)() == "wake" then "wake" else nil
					end, function(): Node
						return Threads.Wake { id = `wake-{m.id}`, ids = m.wake :: { string }, threads = props.threads }
					end, { w_full = true }))
					elseif voice == "wake" then landed(Threads.Wake { id = `wake-{m.id}`, ids = m.wake :: { string }, threads = props.threads })
					elseif voice == "report" then landed(Threads.Reports { id = `report-{m.id}`, reports = m.reports :: { any }, threads = props.threads })
					elseif grouped and shape then landed(ui.presence(function(): string?
						local sh = (shape :: () -> string)()
						return if sh ~= "gone" and sh ~= "hidden" then "card" else nil
					end, function(): Node
						return peer_card(m, index, shape :: () -> string, hovered)
					end, { w_full = true }))
					elseif voice == "peer" then landed(ui.presence(function(): string?
						return if hidden() then nil else "peer"
					end, function(): Node
						return ui.column {
							class = "message message-peer",
							provide = { message = m.id },
							w_full = true,
							Threads.From { id = `from-{m.id}`, senders = if m.steps and #m.steps > 1 then m.steps else { m.from_chat :: string }, clock = m.clock, threads = props.threads },
							Markdown {
								text = function(): string
									return said_of(state:get())
								end,
								breaks = true,
								open = props.open_link,
								chat_mark = chat_mark,
								link_menu = props.link_menu,
								find = if find_for then find_for(`{m.id}:u`) else nil,
							},
							strip(m, state, hovered),
						}
					end, { w_full = true }))
					elseif mine then landed(ui.column {
						hook = "chat.message.prompt",
						class = "message message-user",
						provide = { message = m.id },
						w_full = true,
						if m.sender then sender_line(m, props) else nil,
						if m.note then ui.row {
							w_full = true,
							justify = "end",
							pb = ui.raw(6, "Zeron's USER_CAPTION_GAP"),
							ui.text { m.note, literal = true, max_w = "80%", text_size = "$font.size.md", color = "$text.secondary" },
						} else nil,
						if voice_of(m, props) == "self" then Threads.AutoContinue() else nil,
						UserMessage {
							id = m.id,
							text = m.text,
							from = (m :: any).from_visual,
							steered = m.steered,
							chat_mark = chat_mark,
							attachments = m.attachments,
							now = function(): any
								return state:get()
							end,
							open = props.open_link,
							link_menu = props.link_menu,
							pictures = props.sent_pictures,
							session = props.sent_from,
							find = if find_for then find_for(`{m.id}:u`) else nil,
							wash = washed,
							rise = if land then LAND_RISE_AT else nil,
							editing = if branch then function(): boolean
								return editing_this(m.id)
							end else nil,
							editor = if branch then function(bubble: { w: number, h: number }): Node
								return MessageEdit {
									text = edit_text,
									from = bubble,
									phase = function(): MessageEdit.Phase
										local e = editing:get()
										return if e then e.phase else "cancel"
									end,
									on_cancel = cancel_edit,
									on_send = send_edit,
									on_done = edit_done,
									lead = if (branch :: Branch).edit_lead then ((branch :: Branch).edit_lead :: () -> Node)() else nil,
								}
							end else nil,
						},
						if m.relay and props.relay_caption then props.relay_caption(m, state) else nil,
						if props.compare_card and string.sub(m.id, 1, 8) == "compare-"
							then ui.div { w_full = true, pt = "$space.3", props.compare_card(string.sub(m.id, 9)) }
							else nil,
						strip(m, state, hovered, branch_actions(m, state)),
						waiting_line(state, props.on_retry, props.working, compaction_wait, wait_since_of, props.turn_state),
					})
					else reply(m, state, props.draft, hovered, props.compact, { turn_state = props.turn_state, view = list, offset = offset, at_end = at_end, row = outer, pictures = props.pictures, shown_pictures = props.sent_pictures, open = props.open_link, link_menu = props.link_menu, link_chip = props.link_chip, file_cards = props.file_cards, mentions = mentions, open_subagent = props.on_open_subagent, chat_of = props.chat_of, open_chat = props.open_sender, open_work = props.open_work, threads = props.threads, plan_call = plan_call, plan = if plan_call then plan_card else nil, plan_lookup = if plan_call then plan_lookup else nil, plan_closed = if plan_call then plan_closed else nil, plan_ref = plan_ref, plan_place = function(step: string, ref: Ref, gone: boolean?)
								if not gone then
									step_refs[step] = ref
								elseif step_refs[step] == ref then
									step_refs[step] = nil
								end
							end, handback = function(step: string): Threads.Handback?
							return handbacks:get()[step]
						end, plan_body = plan_body, plan_found = plan_found, find = find_for, working = props.working, wash = washed, pages = props.pages, page_selection = if props.annotate then page_selection else nil, page_mention = if props.annotate then page_mention else nil, on_secret = props.on_secret, ask_card = props.ask_card, on_computer = props.on_computer, computer_disclosure = props.computer_disclosure, on_computer_approved = props.on_computer_approved, on_computer_enable = props.on_computer_enable, file_link = props.file_link, open_file = tool_open, file_opens = tool_opens, on_sign_in = props.on_sign_in, actions = branch_actions(m, state), run_code = props.run_code, on_visual_send = props.on_visual_send, hold = hold_still })),
				-- The wait for a compaction after the last row (the agent's,
				-- once its turn ended): in the trailer's place.
				ui.presence(function(): string?
					if not last() or (mine and state:get().waiting ~= nil) then
						return nil
					end
					return if compaction_wait and compaction_wait() then "wait" else nil
				end, function(): Node
					-- (Handed to its row, it goes at once: the row stands where it was.)
					return ui.column {
						w_full = true,
						opacity = function(): number
							return if handed:get() then 0 else 1
						end,
						Compaction.Wait { wait = compaction_wait :: any, since = wait_since_of },
					}
				end, { w_full = true, exit = { opacity = 0, duration = 120 } }),
				if props.under_reply and not mine
					then ui.presence(function(): string?
						return if last() and not state:get().streaming then "under" else nil
					end, function(): Node
						return (props.under_reply :: () -> Node)()
					end, { w_full = true })
					else nil,
				layer.Here(m.id),
			},
			ui.show(function(): boolean
				return dimmed(index:get())
			end, ui.div { absolute = true, left = 0, right = 0, top = 0, bottom = 0, on_press = function() end }),
		}
	end

	local function List(): Node
		return ui.list {
			id = "transcript",
			ref = list,
			label = locale.t("ds.transcript.conversation"),
			data = messages,
			key = "id",
			row = row,
			row_text = function(i: number): string
				local m = messages:at(i)
				return if m then m.text else ""
			end,
			offset = offset,
			on_mount = function(_el)
				local at = if keep and not was_at_end then keep:peek() else nil
				if at and go_back(at) then
					return
				end
				if at then
					waiting = { id = at.id, dy = at.dy }
				end
				placing:set(false)
				to_end(list, offset, count:peek())
			end,
			measured = true,
			on_resize = function(size: { w: number, h: number })
				local held = waiting
				if held and size.h > 0 and messages:index_of("id", held.id) then
					waiting = nil
					go_back(held)
				end
				local widened = last_w ~= nil and math.abs(size.w - last_w) >= 0.5
				local changed = widened or (last_h ~= nil and math.abs(size.h - last_h) >= 0.5)
				last_w, last_h = size.w, size.h
				local r = reading
				if widened and r and not end_held and r.view ~= nil then
					local function settle()
						if end_held or reading ~= r then
							return
						end
						local be, list_el = r.block:peek(), list:peek()
						if not be or not list_el or be.y == nil or list_el.y == nil then
							return
						end
						local off = ((be.y :: number) - (list_el.y :: number)) - r.view
						if math.abs(off) >= 0.5 then
							offset:set(math.max(0, offset:peek() + off))
						end
					end
					ui.after(0, settle)
					ui.after(16, settle)
					ui.after(48, settle)
				end
				if changed then
					resized_at = ui.now()
					resizing_until = resized_at + 300
					if end_held and not gliding:peek() then
						local el = list:peek()
						if el then
							el:scroll_to_row(count:peek(), { align = "end" })
						end
						local armed = ui.now()
						ui.after(0, function()
							if not end_held or gliding:peek() then
								return
							end
							if wheeled_at >= armed and not at_end:peek() then
								trace("scrolled away mid-resize: the end let go", offset:peek())
								end_held = false
								return
							end
							if focused_at >= armed then
								trace("focus came in mid-resize: the end let go", offset:peek())
								end_held = false
								return
							end
							to_end(list, offset, count:peek())
						end)
						return
					end
				end
				if reading == nil then
					find_reading()
				end
			end,
			on_focus = function()
				focused_at = ui.now()
			end,
			follow = true,
			at_end = at_end,
			height = ESTIMATE,
			overscan = 3,
			w_full = true,
			h_full = true,
			fade = fades,
			provide = { figure_room = { view = list, bands = fades } },
			scroll_padding = function(): { top: number, bottom: number }
				return { top = 24 + 8, bottom = math.max(24, foot()) + 8 }
			end,
			snap = true,
		}
	end
	local placed = ui.use_state(0)
	local function fresh(id: string?)
		if id == showing then
			return
		end
		showing = id
		shown_turn += 1
		opened_at = ui.now()
		if not props.ref then
			list = ui.ref()
		end
		was_at_end = was_at_end_of(id)
		restoring = props.keep ~= nil and props.keep:peek() ~= nil and not was_at_end
		if glide then
			glide:pause()
			glide = nil
		end
		here, waiting, returning, reading, holding = nil, nil, nil, nil, nil
		sizes, known, seen_n = {}, 0, 0
		last_w, last_h = nil, nil
		end_held = not restoring
		wheeled_at, focused_at, resizing_until, resized_at = -math.huge, -math.huge, 0, -math.huge
		freeze_at = nil
		freeze_budget = 0
		ui.batch(function()
			at_end:set(not restoring)
			placing:set(restoring)
			held:set { id = "", h = 0 }
			room_under:set { id = "", h = 0 }
			gliding:set(false)
			pin:set { id = "", h = 0 }
			hover:set("")
			sized:set(sized:peek() + 1)
		end)
		ui.after(150, rested)
		placed:set(placed:peek() + 1)
	end

	return ui.overlay {
		w_full = true,
		h_full = true,
		-- (A press anywhere lets an annotation's pinned tip go.)
		on_press = function()
			layer.press()
		end,
		-- The lightbox a message's pictures open in (one a window draws).
		Lightbox.Host(),
		on_hover = function(inside: boolean)
			if not inside then
				hover:set("")
			end
		end,
		ui.div {
			absolute = true,
			left = 0,
			right = 0,
			top = 0,
			bottom = 0,
			SelectionMenu {
				w_full = true,
				h_full = true,
				more = offers,
				on_release = function()
					-- (A turn on: the release ends the gesture first.)
					ui.after(0, function()
						local s = SelectionMenu.read()
						if s then
							selected_file(s)
						end
						-- (A press in a page may be heard here too, after the page told its selection: that offer stays.)
						if props.annotate and (s or not from_page or ui.now() - page_at > 400) then
							settle()
						end
					end)
				end,
				if props.session
					then ui.presence(function(): string
						return (props.session :: State<string?>):get() or ""
					end, function(id: string): Node
						fresh(if id == "" then nil else id)
						return List()
					end, { w_full = true, h_full = true })
					else List(),
			},
		},
		if props.lead
			then ui.show(
				function(): boolean
					return count:get() == 0
				end,
				ui.row {
					absolute = true,
					left = 0,
					right = 0,
					top = 0,
					justify = "center",
					px = if props.side then ui.raw(props.side, "a little wider than the composer") else "$space.5",
					pt = ui.raw(TURN_GAP, "Zeron's gaps over a message (transcript.rs top_gap_for)"),
					ui.column { w_full = true, max_w = measure, min_w = 0, props.lead() },
				}
			)
			else nil,
		-- The scrollbar, over the list and never faded, running its whole
		-- height: at the window's edge, beside the composer rather than
		-- under it, so scrolled to the end it reaches the page's end.
		Rail {
			id = "transcript-rail",
			offset = offset,
			settle = function(): number
				return placed:get()
			end,
			extent = extent,
			placing = function(): boolean
				return ui.now() < resizing_until
			end,
			view = function(): number
				return list.height or 0
			end,
			track = function(): number
				return list.height or 0
			end,
		},
		if props.over then props.over(handle) else nil,
		-- A selection's pill, and the comment written on it.
		layer.Overlay(),
		-- Away from the end: the way back, over the list's foot.
		ui.row {
			absolute = true,
			left = 0,
			right = 0,
			bottom = function(): number
				local f = foot()
				return if f > 0 then f + 2 else 0
			end,
			pt = ui.raw(36, "room above the floating pill for its drop shadow when clipped above the composer"),
			pb = function(): number
				return ui.raw(if foot() > 0 then 4 else 6, "Zeron's: the pill floats six above the composer")
			end,
			overflow = "hidden",
			justify = "center",
			pointer_events = "none",
			x = motion.spring(ui.computed(function(): number
				local other = if props.beside then props.beside() else nil
				return if other and other > 0 then -(other + 8) / 2 else 0
			end), { stiffness = 380, damping = 30 }),
			-- (Held at the button's size: a leaving presence is pinned at its holder's corner, which collapsed to the row's middle.)
			ui.div {
				relative = true,
				shrink = 0,
				items = "start",
				w = JUMP_H,
				h = JUMP_H,
				pointer_events = "none",
				ui.presence(function()
					return if away:get() then "away" else nil
				end, function()
					local function name(): string
						return if writing:get() then locale.s("ds.transcript.new_reply") else locale.s("ds.transcript.jump_to_latest")
					end
					local button_ref = ui.ref()
					return ui.button {
						ref = button_ref,
						label = name,
						tooltip = Tooltip { name },
						w = JUMP_H,
						h = JUMP_H,
						shrink = 0,
						p = 0,
						items = "center",
						justify = "center",
						rounded = "$radius.full",
						bg = "$zeron.transcript.latest.bg",
						border = 1,
						border_color = "$border",
						shadow = "$shadow.sm",
						cursor = "pointer",
						color = "$text.primary",
						hover = { bg = "$zeron.transcript.latest.bg", border_color = "$border.strong" },
						active = { bg = "$zeron.transcript.latest.bg", border_color = "$border.strong" },
						on_click = function()
							-- (It leaves as the view arrives: the keys go where it's
							-- told, not on to the next control.)
							if props.on_jump then
								local el = button_ref:peek()
								if el then
									el:blur()
								end
								props.on_jump()
							end
							go_end()
						end,
						ui.switch(function(): string
							return if writing:get() then "dots" else "arrow"
						end, {
							dots = Figure.Figure { shader = RIPPLE_DOTS, loop = RIPPLE, which = 0, ink = "$text.tertiary", size = 20 },
							arrow = Icon { name = "arrow-down", size = 20 },
						}),
					}
				end, if motion.reduced_now()
					then nil
					else {
						enter = { opacity = { 0, 1 }, duration = 140 },
						exit = { opacity = 0, duration = 140 },
					}),
			},
		},
	}
end

local KNOWN_HARNESSES: { [string]: { label: string, mark: Mark.Name } } = {
	["claude-code"] = { label = "Claude Code", mark = "claude" },
	["codex"] = { label = "Codex", mark = "openai" },
	["cursor"] = { label = "Cursor", mark = "cursor" },
	["grok"] = { label = "Grok", mark = "grok" },
	["devin"] = { label = "Devin", mark = "devin" },
	["opencode"] = { label = "OpenCode", mark = "opencode" },
	["pi"] = { label = "Pi", mark = "pi" },
	["omp"] = { label = "Oh My Pi", mark = "omp" },
	["hermes"] = { label = "Hermes", mark = "hermes" },
	["antigravity"] = { label = "Antigravity", mark = "antigravity" },
	["muse"] = { label = "Muse", mark = "muse" },
	["mock"] = { label = "Mock", mark = "claude" },
}

function harness_side(catalog: any, id: string): (string, Mark.Name?)
	if catalog and catalog.harnesses then
		for _, h in catalog.harnesses do
			if h.id == id then
				return h.label or id, h.mark
			end
		end
	end
	local known = KNOWN_HARNESSES[id]
	if known then
		return known.label, known.mark
	end
	if string.sub(id, 1, 4) == "acp." then
		return id, id :: any
	end
	return id, nil
end

local function session_harness(catalog: any, sess: any): string?
	if not sess then
		return nil
	end
	if type(sess.agent) == "string" and sess.agent ~= "" then
		return sess.agent
	end
	if type(sess.harness) == "string" and sess.harness ~= "" then
		return sess.harness
	end
	if type(sess.model) == "string" and sess.model ~= "" then
		if catalog and catalog.models then
			for _, m in catalog.models do
				if m.value == sess.model and type(m.harness) == "string" and m.harness ~= "" then
					return m.harness
				end
			end
		end
		return string.match(sess.model, "^([^/]+)/")
	end
	return nil
end

local function switch_row(catalog: any, from_harness: string?, to_harness: string?, mid: string): Message?
	if not from_harness or not to_harness or from_harness == "" or to_harness == "" or from_harness == to_harness then
		return nil
	end
	local from_label, from_mark = harness_side(catalog, from_harness)
	local to_label, to_mark = harness_side(catalog, to_harness)
	return {
		id = `switch:{mid}`,
		role = "switch",
		text = "",
		from = from_label,
		to = to_label,
		from_mark = from_mark,
		to_mark = to_mark,
	}
end

return {
	Transcript = Transcript,
	rise_once = rise_once,
	-- An offset past any conversation's end, which the list clamps to it.
	-- (`math.huge` is the end too since zgx beff48c5b; a finite one also
	-- reads as a plain number in state.)
	PAST_END = PAST_END,
	sent_here = mark_sent,
	session_harness = session_harness,
	switch_row = switch_row,
	latest = function(name: string?)
		local go = if name then named_shown[name] else shown
		if go then
			go()
		end
	end,
	send = function(push: () -> (), id: string?, name: string?)
		if id then
			mark_sent(id)
		end
		local go = if name then named_sending[name] else sending
		if go then
			go(push)
		else
			push()
		end
	end,
	steer = function(deliver: () -> (), id: string, name: string?)
		mark_sent(id)
		local go = if name then named_sending[name] else sending
		if go then
			go(deliver, id)
		else
			deliver()
		end
	end,
}
