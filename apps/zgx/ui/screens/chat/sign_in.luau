-- An agent's question to sign in to the page its browser tab shows, wherever it is asked: over the composer
-- (screens/chat/asks) and among the chats that need the person (screens/chat/waiting).

local ControlAsk = require("@ds/control_ask")
local SignInCard = require("@ds/sign_in_card")
local composer_surface = require("@ds/composer_surface")
local boundary = require("@app/screens/shell/boundary")
local route = require("@app/screens/shell/route")
local store = require("@app/screens/chat/store")
local Pages = require("@app/screens/panel/page_view")
local Presence = require("@app/screens/panel/browser_presence")
local Stage = require("@app/screens/panel/stage")

local M = {}

local OFFERED = "(() => { const o = globalThis.__zeronOffer; return o ? {origin: o.origin, account: String(o.account || '').replace(/[\\p{Default_Ignorable_Code_Point}\\p{Bidi_Control}]/gu, '')} : null; })()"

-- The message that led here leaves the caret in the message box, where a password would stand in clear text. A draft there keeps it, and so does the panel.
local function takes_caret(): boolean
	local panel: any = boundary.load("@app/screens/panel")
	return route.current:peek().name == "session" and composer_surface.empty ~= nil and composer_surface.empty() and not (panel and panel.has_keyboard())
end

-- `show`: brings the chat to the window first, where another one is there.
function M.card(chat: string, a: any, show: (() -> ())?): Node
	local ask = table.clone(a.sign_in)
	ask.request = a.request
	return SignInCard.Card {
		ask = ask,
		bare = show ~= nil,
		autofocus = show == nil and takes_caret(),
		-- (From the page itself: the question is stored and synced, so it only says that no name is asked for.)
		account = function(tell: (name: string) -> ())
			local tab = Presence.tab_of(chat, true)
			local web = if tab then Pages.page(tab) else nil
			if web then
				web:eval(OFFERED, function(offer: any)
					if type(offer) == "table" and offer.origin == ask.origin and type(offer.account) == "string" and offer.account ~= "" then
						tell(offer.account)
					end
				end)
			end
		end,
		fill = function(request: string, values: any): any
			return store.answer_sign_in(chat, request, values)
		end,
		on_page = function(request: string): any
			local tab = Presence.tab_of(chat, true)
			if tab then
				Presence.take(tab)
			end
			if show then
				show()
				-- (The stage takes the page to the chat in front, which this one is only from the next frame.)
				ui.after(0, function()
					Stage.move(chat, "panel")
				end)
			else
				Stage.move(chat, "panel")
			end
			return store.answer_sign_in(chat, request)
		end,
		decline = function(request: string): any
			return store.answer_secret(chat, request)
		end,
	}
end

ControlAsk.cards.sign_in = function(ask: any): Node
	return M.card(ask.chat, ask)
end

return M
