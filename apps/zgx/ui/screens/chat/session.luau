-- A session's page: its conversation, virtualized (ds/transcript), a reply streaming into it in place, and room at its foot for the composer, which docks there (s

local ds = require("@ds")
local T = require("@ds/transcript")
local store = require("@app/screens/chat/store")
local route = require("@app/screens/shell/route")
local AppCommands = require("@app/screens/chat/app_commands")
-- Its side chats and subagents, in a card at the top right (the title
-- bar's "Show session details").
local lanes = require("@app/screens/chat/lanes")
local TurnGlue = require("@app/screens/chat/turn_glue")
local shared = require("@app/screens/chat/shared")
local prefs = require("@app/screens/settings/prefs")
local ReplyImages = require("@app/screens/chat/reply_images")
local FileLinks = require("@app/screens/chat/file_links")
local RowProps = require("@app/screens/chat/row_props")
local LinkChips = require("@app/screens/chat/link_chips")
local LinkMenu = require("@app/screens/chat/link_menu")
local OwnLinks = require("@app/screens/chat/own_links")
local Find = require("@app/screens/chat/find")
local boundary = require("@app/screens/shell/boundary")
local Builtins = require("@app/screens/plugins/builtins")
local Pages = require("@app/screens/chat/pages")
local MessageRail = require("@ds/message_rail")
local Compare = require("@app/screens/chat/compare")
local Branch = require("@app/screens/chat/branch")
local Nudge = require("@app/screens/instructions/nudge")

local pictures = ReplyImages.for_session(function(): any
	local s = store.session:get()
	return if s and s.state ~= "missing" then s else nil
end)
local sessions = require("@account/sessions")
local LinkNotice = require("@app/screens/chat/link_notice")
local sent_pictures = ReplyImages.for_attachments(function(): any
	local s = store.session:get()
	if not s or s.state == "missing" then
		return nil
	end
	return { id = s.id, device = s.device, cwd = s.cwd, here = sessions.here:get() }
end)

export type Id = string | () -> string? | State<string?> | nil

local Dock = require("@app/screens/chat/dock")
local BotChat = require("@app/screens/bots/chat")
local Card = require("@app/screens/chat/card")
local CodeStrip = require("@ds/code_strip")

local function resolve(id: Id): () -> string?
	if type(id) == "string" then
		return function()
			return id
		end
	elseif type(id) == "function" then
		return id :: () -> string?
	elseif id ~= nil then
		local s = id :: any
		return function()
			return s:get()
		end
	end
	-- (Left for a new chat or a plugin's page, the page keeps the chat it was on while it fades.)
	local last: string? = nil
	return function()
		local now = route.current:get()
		if now.name == "session" then
			last = now.session
			return last
		end
		return if now.name == "settings" then nil else last
	end
end

local SKELETON_AFTER = 400
-- What the conversation leaves free at each side.
local SIDE = 20
local made = 0

local function loading(): Node
	return ui.column {
		id = "chat-session-loading",
		w_full = true,
		h_full = true,
		items = "center",
		pt = "$space.8",
		px = "$space.5",
		ui.column {
			w_full = true,
			max_w = function(): number
				return prefs.conversation_width:get()
			end,
			gap = "$space.3",
			ui.row { w_full = true, justify = "end", ds.Skeleton { w = 220, h = 36, rounded = "$zeron.prose.bubble.radius" } },
			ds.Skeleton { w = 120 },
			ds.Skeleton { w_full = true },
			ds.Skeleton { w = "80%" },
			ds.Skeleton { w = "60%" },
		},
	}
end

local function Session(id: Id?): Node
	local which = resolve(id :: any)
	-- A file a reply links or a prompt mentions: opened in the session's
	-- panel (one outside its folder by its whole path, read only); a chat
	-- mentioned, that chat, and a task its card.
	local function open_link(target: string)
		if OwnLinks.open(target) then
			return
		end
		local s = store.session:peek()
		local r = FileLinks.resolve(target, if s then s.cwd else nil, FileLinks.home(s))
		local panel: any = boundary.load("@app/screens/panel")
		local id = which()
		if r and panel and panel.open_file and id then
			-- (Its line too, for the files pane to go to.)
			(panel.open_file :: any)(id, r.path, route.project:peek(), { line = r.line, column = r.column, end_line = r.end_line })
		end
	end
	-- A chip's pencil on an annotation selected in a file that no preview
	-- shows: the file opened in the panel, whose preview takes the edit
	-- (Zeron's `open_file` request).
	ui.effect(function()
		local e = shared.editing:get()
		if not e then
			return
		end
		ui.after(120, function()
			local id = which()
			if shared.editing:peek() ~= e or not id then
				return
			end
			local source: string? = nil
			for _, a in shared.annotations_of(id) do
				if a.id == e.id then
					source = a.source
				end
			end
			local panel: any = boundary.load("@app/screens/panel")
			if source and panel and panel.open_file then
				(panel.open_file :: any)(id, source, route.project:peek())
			else
				shared.editing:set(nil)
			end
		end)
	end)
	-- Watch the session the page is on, and let it go as the page goes.
	ui.effect(function()
		store.open(which())
	end)
	ui.effect(function()
		Pages.heard(store.messages:get())
	end)
	ui.effect(function()
		local id = which()
		if id and Builtins.on("review") then
			ui.after(0, function()
				local review: any = boundary.load("@app/screens/chat/review")
				if review then
					review.watch(id)
				end
			end)
		end
	end)
	ui.on_cleanup(function()
		ui.after(0, function()
			if route.current:peek().name ~= "session" then
				store.open(nil)
			end
		end)
	end)
	local offset = shared.offset
	local room = Dock.room(function(): number
		return shared.dock_h:get()
	end)
	local entering: { id: string, at_end: boolean }? = nil
	ui.effect(function()
		local s = which()
		local left = shared.shown:peek()
		if s and s ~= left then
			ui.batch(function()
				local places = table.clone(shared.places:peek())
				if left then
					places[left] = shared.anchor:peek()
				end
				local back = places[s]
				shared.places:set(places)
				entering = { id = s, at_end = back == nil }
				offset:set(T.PAST_END)
				shared.anchor:set(back)
				shared.shown:set(s)
			end)
		end
	end)
	made += 1
	local waited = ui.state(`chat_session_waited_{made}`, "")
	ui.effect(function()
		local want = which()
		waited:set("")
		if want then
			ui.after(SKELETON_AFTER, function()
				if which() == want then
					waited:set(want)
				end
			end)
		end
	end)
	local kind = ui.computed(function(): string
		local s = store.session:get()
		local want = which()
		if not want then
			return "missing"
		end
		if not s or s.id ~= want or s.state == "loading" then
			return if waited:get() == want then "loading" else "waiting"
		end
		return s.state
	end)
	local session = ui.computed(function(): string?
		return which()
	end)
	local zone = shared.drop_zone("session")
	-- (A little wider than the composer each side, so it's seen fading as it
	-- passes behind.)
	local function measure(): number
		return prefs.conversation_width:get() + 24
	end
	-- A code block's held buttons go under the corner's toggles where the
	-- conversation is wide enough to meet them.
	local code_hold = ui.computed(function(): number
		local w = Card.room:get() - Card.taken:get()
		local right = (w + math.min(w - 2 * SIDE, measure())) / 2
		return if BotChat.of(which()) == nil and Card.meets_toggles(right) then Card.TOGGLES_FOOT + 8 else CodeStrip.HOLD
	end)
	return ui.column {
		id = "chat-session",
		provide = { session = session, code_hold = code_hold },
		on_file_hover = zone.on_file_hover,
		on_file_drop = zone.on_file_drop,
		drop_when = zone.drop_when,
		on_drag_over = zone.on_drag_over,
		on_drag_leave = zone.on_drag_leave,
		on_hover = zone.on_hover,
		on_drop = zone.on_drop,
		w_full = true,
		h_full = true,
		min_h = 0,
		relative = true,
		on_resize = function(size: { w: number, h: number })
			if math.abs(Card.room:peek() - size.w) >= 1 then
				Card.room:set(size.w)
			end
		end,
		-- A bare Escape that reached the page (nothing inside took it): the
		-- setting's "Escape stops the agent".
		on_key = function(e): boolean
			if e.key == "Escape" and not e.shift and not e.cmd and not e.alt then
				return store.escape()
			end
			return false
		end,
		Card.Corner { session = which },
		ui.presence(kind, function(k: string): Node
			if k == "waiting" then
				return ui.div { w_full = true, h_full = true }
			elseif k == "loading" then
				return loading()
			elseif k == "missing" then
				return ds.EmptyState {
					icon = "chat-round-line",
					title = ui.t("chat.session.missing_title") :: any,
					body = ui.t("chat.session.missing_body") :: any,
					action = {
						label = ui.t("chat.session.new_chat") :: any,
						on_click = function()
							route.new_chat(nil)
						end,
					},
					fill = true,
				}
			elseif k == "offline" then
				return ds.EmptyState {
					icon = "wifi-off",
					title = ui.t("chat.session.offline_title") :: any,
					body = ui.t("chat.session.offline_body") :: any,
					action = {
						label = ui.t("common.retry") :: any,
						on_click = function()
							store.open(nil)
							store.open(which())
						end,
					},
					fill = true,
				}
			end
			return ui.column {
				hook = "chat.transcript",
				w_full = true,
				h_full = true,
				min_h = 0,
				pb = Dock.page_pad(),
				pr = Card.shift,
				ui.show(function(): boolean
					return BotChat.of(which()) ~= nil
				end, BotChat.Header {
					bot = function(): any
						return BotChat.of(which())
					end,
				}),
				ui.column {
					w_full = true,
					grow = 1,
					min_h = 0,
					relative = true,
					-- Made anew for each session shown (`shown`, which the switch
					-- sets with its place): a chat switched to opens where it was
					-- left, or at its latest.
					ui.presence(function(): string
						return shared.shown:get() or ""
					end, function(id: string): Node
						return T.Transcript(RowProps.add({
							-- Settings' "Conversation width", followed as it moves.
							measure = measure,
							side = SIDE,
							fade_lead = 12,
							lead = if BotChat.of(id)
								then function(): Node
									return BotChat.Persona {
										bot = function(): any
											return BotChat.of(id)
										end,
									}
								end
								else nil,
							messages = store.messages,
							offset = offset,
							-- Made again (a reload, a template saved), it comes
							-- back where it was.
							keep = shared.anchor,
							-- (A chat switched back to: whether it was left at its end.)
							was_at_end = if entering and entering.id == id then entering.at_end else nil,
							-- Under the docked composer: the conversation runs
							-- behind it, its end held clear of it.
							foot = room.foot,
							-- (Its pair with the window's composer: shared's
							-- `pill_width_of`.)
							beside = function(): number?
								return shared.pill_width_of("waiting", "window"):get()
							end,
							on_jump_width = shared.pill_teller("jump", "page"),
							draft = store.draft,
							-- Settings' compact transcript: each reply's work
							-- folded into one group.
							compact = function(): boolean
								return prefs.compact_transcript:get()
							end,
							-- A `/context` card's actions: compact this chat, Settings > Compaction.
							on_compact = function()
								local s: any = store.session:peek()
								if s and s.id == id then
									AppCommands.run_compact(id, s, s.running == true, "", function() end, function() end)
								end
							end,
							on_context_settings = function()
								route.settings("compaction")
							end,
							-- The compaction it waits on, in the trailer's place.
							compaction_wait = function(): any
								local s = store.session:get()
								return if s and s.id == id then s.compaction_wait else nil
							end,
							under_reply = function(): Node
								return Nudge.Nudge { chat = which }
							end,
							-- Text selected in it, annotated on this chat's draft;
							-- Ask in a thread seeds a thread of it.
							annotate = shared.notes(function(): string?
								return id
							end, nil, {
								side = function(text: string)
									lanes.ask_side(id, text)
								end,
							}),
							pages = Pages.pages(function(): string?
								return id
							end, store.messages, function(): any
								local s = store.session:get()
								return if s and s.id == id then s else nil
							end),
							chat_of = shared.chat_of,
							open_work = shared.open_work,
							threads = shared.threads_for(which, which, function(): any
								return store.session:get()
							end),
							open_sender = function(chat: string, title: string)
								local s = which()
								if s then
									lanes.open(s, { kind = "side_chat", id = chat, title = title })
								end
							end,
							compare_card = function(compare: string): Node
								return Compare.Card {
									compare = compare,
									ctx = {
										owner = which,
										threads = shared.threads_for(which, which, function(): any
											return store.session:get()
										end),
										open = function(chat: string, title: string)
											local s = which()
											if s then
												lanes.open(s, { kind = "side_chat", id = chat, title = title })
											end
										end,
									},
								}
							end,
							-- An unfinished turn whose host is gone says so, not
							-- its working word (screens/chat/turn_state).
							turn_state = TurnGlue.of(function(): any
								return store.session:get()
							end, store.messages),
							on_retry = function(message: string)
								local s = which()
								if s then
									store.retry(s, message)
								end
							end,
							pictures = pictures,
							sent_pictures = sent_pictures,
							sent_from = function(): string?
								return which()
							end,
							-- A subagent's spawn opens its lane, a panel tab
							-- (the shipping app's `OpenSubagent`).
							on_open_subagent = function(sub: any)
								local s = which()
								if s then
									lanes.open_subagent(s, sub)
								end
							end,
							open_link = open_link,
							-- Their context menus (screens/chat/link_menu).
							link_chip = LinkChips(function(): any
								return store.session:peek()
							end),
							link_menu = LinkMenu(open_link, function(): any
								return store.session:peek()
							end),
							-- ⌘F's find (screens/chat/find): its matches marked.
							find = Find.marks(),
							over = function(t: any): Node
								Pages.land(t, id)
								return MessageRail.MessageRail { transcript = t, gate = true, refocus = function()
									shared.focus:add(1)
								end }
							end,
							branch = Branch.props(which),
							working = {
								rate = function(): number?
									return store.token_rate:get()
								end,
								tokens = function(): string?
									return store.turn_tokens:peek()
								end,
								says = function(sending: boolean): string?
									return LinkNotice.working_says(sending, sessions.now:get(), store.session:get())
								end,
							},
						}, which, function(): any
							local s = store.session:get()
							return if s and s.id == id then s else nil
						end, function(): any
							local s = store.session:peek()
							return if s and s.id == id then s else nil
						end))
					end),
					Find.Bar(),
				},
			}
		end, { w_full = true, grow = 1, min_h = 0 }),
		lanes.Overlay(),
		Branch.Dialog(),
	}
end

return Session
