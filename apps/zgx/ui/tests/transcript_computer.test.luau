-- Computer use on ui/chat_fixture.luau, from the engine's records as
-- src/chat.rs writes them: what it asks, on the composer (`computer_asks`,
-- `computer_asks_front`) and how that's answered; the row an answer settles
-- to, and the engine's notes, in the transcript (`computer_turn`).

local function computer(): any
	local app = mount("chat_fixture.luau")
	app:resize(1100, 2400)
	app:command("go_s2")
	app:frames(20)
	app:command("computer_turn")
	app:frames(40)
	expect(app:error()).to_be(nil)
	return app
end

local ASK = "#chat-composer >> #control-ask"
local function asks(which: string): any
	local app = computer()
	app:command(which)
	app:frames(30)
	expect(app:error()).to_be(nil)
	return app
end

local function x_of(app: any, sel: string): number
	return tonumber(string.match(app:tree(sel), "^@%d+ [^\n]- (%d+),%d+ %d+x%d+")) or -1
end

test("computer: a question to use an app is a card on the composer: what for, the risk, the first-use words, Deny, Always allow, then Allow filled; the reply keeps only what one came to", function()
	local app = asks("computer_asks")
	for _, w in {
		"Let the agent use Ghostty?",
		"It sees and controls Ghostty windows in the background.",
		"Zeron could run commands that change files and settings on this Mac.",
		"Computer use lets Zeron use apps on your computer.",
		"Deny",
		"Always",
		"Allow in this chat",
	} do
		expect(`{w}: {app:has(`{ASK} >> ~"{w}"`)}`).to_be(`{w}: true`)
	end
	local deny, always, allow = x_of(app, "#control-ask-deny"), x_of(app, "#control-ask-always"), x_of(app, "#control-ask-allow")
	expect(deny < always and always < allow).to_be(true)
	expect(app:has('#transcript >> "Let the agent use Ghostty?"')).to_be(false)
	expect(app:has('#transcript >> "Allowed once"')).to_be(true)
end)

test("computer: a sign-in is a card on the composer, sent to the page once and kept nowhere; the reply has only the line it came to", function()
	local app = computer()
	app:type('role:textbox "Message"', "Use the staging tab")
	app:command("sign_in_asks")
	app:frames(30)
	local card = "#chat-composer >> #sign-in-card"
	expect(app:has(card)).to_be(true)
	expect(app:text('role:textbox "Message"')).to_be("Use the staging tab")
	expect(app:has('#transcript >> ~"shop.example"')).to_be(false)
	app:fill(`{card} >> role:textbox "Email or username"`, "you@shop.example")
	app:fill(`{card} >> role:textbox "Password"`, "hunter2")
	app:click("#transcript")
	app:frames(5)
	expect(app:state("calls")).never.to_contain("sign_in:")
	app:click("#sign-in-fill")
	app:frames(5)
	expect(app:state("calls")).to_contain("sign_in:s2:req-s1:you@shop.example|hunter2|-")
	expect(app:tree("#chat-composer")).never.to_contain("hunter2")
	app:command("sign_in_settles")
	app:frames(30)
	expect(app:has(card)).to_be(false)
	expect(app:has('#transcript >> "Filled in on shop.example"')).to_be(true)
	expect(app:error()).to_be(nil)
end)

test("computer: the composer stays the person's while it asks: the draft stands, Enter sends it and answers nothing", function()
	local app = computer()
	app:type('role:textbox "Message"', "Use the staging tab")
	app:command("computer_asks")
	app:frames(30)
	expect(app:text('role:textbox "Message"')).to_be("Use the staging tab")
	app:key("Enter")
	app:frames(10)
	expect(app:state("calls")).to_contain("Use the staging tab")
	expect(app:state("calls")).never.to_contain("computer:s2")
	expect(app:has(ASK)).to_be(true)
end)

test("computer: Allow answers the engine with its label, once; the first-use words go once one was allowed", function()
	local app = computer()
	app:set_state("settings_computer", { approvedOnce = false })
	app:command("computer_asks")
	app:frames(30)
	app:click("#control-ask-allow")
	app:frames(20)
	app:click("#control-ask-deny")
	app:frames(20)
	expect(app:state("calls") .. ",").to_contain("computer:s2:req-c1:q1:Allow,")
	expect(app:state("calls")).never.to_contain("req-c1:q1:Deny")
	expect(app:state("settings_computer").approvedOnce).to_be(true)
	expect(app:has("#control-ask-disclosure")).to_be(false)
end)

