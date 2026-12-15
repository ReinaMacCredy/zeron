--!strict
local Icon = require("@ds/icon")
local Tooltip = require("@ds/tooltip")
local control = require("@ds/control")
local locale = require("@ds/locale")
local motion = require("@ds/motion")
local toast = require("@ds/toast")
local sessions = require("@account/sessions")

local M = {}

local WHY = "the Goal card's mockup"
local ASK = "$zeron.status.connecting"
local OPEN_MS = 240
local OPEN_EASE = "cubicBezier(.33, 1, .68, 1)"
local LONG = 70
local FLASH_HOLD_MS, FLASH_FADE_MS = 605, 495

M.card_chat = ui.shared("chat.goal.card_chat", nil :: string?)
M.card_chat:set(nil)
local clearing = ui.shared("chat.goal.clearing", {} :: { [string]: boolean })
clearing:set({})
M.want = ui.state("chat_goal_want", nil :: string?)
M.want:set(nil)

function M.land(id: string)
	M.want:set(id)
end

local function row_of(id: string?): any
	if not id then
		return nil
	end
	for _, c in sessions.now:get().chats do
		if c.id == id then
			return c
		end
	end
	return sessions.child(id)
end

function M.of(id: string?): sessions.Goal?
	local c = row_of(id)
	return if c then c.goal else nil
end

local function running(id: string?): boolean
	local g = M.of(id)
	return g ~= nil and g.running == true
end

local function mark_clearing(id: string, on: boolean)
	local now = table.clone(clearing:peek())
	now[id] = if on then true else nil
	clearing:set(now)
end

function M.pill_shown(id: string?): boolean
	return M.of(id) ~= nil and M.card_chat:get() ~= id
end

function M.pill_words(id: string?): string
	local g = M.of(id)
	if not g then
		return ""
	elseif g.paused then
		return locale.s("chat.goal.pill_paused")
	elseif g.turns == 0 then
		return locale.s("chat.goal.pill_not_checked")
	end
	return locale.s("chat.goal.pill_turns", { n = g.turns })
end

function M.capped(id: string?): boolean
	local g = M.of(id)
	return g ~= nil and g.paused == "cap"
end

local function small(text: any, extra: { [string]: any }?): Node
	local props: { [any]: any } = { text, literal = true, wrap = true, w_full = true, min_w = 0, text_size = ui.raw(12, WHY), color = "$text.secondary" }
	for k, v in extra or {} do
		props[k] = v
	end
	return ui.text(props)
end

