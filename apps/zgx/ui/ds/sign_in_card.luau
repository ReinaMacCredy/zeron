-- The card that asks the person to sign in to the page an agent's browser tab shows, over the composer.
-- What they type leaves only through `fill`: never into shared state, the chat or an error's words.
--
--   SignInCard.Card { ask = sign_in, fill = function(request, values) return promise end, on_page = …, decline = … }

local Button = require("@self/button")
local Icon = require("@self/icon")
local TextField = require("@self/text_field")
local composer_surface = require("@self/composer_surface")
local locale = require("@self/locale")

local M = {}

local MOCKUP = "the sign-in card, as the mockup's"

export type Ask = { request: string, origin: string, fields: { string }, postsTo: string?, digits: number? }
export type Values = { account: string?, password: string?, code: string? }
export type Props = {
	ask: Ask,
	-- Its promise gives the word for how it went (crates/engine/src/sign_in.rs, `Filled`).
	fill: (request: string, values: Values) -> any,
	on_page: (request: string) -> any,
	decline: (request: string) -> any,
	-- Tells the name the page already shows, if it can.
	account: ((tell: (name: string) -> ()) -> ())?,
	-- Whether its first field takes the keyboard as it appears.
	autofocus: boolean?,
	-- Without its frame, in a panel that has one.
	bare: boolean?,
}

-- An answer under way outlives the card: a switch to another chat and back finds it still busy.
local CARDS = ui.state("sign_in_cards", {} :: { [string]: { busy: boolean?, failure: string? } })

local FAILURES: { [string]: string } = {
	rejected = "rejected",
	elsewhere = "elsewhere",
	moved = "moved",
	gone = "moved",
	scripted = "moved",
	unknown = "unknown",
	offline = "offline",
}

local function s(key: string, args: { [string]: any }?): string
	return locale.s(`ds.sign_in_card.{key}`, args)
end

local function site(origin: string): string
	return (string.gsub(origin, "^https://", ""))
end

-- The line a settled card leaves in the chat, by the status every secret settles with.
function M.settled(status: string, origin: string): string
	return s(if status == "saved" then "filled" else "not_filled", { site = site(origin) })
end