test("computer: Always allow sends the app's own label", function()
	local app = asks("computer_asks")
	app:click("#control-ask-always")
	app:frames(20)
	expect(app:state("calls")).to_contain("computer:s2:req-c1:q1:Always allow Ghostty")
end)

test("computer: an answer that fails says so on the card, and its buttons stay", function()
	local app = asks("computer_asks")
	app:command("computer_fail_next")
	app:click("#control-ask-deny")
	app:frames(20)
	expect(app:tree(ASK)).to_contain("Answer failed: offline")
	app:click("#control-ask-deny")
	app:frames(20)
	expect(app:state("calls")).to_contain("computer:s2:req-c1:q1:Deny")
end)

test("computer: to bring an app to the front it asks there too, and the engine's answer turns it into its row", function()
	local app = asks("computer_asks_front")
	expect(app:tree(ASK)).to_contain("Bring Safari to the front?")
	expect(app:tree(ASK)).to_contain("Zeron needs it in front to type.")
	expect(app:has("#control-ask-disclosure")).to_be(false)
	expect(x_of(app, "#control-ask-no") < x_of(app, "#control-ask-allow")).to_be(true)
	app:click("#control-ask-allow")
	app:frames(20)
	app:click("#control-ask-allow")
	app:frames(20)
	local _, sent = string.gsub(app:state("calls"), "computer:s2:req%-f1:qf:Allow for this turn", "")
	expect(sent).to_be(1)
	app:command("computer_settle")
	app:frames(40)
	expect(app:has(ASK)).to_be(false)
	expect(app:has('#transcript >> "You allowed Safari to come to the front"')).to_be(true)
end)

test("computer: the engine's notes are gpui's: Revoked, Paused and Left open as rows; Unavailable, Setup and Computer is off as cards", function()
	local app = computer()
	for _, w in {
		"Desktop access revoked by you (Esc)",
		"Paused while you used Safari",
		"Left 2 Ghostty windows open",
		"Computer is unavailable for this turn",
		"The desktop host is offline.",
		"Computer control needs setup",
		"Computer is off for ordinary turns",
		"Send this request with /computer-use to let the agent use the desktop once.",
	} do
		expect(`{w}: {app:has(`#transcript >> "{w}"`)}`).to_be(`{w}: true`)
	end
	expect(app:has("#computer-card-cs4:row")).to_be(true)
	expect(app:has("#computer-card-cs5:row")).to_be(true)
	expect(app:has("#computer-card-cs2:row")).to_be(false)
	expect(app:has("#computer-action-cs4:row")).to_be(false)
end)

test("computer: Use for this request puts /computer-use before the draft and takes the keyboard there", function()
	local app = computer()
	app:click("#computer-action-ca1:d1")
	app:frames(10)
	expect(app:state("chat.composer.text")).to_be("/computer-use ")
	app:set_state("chat.composer.text", "open notes")
	app:frames(5)
	app:click("#computer-action-ca1:d1")
	app:frames(10)
	expect(app:state("chat.composer.text")).to_be("/computer-use open notes")
	app:click("#computer-action-ca1:d1")
	app:frames(10)
	expect(app:state("chat.composer.text")).to_be("/computer-use open notes")
end)

test("computer: Find counts a settled row's words, and not the composer's question", function()
	local app = asks("computer_asks")
	local function tally(q: string): string
		app:command("find_open")
		for _ = 1, 4 do
			app:wait("#never-shown", { timeout_ms = 20 })
			app:frames(5)
		end
		app:fill('role:textbox "Find"', q)
		for _ = 1, 4 do
			app:wait("#never-shown", { timeout_ms = 20 })
			app:frames(5)
		end
		return app:tree("#chat-find"):match('text "(%d+ of %d+)"') or app:tree("#chat-find"):match('text "(No results)"') or ""
	end
	expect(tally("Let the agent use")).to_be("No results")
	expect(tally("Allowed once")).to_be("1 of 1")
end)