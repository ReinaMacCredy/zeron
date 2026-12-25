ui.theme.strict("warn")
local ds = require("@ds")
ds.setup()
local SignInCard = require("@ds/sign_in_card")

local kind = ui.state("test_sign_in", "both")
local calls = ui.state("test_sign_in_calls", "")
local outcome = ui.state("test_sign_in_outcome", "rejected")

local ASKS: { [string]: any } = {
	both = { request = "r-both", origin = "https://shop.example", fields = { "account", "password" } },
	known = { request = "r-known", origin = "https://shop.example", fields = { "password" }, postsTo = "http://shop.example" },
	account = { request = "r-account", origin = "https://accounts.shop.example:8443", fields = { "account" } },
	code = { request = "r-code", origin = "https://shop.example", fields = { "code" }, digits = 6, postsTo = "https://pay.example" },
}

local function sent(line: string): any
	calls:set(`{calls:peek()}{line};`)
	if outcome:peek() == "throws" then
		error("no host")
	end
	local how = outcome:peek()
	return {
		after = function(_self: any, ok: (any) -> (), bad: (any) -> ())
			ui.after(200, function()
				if how == "offline" then
					bad({ message = how })
				else
					ok(how)
				end
			end)
		end,
	}
end

return ui.column {
	w = 640,
	p = "$space.4",
	gap = "$space.4",
	bg = "$background",
	ui.presence(function(): string
		return kind:get()
	end, function(which: string): Node
		return SignInCard.Card {
			ask = ASKS[which],
			account = if which == "known"
				then function(tell)
					tell("you@shop.example")
				end
				else nil,
			fill = function(request, values)
				return sent(`{request}|{values.account or "-"}|{values.password or "-"}|{values.code or "-"}`)
			end,
			on_page = function(request)
				return sent(`{request} on the page`)
			end,
			decline = function(request)
				return sent(`{request} not now`)
			end,
		}
	end, { w_full = true }),
	ui.text { SignInCard.settled("saved", "https://shop.example"), id = "settled" },
	ui.text { SignInCard.settled("cancelled", "https://shop.example"), id = "not-settled" },
}
