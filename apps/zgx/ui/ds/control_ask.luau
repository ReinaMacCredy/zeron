-- The question to use a site or an app, on its own card over the composer:
-- what for, what it means, and Deny, Always, Allow. The composer stays the
-- person's meanwhile, its draft and its Enter not the card's.
--
--   ControlAsk.Over { approval = state, on_answer = fn }

local Icon = require("@self/icon")
local control = require("@self/control")
local locale = require("@self/locale")

local M = {}

export type Choice = { key: string, label: string, answer: string, primary: boolean? }
export type Ask = {
	request: string,
	place: "browser" | "app" | "permission",
	title: string,
	detail: string?,
	risk: string?,
	disclosure: string?,
	choices: { Choice },
	-- Another kind of question, drawn by `M.cards`.
	kind: string?,
}
export type Props = {
	ask: () -> Ask?,
	-- The choice's answer, sent: a promise.
	on_answer: ((answer: string, key: string) -> any)?,
	-- Without its frame, in a panel that has one.
	bare: boolean?,
}

-- What draws each other kind of question: a screen's, which puts it here itself.
M.cards = {} :: { [string]: (ask: any) -> Node }

-- Each question's answer under way, sent or refused, outliving its card: one chat's while another's shows.
local SENT = ui.state("control_asks", {} :: { [string]: { sent: boolean?, failure: string? } })

local function words(text: () -> string, props: { [any]: any }): Node
	props[1] = text
	props.literal = true
	props.wrap = true
	props.text_size = props.text_size or ui.raw(12.5, "the mockup's question")
	props.line_height = props.line_height or ui.raw(17, "the mockup's question")
	return ui.text(props :: any)
end

M.Card = ui.component(function(props: Props): Node
	local last: Ask = props.ask() :: Ask
	local function now(): Ask
		last = props.ask() or last
		return last
	end
	local function mine(): { sent: boolean?, failure: string? }
		return SENT:get()[now().request] or {} :: any
	end
	local function answer(choice: Choice)
		local request = now().request
		if (SENT:peek()[request] or {}).sent then
			return
		end
		local ok, p = false, nil
		if props.on_answer then
			ok, p = pcall(props.on_answer, choice.answer, choice.key)
		end
		if not ok or p == nil then
			SENT:set_key(request, { failure = locale.s("ds.transcript_rows.computer.unsupported") })
			return
		end
		SENT:set_key(request, { sent = true })
		p:after(function() end, function(e: any)
			local why = if type(e) == "table" or type(e) == "userdata" then (e :: any).message else e
			SENT:set_key(request, { failure = locale.s("ds.transcript_rows.computer.failed", { why = tostring(why or "failed") }) })
		end)
	end
	return ui.column {
		id = "control-ask",
		role = "group",
		label = function(): string
			return now().title
		end,
		w_full = true,
		px = "$space.3",
		pt = "$space.3",
		pb = ui.raw(10, "the mockup's question"),
		rounded = "$zeron.corner.14",
		border = if props.bare then 0 else 1,
		border_color = function(): string
			return if now().risk then "$zeron.tone.warning.edge" else "$border.subtle"
		end,
		bg = if props.bare then nil else "$zeron.control.bg",
		ui.row {
			w_full = true,
			gap = ui.raw(10, "the mockup's question"),
			items = "start",
			ui.row {
				w = 30,
				h = 30,
				shrink = 0,
				items = "center",
				justify = "center",
				rounded = "$zeron.corner.8",
				bg = "$hover",
				aria_hidden = true,
				color = function(): string
					return if now().place == "permission" then "$warning" else "$text.primary"
				end,
				Icon { name = (function(): string
					local place = now().place
					return if place == "permission" then "danger-triangle" elseif place == "browser" then "global" else "lucide-monitor"
				end) :: any, size = 17 },
			},
			ui.column {
				grow = 1,
				min_w = 0,
				words(function(): string
					return now().title
				end, { text_size = "$font.size.md", line_height = "$font.line.md", weight = "$font.weight.semibold", color = "$text.primary" }),
				ui.show(function(): boolean
					return (now().detail or "") ~= ""
				end, words(function(): string
					return now().detail or ""
				end, { color = "$text.secondary" })),
				ui.show(function(): boolean
					return now().risk ~= nil
				end, words(function(): string
					return now().risk or ""
				end, { id = "control-ask-risk", color = "$warning" })),
				ui.show(function(): boolean
					return now().disclosure ~= nil
				end, words(function(): string
					return now().disclosure or ""
				end, { id = "control-ask-disclosure", mt = "$space.1", color = "$text.tertiary" })),
			},
		},
		ui.row {
			w_full = true,
			mt = ui.raw(10, "the mockup's question"),
			gap = ui.raw(6, "the mockup's question"),
			items = "center",
			justify = "end",
			flex_wrap = true,
			ui.show(function(): boolean
				return mine().failure ~= nil
			end, words(function(): string
				return mine().failure or ""
			end, { id = "control-ask-failure", grow = 1, min_w = 0, color = "$warning" })),
			ui.each(ui.computed(function(): { Choice }
				return now().choices
			end), function(choice: Choice): Node
				local primary = choice.primary == true
				return ui.button {
					id = `control-ask-{choice.key}`,
					label = choice.label,
					h = 30,
					px = "$space.3",
					shrink = 0,
					rounded = "$zeron.corner.9",
					border = if primary then 0 else 1,
					border_color = "$border.subtle",
					bg = if primary then "$zeron.primary.bg" else "#00000000",
					hover = if primary then { bg = "$zeron.primary.hover", opacity = 0.88 } else { bg = "$hover" },
					active = if primary then { bg = "$zeron.primary.active" } else { bg = "$pressed" },
					color = if primary then "$zeron.primary.text" else "$text.primary",
					text_size = "$font.size.md",
					weight = if primary then "$font.weight.semibold" else nil,
					focus = control.ring,
					disabled = function(): boolean
						return mine().sent == true
					end,
					on_click = function()
						answer(choice)
					end,
					ui.text { choice.label },
				}
			end, {
				key = function(choice: Choice): string
					return `{now().request}:{choice.key}`
				end,
			}),
		},
	}
end)

-- The card while an approval has choices of its own.
function M.Over(props: { approval: State<any>, on_answer: ((answer: string, key: string) -> any)? }): Node
	local function ask(): Ask?
		local a = props.approval:get()
		return if a and a.choices then a else nil
	end
	return ui.presence(function(): string?
		local a = ask()
		return if a then a.request else nil
	end, function(): Node
		local now = props.approval:peek() :: Ask
		local own = if now.kind then M.cards[now.kind] else nil
		-- (A margin of the card's own is taken out of its height here.)
		return ui.div {
			w_full = true,
			pb = ui.raw(10, "the mockup's question"),
			if own then own(now) else M.Card { ask = ask, on_answer = props.on_answer },
		}
	end, {
		w_full = true,
		enter = { opacity = { 0, 1 }, y = { 6, 0 }, duration = 260, ease = "cubicBezier(.2,.8,.2,1)" },
		exit = { opacity = 0, duration = 140 },
	})
end

return M