M.Body = ui.component(function(props: { chat: () -> string?, on_cleared: (() -> ())? }): Node
	local all = ui.use_state(false)
	local function goal(): sessions.Goal?
		return M.of(props.chat())
	end
	local function clear()
		local id = props.chat()
		if not id or clearing:peek()[id] then
			return
		end
		mark_clearing(id, true)
		local function done()
			mark_clearing(id, false)
		end
		sessions.clear_goal(id):after(function(outcome: any)
			done()
			if outcome == "kept" then
				toast.show { title = locale.s("chat.goal.not_stopped") }
			end
		end, done)
		if props.on_cleared then
			props.on_cleared()
		end
	end
	local function action(id: string, words: string, tip: string?): Node
		return ui.button {
			id = id,
			label = locale.t(words),
			tooltip = if tip then Tooltip { locale.t(tip) } else nil,
			h = ui.raw(24, WHY),
			px = ui.raw(8, WHY),
			mr = ui.raw(-8, WHY),
			shrink = 0,
			rounded = "$zeron.corner.6",
			bg = "#00000000",
			color = "$text.secondary",
			hover = { color = "$text.primary", bg = "$hover" },
			focus = control.ring,
			disabled = function(): boolean
				local id = props.chat()
				return id ~= nil and clearing:get()[id] == true
			end,
			on_click = clear,
			ui.text { locale.t(words), wrap = false, text_size = ui.raw(12, WHY) },
		}
	end
	local function more(): boolean
		local g = goal()
		return g ~= nil and ((g.turns > 0 and g.last_reason ~= nil) or (utf8.len(g.condition) or #g.condition) > LONG)
	end
	return ui.column {
		class = "chat-goal",
		w_full = true,
		min_w = 0,
		ui.row {
			w_full = true,
			h = ui.raw(24, WHY),
			gap = ui.raw(6, WHY),
			items = "center",
			color = "$text.secondary",
			Icon { name = "target", size = 12 },
			ui.text { locale.t("chat.goal.title"), wrap = false, text_size = ui.raw(12, WHY), color = "$text.secondary" },
			ui.div { grow = 1 },
			ui.presence(function(): string
				return if running(props.chat()) then "stop" else "clear"
			end, function(which: string): Node
				return if which == "stop"
					then action("chat-goal-stop-clear", "chat.goal.stop_and_clear", "chat.goal.stop_and_clear_tip")
					else action("chat-goal-clear", "chat.goal.clear", "chat.goal.clear_tip")
			end),
		},
		ui.text {
			function(): string
				local g = goal()
				return if g then g.condition else ""
			end,
			id = "chat-goal-condition",
			literal = true,
			wrap = true,
			w_full = true,
			min_w = 0,
			mt = ui.raw(2, WHY),
			lines = function(): number
				return if all:get() then 1000 else 2
			end,
			truncate = true,
			weight = "$font.weight.medium",
			color = "$text.primary",
		},
		ui.show(function(): boolean
			local g = goal()
			return g ~= nil and g.paused ~= nil
		end, small(function(): string
			local g = goal()
			return locale.s(if g and g.paused == "cap" then "chat.goal.paused_cap" else "chat.goal.paused_stopped")
		end, {
			id = "chat-goal-paused",
			mt = ui.raw(3, WHY),
			weight = "$font.weight.medium",
			color = function(): string
				return if M.capped(props.chat()) then ASK else "$text.primary"
			end,
		})),
		small(function(): string
			local g = goal()
			if not g or g.turns == 0 or not g.last_reason then
				return locale.s("chat.goal.not_checked")
			end
			return locale.s("chat.goal.checked", { n = g.turns, reason = g.last_reason })
		end, {
			id = "chat-goal-check",
			mt = ui.raw(2, WHY),
			lines = function(): number
				return if all:get() then 1000 else 4
			end,
			truncate = true,
		}),
		ui.show(
			more,
			ui.button {
				id = "chat-goal-more",
				label = function(): string
					return locale.s(if all:get() then "chat.goal.show_less" else "chat.goal.show_all")
				end,
				h = ui.raw(24, WHY),
				p = 0,
				self = "start",
				bg = "#00000000",
				color = "$text.secondary",
				hover = { color = "$text.primary" },
				focus = control.ring,
				on_click = function()
					all:set(not all:peek())
				end,
				ui.text {
					function(): string
						return locale.s(if all:get() then "chat.goal.show_less" else "chat.goal.show_all")
					end,
					wrap = false,
					underline = true,
					text_size = ui.raw(12, WHY),
				},
			}
		),
		ui.show(function(): boolean
			local g = goal()
			return g ~= nil and g.paused ~= nil
		end, small(locale.t("chat.goal.hint_paused"), { id = "chat-goal-hint" })),
	}
end)

local Flash = ui.component(function(props: { chat: string }): Node
	local ring = ui.use_state(0)
	ui.effect(function()
		if M.want:get() ~= props.chat or M.card_chat:get() ~= props.chat then
			return
		end
		M.want:set(nil)
		if motion.reduced_now() then
			return
		end
		ring:set(1)
		anime.animate(ring, { value = 0, delay = FLASH_HOLD_MS, duration = FLASH_FADE_MS, ease = "out(2)" })
	end)
	return ui.div {
		id = "chat-goal-flash",
		absolute = true,
		left = 0,
		top = 0,
		right = 0,
		bottom = 0,
		pointer_events = "none",
		rounded = "$zeron.corner.10",
		border = ui.raw(1.5, WHY),
		border_color = ASK,
		opacity = function(): number
			return ring:get()
		end,
	}
end)

function M.Section(props: { chat: () -> string?, rule: () -> Node }): Node
	return ui.presence(function(): string?
		return props.chat()
	end, function(id: string): Node
		local reduced = motion.reduced_now()
		return ui.column {
			w_full = true,
			min_w = 0,
			ui.column {
				id = "chat-card-goal",
				w_full = true,
				min_w = 0,
				layout = "height",
				layout_clip = true,
				layout_duration = if reduced then 0 else OPEN_MS,
				layout_ease = OPEN_EASE,
				ui.presence(function(): string?
					return if M.of(id) then "goal" else nil
				end, function(): Node
					return ui.column {
						w_full = true,
						min_w = 0,
						ui.column {
							relative = true,
							w_full = true,
							min_w = 0,
							px = ui.raw(10, WHY),
							py = ui.raw(2, WHY),
							M.Body {
								chat = function(): string?
									return id
								end,
							},
							Flash { chat = id },
						},
						props.rule(),
					}
				end, {
					w_full = true,
					min_w = 0,
					enter = if reduced then { opacity = { 0, 1 }, duration = motion.FADE } else { opacity = { 0, 1 }, duration = 180, ease = "outQuad" },
					exit = if reduced then { opacity = 0, duration = motion.FADE } else { opacity = 0, duration = 120, ease = "inQuad" },
				}),
			},
		}
	end, { w_full = true, min_w = 0 })
end

return M