M.Card = ui.component(function(props: Props): Node
	local ask = props.ask
	local has: { [string]: boolean } = {}
	for _, field in ask.fields do
		has[field] = true
	end
	local account = ui.use_state("")
	local secret = ui.use_state("")
	local known = ui.use_state(nil :: string?)
	-- The field typed last: the password or the code, else the account.
	local last_ref = ui.ref()
	if props.account then
		props.account(function(name: string)
			known:set(name)
		end)
	end
	composer_surface.keep_keys()

	local function now(): { busy: boolean?, failure: string? }
		return CARDS:get()[ask.request] or {}
	end
	local function busy(): boolean
		return now().busy == true
	end
	-- (A field gives the keyboard up while its answer is on its way.)
	local answered = busy()
	ui.effect(function()
		local was = answered
		answered = busy()
		if was and not answered and now().failure then
			ui.after(0, function()
				local el = last_ref:peek()
				if el then
					el:focus()
				end
			end)
		end
	end)
	local function typed(): string
		local text = secret:get()
		return if has.code then (string.gsub(text, "[%s%-]", "")) else text
	end
	local function ready(): boolean
		if has.code then
			return typed() ~= "" and (ask.digits == nil or #typed() == ask.digits)
		end
		return if has.password then typed() ~= "" else string.find(account:get(), "%S") ~= nil
	end
	local function answer(send: () -> any)
		if (CARDS:peek()[ask.request] or {}).busy then
			return
		end
		local ok, p = pcall(send)
		account:set("")
		secret:set("")
		if not ok or p == nil then
			CARDS:set_key(ask.request, { failure = "failed" })
			return
		end
		CARDS:set_key(ask.request, { busy = true })
		p:after(function(word: any)
			local why = if type(word) == "string" then FAILURES[word] else nil
			if why then
				CARDS:set_key(ask.request, { failure = why })
			end
		end, function(e: any)
			-- (A host's refusal is a userdata with a message.)
			local why = if type(e) == "table" or type(e) == "userdata" then (e :: any).message else e
			CARDS:set_key(ask.request, { failure = FAILURES[tostring(why)] or "failed" })
		end)
	end
	local function fill()
		if not ready() then
			return
		end
		local values: Values = {
			account = if has.account and account:peek() ~= "" then account:peek() else nil,
			password = if has.password then secret:peek() else nil,
			code = if has.code then typed() else nil,
		}
		answer(function(): any
			return props.fill(ask.request, values)
		end)
	end

	local title = s(if has.code then "code" elseif has.password and not has.account then "password" else "title", { site = site(ask.origin) })
	local function promise(): string
		local name = known:get()
		return s(if has.code then "only_code" elseif not has.password then "only_account" elseif name then "as" else "only", { account = name })
	end

	local function line(text: any, color: any): Node
		return ui.text {
			text,
			literal = true,
			wrap = true,
			min_w = 0,
			text_size = ui.raw(12.5, MOCKUP),
			line_height = ui.raw(17, MOCKUP),
			color = color,
		}
	end
	local function button(id: string, words: string, on_click: () -> ()): Node
		return Button {
			id = `sign-in-{id}`,
			tone = "ghost",
			h = ui.raw(30, MOCKUP),
			border = 1,
			border_color = "$border",
			color = "$text.primary",
			disabled = busy,
			on_click = on_click,
			words,
		}
	end
	local fill_button = Button {
		id = "sign-in-fill",
		shrink = 0,
		busy = busy,
		disabled = function(): boolean
			return busy() or not ready()
		end,
		on_click = fill,
		s("fill"),
	}

	return ui.column {
		id = "sign-in-card",
		class = "sign-in-card",
		role = "group",
		label = title,
		w_full = true,
		gap = ui.raw(10, MOCKUP),
		border = if props.bare then 0 else 1,
		border_color = "$border",
		rounded = "$zeron.corner.14",
		bg = if props.bare then nil else "$background",
		px = "$space.3",
		pt = "$space.3",
		pb = ui.raw(10, MOCKUP),
		ui.row {
			w_full = true,
			gap = ui.raw(10, MOCKUP),
			items = "start",
			ui.div {
				w = ui.raw(30, MOCKUP),
				h = ui.raw(30, MOCKUP),
				shrink = 0,
				items = "center",
				justify = "center",
				rounded = "$zeron.corner.8",
				bg = "$hover",
				Icon { name = "lucide-shield", size = 17 },
			},
			ui.column {
				grow = 1,
				min_w = 0,
				ui.text {
					title,
					literal = true,
					wrap = true,
					min_w = 0,
					text_size = "$font.size.md",
					line_height = ui.raw(18, MOCKUP),
					weight = "$font.weight.semibold",
					color = "$text.primary",
				},
				line(promise, "$text.secondary"),
				if ask.postsTo then line(s("sends_to", { site = site(ask.postsTo) }), "$warning") else nil,
			},
		},
		if has.account and has.password
			then TextField {
				value = account,
				name = s("field.account"),
				placeholder = s("field.account"),
				autofocus = props.autofocus,
				w_full = true,
				disabled = busy,
				on_enter = function()
					local el = last_ref:peek()
					if el then
						el:focus()
					end
				end,
			}
			else nil,
		ui.row {
			w_full = true,
			gap = "$space.2",
			items = "center",
			ui.div {
				grow = 1,
				min_w = 0,
				if has.password or has.code
					then TextField {
						value = secret,
						password = true,
						reveal = if has.password then false else "always",
						name = s(if has.password then "field.password" else "field.code"),
						placeholder = if has.password then s("field.password") elseif ask.digits then s("field.digits", { n = ask.digits }) else s("field.code"),
						inputmode = if has.code then "numeric" else nil,
						input_ref = last_ref,
						autofocus = props.autofocus and not has.account,
						w_full = true,
						disabled = busy,
						on_enter = fill,
					}
					else TextField {
						value = account,
						name = s("field.account"),
						placeholder = s("field.account"),
						input_ref = last_ref,
						autofocus = props.autofocus,
						w_full = true,
						disabled = busy,
						on_enter = fill,
					},
			},
			fill_button,
		},
		ui.show(function(): boolean
			return now().failure ~= nil
		end, line(function(): string
			return s(`why.{now().failure or "failed"}`)
		end, "$warning")),
		ui.row {
			w_full = true,
			gap = ui.raw(6, MOCKUP),
			flex_wrap = true,
			button("on-page", s("on_page"), function()
				answer(function(): any
					return props.on_page(ask.request)
				end)
			end),
			button("not-now", s("not_now"), function()
				answer(function(): any
					return props.decline(ask.request)
				end)
			end),
		},
	}
end)

return M
