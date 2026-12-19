local function settle(app: any)
	app:frames(30)
end

local function open(app: any, id: string)
	app:command(`go_{id}`)
	settle(app)
end

local function pick_mode(app: any, mode: string)
	app:click('role:button "Attach"')
	settle(app)
	app:click(`#composer-mode-{mode}`)
	settle(app)
end

test("a message typed in a session goes to it, and shows at once", function()
	local app = mount("chat_fixture.luau")
	app:resize(900, 700)
	open(app, "s2")
	app:type("role:textbox", "Ship it")
	app:key("Enter")
	settle(app)
	expect(app:wait('~"Ship it"', { timeout_ms = 1000 })).to_be(true)
	expect(app:state("calls")).to_contain("send:s2:Ship it")
	expect(app:text("role:textbox")).to_be("")
end)

test("a new chat is made in the project, sent its first message, and opened", function()
	local app = mount("chat_fixture.luau")
	app:resize(900, 700)
	app:command("go_home")
	settle(app)
	app:type("role:textbox", "Start the release")
	app:key("Enter")
	settle(app)
	local calls = app:state("calls")
	expect(calls).to_contain("create:atlas:")
	local made = calls:match("made_id:([^,]+)")
	expect(calls).to_contain(`send:{made}:Start the release`)
	expect(calls).to_contain(`open:{made}`)
	expect(calls:find(`open:{made}`, 1, true) < calls:find(`send:{made}`, 1, true)).to_be(true)
	expect(app:wait('~"Start the release"', { timeout_ms = 2000 })).to_be(true)
end)

test("an approval shows in the composer, allowed once", function()
	local app = mount("chat_fixture.luau")
	app:resize(900, 700)
	open(app, "s1")
	app:command("ask_approval")
	settle(app)
	expect(app:has('~"rm -rf build"')).to_be(true)
	expect(app:has('role:button "Always allow"')).to_be(false)
	app:click('role:button "Allow"')
	settle(app)
	expect(app:state("calls")).to_contain("approve:s1:r1:once")
	expect(app:wait('~"rm -rf build"', { gone = true, timeout_ms = 2000 })).to_be(true)
end)

local function running_with(app: any): string
	local s = app:state("chat.session") or {}
	return `{s.harness or "-"}|{s.model or "-"}`
end

local function configured(app: any, id: string): boolean
	return string.find(app:state("calls") or "", `configure:{id}:`, 1, true) ~= nil
end

test("a model picked in a session lands on it at once", function()
	local app = mount("chat_fixture.luau")
	app:resize(900, 700)
	app:command("catalog_grows")
	settle(app)
	open(app, "s2")
	expect(app:state("chat_model")).to_be("sonnet")
	-- Another agent's model: the call goes, the agent with it.
	app:set_state("chat_model", "gpt")
	settle(app)
	expect(app:state("chat_model")).to_be("gpt")
	expect(configured(app, "s2")).to_be(true)
	expect(app:state("calls")).to_contain("configure:s2:")
	expect(app:state("calls")).to_contain("harness")
	-- The chat keeps it: another chat shows its own, and back it's there.
	open(app, "s1")
	expect(app:state("chat_model")).to_be("opus")
	expect(app:state("chat_effort")).to_be("high")
end)

test("⌘= and ⌘− step the composer's effort along its model's levels, held at the ends", function()
	local app = mount("chat_fixture.luau")
	app:resize(900, 700)
	open(app, "s1")
	expect(app:state("chat_effort")).to_be("high")
	local seen = {}
	for _, cmd in { "effort_up", "effort_down", "effort_down", "effort_down" } do
		app:command(cmd)
		settle(app)
		table.insert(seen, app:state("chat_effort"))
	end
	expect(table.concat(seen, " ")).to_be("high medium low low")
	expect(app:state("stepped")).to_be(true)
	expect(configured(app, "s1")).to_be(true)
end)

-- How many words the model chip is drawn as: more while a label rolls.
local function chip_words(app: any): number
	local _, n = string.gsub(app:tree('role:button "Model"'), "\n", "")
	return n
end

test("the chip's effort rolls on ⌘−, its panel shut, and another chat's is there at once", function()
	local app = mount("chat_fixture.luau")
	app:resize(900, 700)
	open(app, "s1")
	app:frames(60)
	local at_rest = chip_words(app)
	app:command("effort_down")
	app:frames(3)
	expect(chip_words(app) > at_rest).to_be(true)
	app:frames(60)
	local settled = chip_words(app)
	open(app, "s2")
	app:frames(3)
	expect(chip_words(app) <= settled).to_be(true)
end)

test("what a chat shows on arriving is not written back to it", function()
	local app = mount("chat_fixture.luau")
	app:resize(900, 700)
	open(app, "s2")
	open(app, "s1")
	open(app, "s2")
	settle(app)
	expect(configured(app, "s1")).to_be(false)
	expect(configured(app, "s2")).to_be(false)
end)

-- A chat with history asks before a model lands (Zeron's switch dialog): 1 or
-- Enter says yes, 2 or Escape no, and yes leaves its divider.
local function asked(app: any): boolean
	for line in app:tree():gmatch("[^\n]+") do
		if line:find("#model-switch ", 1, true) and not line:find(" hidden", 1, true) then
			return true
		end
	end
	return false
end

local function shown(app: any, target: string): boolean
	for line in app:tree():gmatch("[^\n]+") do
		if line:find(target .. " ", 1, true) and not line:find(" hidden", 1, true) then
			return true
		end
	end
	return false
end

test("a pick on a chat with history asks first; yes lands it with its divider", function()
	local app = mount("chat_fixture.luau")
	app:resize(900, 700)
	app:command("catalog_grows")
	settle(app)
	open(app, "s1")
	app:click('#chat-composer >> role:button "Model"')
	settle(app)
	app:click("#model-picker-title")
	settle(app)
	app:click('role:option "Sonnet"')
	settle(app)
	expect(asked(app)).to_be(true)
	expect(app:has('~"Switch model?"')).to_be(true)
	expect(app:state("chat_model")).to_be("opus")
	-- No: nothing changed, and the picker is back.
	app:key("2")
	settle(app)
	expect(asked(app)).to_be(false)
	expect(app:state("chat_model")).to_be("opus")
	expect(configured(app, "s1")).to_be(false)
	expect(shown(app, "#model-picker-title")).to_be(true)
	-- Another agent's model: the provider's words, and yes.
	app:click("#model-picker-title")
	settle(app)
	app:click('role:option "GPT-5.5"')
	settle(app)
	expect(asked(app)).to_be(true)
	expect(app:has('~"Switch provider?"')).to_be(true)
	expect(app:has('~"starts from a text copy of this chat"')).to_be(true)
	-- The provider kept is named, as Zeron's `pick_foreign_model` names it.
	expect(app:has('~"No, keep Claude"')).to_be(true)
	expect(app:has('~"Keep Claude for this chat."')).to_be(true)
	expect(app:has('~"A divider marks where Claude stopped."')).to_be(true)
	app:key("1")
	settle(app)
	expect(app:state("chat_model")).to_be("gpt")
	expect(app:state("calls")).to_contain("note")
	expect(shown(app, "#model-picker-title")).to_be(false)
	-- The keys back to the draft once the dialog has gone.
	app:wait("#a-moment-passes", { timeout_ms = 500 })
	settle(app)
	expect(app:tree('role:textbox "Message"')).to_contain(" focused")
end)
local function asking_for_sonnet(app: any)
	app:resize(900, 700)
	open(app, "s1")
	app:click('#chat-composer >> role:button "Model"')
	settle(app)
	app:click("#model-picker-title")
	settle(app)
	app:click('role:option "Sonnet"')
	settle(app)
	expect(asked(app)).to_be(true)
end

test("Escape on the switch dialog says no: nothing lands, the picker is back", function()
	local app = mount("chat_fixture.luau")
	asking_for_sonnet(app)
	app:key("Escape")
	settle(app)
	expect(asked(app)).to_be(false)
	expect(app:state("chat_model")).to_be("opus")
	expect(configured(app, "s1")).to_be(false)
	expect(shown(app, "#model-picker-title")).to_be(true)
end)

test("Enter on the switch dialog answers for the option focused: Tab to No, Enter, nothing lands", function()
	local app = mount("chat_fixture.luau")
	asking_for_sonnet(app)
	app:key("Tab")
	settle(app)
	expect(app:tree("#model-switch-no")).to_contain(" focused")
	app:key("Enter")
	settle(app)
	expect(asked(app)).to_be(false)
	expect(app:state("chat_model")).to_be("opus")
	expect(configured(app, "s1")).to_be(false)
	expect(shown(app, "#model-picker-title")).to_be(true)
end)

test("a chat holding only a handoff, or whose transcript hasn't come, has history: a pick asks", function()
	local app = mount("chat_fixture.luau")
	app:resize(900, 700)
	app:command("handed_over")
	open(app, "s5")
	app:click('#chat-composer >> role:button "Model"')
	settle(app)
	app:click("#model-picker-title")
	settle(app)
	app:click('role:option "Sonnet"')
	settle(app)
	expect(asked(app)).to_be(true)
	expect(configured(app, "s5")).to_be(false)
	app:key("2")
	settle(app)
	app:key("Escape")
	settle(app)
	open(app, "s6")
	app:click('#chat-composer >> role:button "Model"')
	settle(app)
	app:click("#model-picker-title")
	settle(app)
	app:click('role:option "Sonnet"')
	settle(app)
	expect(asked(app)).to_be(true)
	expect(configured(app, "s6")).to_be(false)
	app:key("2")
	settle(app)
	app:key("Escape")
	settle(app)
	open(app, "s2")
	app:command("transcript_coming")
	settle(app)
	app:click('#chat-composer >> role:button "Model"')
	settle(app)
	app:click("#model-picker-title")
	settle(app)
	app:click('role:option "Opus"')
	settle(app)
	expect(asked(app)).to_be(true)
	expect(configured(app, "s2")).to_be(false)
end)

test("a model new to the engine is told once, in Zeron's words; one already standing isn't", function()
	local app = mount("chat_fixture.luau")
	app:resize(900, 700)
	settle(app)
	app:command("catalog_announces")
	settle(app)
	local told = app:state("chat_models_announced")
	expect(told.title).to_be("New model available")
	expect(told.body).to_be("Codex · GPT-6 Sol")
	app:command("catalog_announces")
	settle(app)
	told = app:state("chat_models_announced")
	expect(told.title).to_be("New models available")
	expect(told.body).to_be("Codex · GPT-6 Sol mini, GPT-6 Luna")
	expect(told.seen).to_be(2)
	-- A window first looking with them there: another window told them.
	app:set_state("chat_models_announced", { seen = -1 })
	app:command("catalog_announces")
	settle(app)
	told = app:state("chat_models_announced")
	expect(told.title).to_be_nil()
	expect(told.seen).to_be(3)
end)

test("Stop interrupts the running turn", function()
	local app = mount("chat_fixture.luau")
	app:resize(900, 700)
	open(app, "s1")
	app:command("start_reply")
	settle(app)
	app:click('role:button "Stop"')
	settle(app)
	expect(app:state("calls")).to_contain("interrupt:s1")
end)

test("words inserted from elsewhere land in the draft, with the keys", function()
	local app = mount("chat_fixture.luau")
	app:resize(900, 700)
	settle(app)
	app:type("role:textbox", "Look at")
	app:command("insert_words")
	settle(app)
	expect(app:text("role:textbox")).to_be("Look at\nsrc/chat.rs")
end)

test("@ lists the session's files as it's typed, and a pick lands in the draft", function()
	local app = mount("chat_fixture.luau")
	app:resize(900, 700)
	open(app, "s1")
	-- (`@chat.`: `@chat` alone also lists "Short chat" first, under Threads, as gpui does.)
	app:type('role:textbox "Message"', "Look at @chat.")
	app:wait("#never-shown", { timeout_ms = 300 })
	settle(app)
	expect(app:state("calls")).to_contain("search:s1:chat.")
	expect(app:wait('role:option ~"chat.rs"', { timeout_ms = 2000 })).to_be(true)
	expect(app:has('role:option ~"main.rs"')).to_be(false)
	app:key("Enter")
	settle(app)
	expect(app:text('role:textbox "Message"')).to_contain("chat.rs")
end)

test("an @ pick goes out as Zeron's file mention", function()
	local app = mount("chat_fixture.luau")
	app:resize(900, 700)
	open(app, "s2")
	-- (`@chat.`: `@chat` alone lists "Long chat" first, under Threads.)
	app:type('role:textbox "Message"', "Look at @chat.")
	app:wait("#never-shown", { timeout_ms = 300 })
	settle(app)
	expect(app:wait('role:option ~"chat.rs"', { timeout_ms = 2000 })).to_be(true)
	app:key("Enter")
	settle(app)
	expect(app:text('role:textbox "Message"')).to_contain(`{string.rep("\u{a0}", 6)}chat.rs{string.rep("\u{a0}", 2)}`)
	app:key("Enter")
	settle(app)
	expect(app:wait('~"Look at"', { timeout_ms = 1000 })).to_be(true)
	app:wait("#never-shown", { timeout_ms = 100 })
	expect(app:state("calls")).to_contain("send:s2:Look at [chat.rs](zeron-file:src/chat.rs)")
end)

test("a file mention link escapes its name and encodes its path, as production's", function()
	local shared = require("../screens/chat/file_links")
	expect(shared.link("src/a file#[x].rs")).to_be("[a file#\\[x\\].rs](zeron-file:src/a%20file%23%5Bx%5D.rs)")
	expect(shared.link("src/components/", true)).to_be("[components](zeron-file:src/components/)")
	expect(shared.path_of("zeron-file:src/a%20file%23%5Bx%5D.rs")).to_be("src/a file#[x].rs")
	expect(shared.path_of("zeron-file:src/components/")).to_be("src/components/")
	expect(shared.path_of("zeron-file:../a.rs")).to_be(nil)
	expect(shared.path_of("zeron-file:/etc/passwd")).to_be(nil)
	expect(shared.path_of("https://example.com")).to_be(nil)
end)

test("a queued message edits in the composer and saves, the draft put back", function()
	local app = mount("chat_fixture.luau")
	app:resize(900, 700)
	open(app, "s1")
	app:type('role:textbox "Message"', "My own draft")
	app:command("queue_one")
	settle(app)
	-- (Its actions show under the pointer.)
	-- (The deck's Queue, opened from its folded pill.)
	app:click('role:button "Open Queue"')
	app:frames(30)
	app:hover('role:listitem "1. Queued words"')
	settle(app)
	app:click('role:button "Edit"')
	settle(app)
	expect(app:state("calls")).to_contain("queue_edit:s1:q1")
	expect(app:text('role:textbox "Message"')).to_be("Queued words")
	app:key("Backspace")
	app:click('role:button "Save to queue"')
	settle(app)
	expect(app:state("calls")).to_contain("queue_finish:s1:q1:commit:Queued word")
	expect(app:text('role:textbox "Message"')).to_be("My own draft")
end)

test("a queued message's edit stays with its chat through opening another, and saves there", function()
	local app = mount("chat_fixture.luau")
	app:resize(900, 700)
	open(app, "s1")
	app:type('role:textbox "Message"', "My own draft")
	app:command("queue_one")
	settle(app)
	app:click('role:button "Open Queue"')
	app:frames(30)
	app:hover('role:listitem "1. Queued words"')
	settle(app)
	app:click('role:button "Edit"')
	settle(app)
	app:key("Backspace")
	settle(app)
	open(app, "s2")
	expect(app:state("calls")).never.to_contain("queue_finish:")
	expect(app:has("~\"Your edit wasn't saved\"")).to_be(false)
	expect(app:text('role:textbox "Message"')).to_be("")
	open(app, "s1")
	expect(app:text('role:textbox "Message"')).to_be("Queued word")
	app:frames(30)
	app:click('role:button "Save to queue"')
	settle(app)
	expect(app:state("calls")).to_contain("queue_finish:s1:q1:commit:Queued word")
	expect(app:has("~\"Your edit wasn't saved\"")).to_be(false)
	expect(app:text('role:textbox "Message"')).to_be("My own draft")
end)

test("Enter saving a queued row brings back the draft set aside, as Save does", function()
	local app = mount("chat_fixture.luau")
	app:resize(900, 700)
	open(app, "s1")
	app:type('role:textbox "Message"', "My own draft")
	app:command("queue_one")
	settle(app)
	-- (The deck's Queue, opened from its folded pill.)
	app:click('role:button "Open Queue"')
	app:frames(30)
	app:hover('role:listitem "1. Queued words"')
	settle(app)
	app:click('role:button "Edit"')
	settle(app)
	app:key("Enter")
	settle(app)
	expect(app:state("calls")).to_contain("queue_finish:s1:q1:commit:Queued words")
	expect(app:text('role:textbox "Message"')).to_be("My own draft")
end)

test("opening a session never hands it the new chat's model", function()
	local app = mount("chat_fixture.luau")
	app:resize(900, 700)
	settle(app)
	app:set_state("chat_model", "opus")
	settle(app)
	app:command("model_less")
	app:command("go_s3")
	settle(app)
	expect(app:state("calls")).never.to_contain("configure:s3")
	-- A choice made there lands on it.
	app:set_state("chat_model", "sonnet")
	settle(app)
	expect(app:state("calls")).to_contain("configure:s3")
end)

test("a session with no model on an agent not listed yet shows no other chat's model, and its send moves no agent", function()
	local app = mount("chat_fixture.luau")
	app:resize(900, 700)
	open(app, "s1")
	expect(app:state("chat_model")).to_be("opus")
	app:command("model_less")
	open(app, "s3")
	app:set_state("test_patch", { harness = "codex" })
	app:command("patch_open")
	settle(app)
	expect(app:state("chat_model")).to_be_nil()
	app:type('role:textbox "Message"', "Hey")
	app:key("Enter")
	app:wait("#never-shown", { timeout_ms = 400 })
	settle(app)
	expect(app:state("calls")).to_contain("send:s3:Hey")
	expect(app:state("calls")).never.to_contain("took:s3")
	expect(app:state("calls")).never.to_contain("configure:s3")
end)

test("⌘↩ sends under \"mod_enter\", where ↩ breaks the line", function()
	local app = mount("chat_fixture.luau")
	app:resize(900, 700)
	open(app, "s2")
	app:set_state("settings_send_with", "mod_enter")
	settle(app)
	app:type("role:textbox", "Line one")
	app:key("Enter")
	settle(app)
	expect(app:state("calls")).never.to_contain("send:s2")
	expect(app:text("role:textbox")).to_contain("\n")
	app:key("cmd+Enter")
	app:wait("#never-shown", { timeout_ms = 400 })
	settle(app)
	expect(app:state("calls")).to_contain("send:s2:Line one")
	app:set_state("settings_send_with", "enter")
	settle(app)
	app:type("role:textbox", "Two")
	app:key("Enter")
	app:wait("#never-shown", { timeout_ms = 400 })
	settle(app)
	expect(app:state("calls")).to_contain("send:s2:Two")
end)

test("Escape stops the running agent only with the setting on", function()
	local app = mount("chat_fixture.luau")
	app:resize(900, 700)
	open(app, "s1")
	app:command("start_reply")
	settle(app)
	app:type("role:textbox", "x")
	app:key("Backspace")
	app:key("Escape")
	settle(app)
	expect(app:state("calls")).never.to_contain("interrupt:s1")
	expect(app:tree():find('textbox "[^"\n]*" focused')).to_be(nil)
	app:set_state("settings_escape_stops", true)
	settle(app)
	app:click("role:textbox")
	app:key("Escape")
	settle(app)
	expect(app:state("calls")).to_contain("interrupt:s1")
	app:set_state("settings_escape_stops", false)
end)

test("a compact transcript folds each reply's work into one group, its reply shown", function()
	local app = mount("chat_fixture.luau")
	app:resize(960, 640)
	open(app, "s8")
	expect(app:has('~"First I\'ll look around the tests."')).to_be(true)
	app:set_state("settings_compact_transcript", true)
	settle(app)
	expect(app:has('role:button "Worked for 12s"')).to_be(true)
	expect(app:has('~"First I\'ll look around the tests."')).to_be(false)
	expect(app:has('~"It passes now"')).to_be(true)
	app:click('role:button "Worked for 12s"')
	settle(app)
	expect(app:wait('~"First I\'ll look around the tests."', { timeout_ms = 1000 })).to_be(true)
	expect(app:has('role:button "Ran 1 command · read 1 file"')).to_be(true)
	app:set_state("settings_compact_transcript", false)
	settle(app)
	expect(app:has('role:button "Worked for 12s"')).to_be(false)
end)

local function chip(app: any): (number?, { [string]: number })
	local tree = app:tree('role:button "Model"')
	local w: number? = nil
	local texts: { [string]: number } = {}
	for line in tree:gmatch("[^\n]+") do
		if not w then
			w = tonumber(line:match(" %-?%d+,%-?%d+ (%d+)x%d+"))
		end
		local s, x = line:match('text "([^"]*)" (%-?%d+),')
		if s and not line:find("hidden") then
			texts[s] = tonumber(x)
		end
	end
	return w, texts
end

test("a model's name rolls into place: the chip eases once, and nothing moves as the roll lets go", function()
	local app = mount("chat_fixture.luau")
	app:resize(900, 700)
	open(app, "s2")
	app:click('role:button "Model"')
	app:frames(30)
	local before = chip(app)
	app:set_state("chat_model", "opus")
	local widths: { number } = {}
	local last_rolling: { [string]: number }? = nil
	local settled_at: number? = nil
	for f = 1, 90 do
		app:wait("#never-shown", { timeout_ms = 16 })
		local w, texts = chip(app)
		table.insert(widths, w or 0)
		if texts["O"] then
			last_rolling = texts
		elseif texts["Opus"] and last_rolling and not settled_at then
			settled_at = f
			expect(texts["Opus"]).to_be(last_rolling["O"])
		end
	end
	expect(settled_at ~= nil).to_be(true)
	local final = widths[#widths]
	expect(final ~= before).to_be(true)
	local reached: number? = nil
	for i, w in widths do
		if not reached and math.abs(w - final) <= 1 then
			reached = i
		end
		if reached then
			expect(math.abs(w - final) <= 1).to_be(true)
		end
	end
	local grows = final > (before :: number)
	for i = 2, #widths do
		if grows then
			expect(widths[i] >= widths[i - 1] - 1).to_be(true)
		else
			expect(widths[i] <= widths[i - 1] + 1).to_be(true)
		end
	end
end)

-- A passage selected in the conversation: tests/chat_annotations (Zeron's
-- annotation pill took the old Mention and Attach's place).

local function box_of(app: any, sel: string, pattern: string): { x: number, y: number, w: number, h: number }?
	for line in app:tree(sel):gmatch("[^\n]+") do
		if line:find(pattern, 1, true) then
			local x, y, w, h = line:match(" (%-?%d+),(%-?%d+) (%d+)x(%d+)")
			if x then
				return { x = tonumber(x) :: number, y = tonumber(y) :: number, w = tonumber(w) :: number, h = tonumber(h) :: number }
			end
		end
	end
	return nil
end

test("a command of five lines is one line in its row, and opened shows them all", function()
	local app = mount("chat_fixture.luau")
	app:resize(960, 700)
	open(app, "s6")
	app:command("script_turn_raw")
	settle(app)
	local ran = box_of(app, "#transcript", "button \"Ran echo") :: any
	local words = box_of(app, "#transcript", "text \"echo '--- extension-ish") :: any
	local used = box_of(app, "#transcript", "button \"Used github.search_issues\"") :: any
	expect(ran ~= nil and words ~= nil and used ~= nil).to_be(true)
	expect(ran.h).to_be(26)
	expect(words.h < 24).to_be(true)
	expect(words.y >= ran.y and words.y + words.h <= ran.y + ran.h).to_be(true)
	expect(used.y).to_be(ran.y + ran.h + 2)

	app:command("script_turn")
	settle(app)
	local rows = {}
	for line in app:tree("#transcript"):gmatch("[^\n]+") do
		local id = line:match("^%s*(@%d+) button \"Ran echo")
		if id then
			table.insert(rows, id)
		end
	end
	expect(#rows).to_be(2)
	app:click(rows[2])
	settle(app)
	local block = nil :: any
	for line in app:tree("#transcript"):gmatch("[^\n]+") do
		if line:find("text \"echo '--- extension-ish", 1, true) then
			local x, y, w, h = line:match(" (%-?%d+),(%-?%d+) (%d+)x(%d+)")
			if h and (tonumber(h) or 0) > 28 then
				block = { id = line:match("(@%d+)"), x = tonumber(x), y = tonumber(y), w = tonumber(w), h = tonumber(h) }
			end
		end
	end
	expect(block ~= nil).to_be(true)
	local full = app:text(block.id)
	expect(string.find(full, "--- issues", 1, true) ~= nil).to_be(true)
	expect(block.h >= 5 * 13 and block.h <= 5 * 19).to_be(true)
	local opened = nil :: any
	local nth = 0
	for line in app:tree("#transcript"):gmatch("[^\n]+") do
		local id = line:match("^%s*(@%d+) button \"Ran echo")
		if id then
			nth += 1
			if nth == 2 then
				opened = id
			end
		end
	end
	expect(opened ~= nil).to_be(true)
	local ran2 = box_of(app, "#transcript", opened) :: any
	local after = nil :: any
	local seen = false
	for line in app:tree("#transcript"):gmatch("[^\n]+") do
		if line:find(opened, 1, true) then
			seen = true
		elseif seen and line:find("button \"Used github.search_issues\"", 1, true) then
			local _, y = line:match(" (%-?%d+),(%-?%d+) ")
			after = tonumber(y)
			break
		end
	end
	expect(after ~= nil and after >= block.y + block.h).to_be(true)
	expect(ran2.h).to_be(26)
	app:click(opened)
	settle(app)
	local tall = false
	for line in app:tree("#transcript"):gmatch("[^\n]+") do
		local h = line:match("text \"echo '%-%-%- extension%-ish.* %-?%d+,%-?%d+ %d+x(%d+)")
		if h and (tonumber(h) or 0) > 28 then
			tall = true
		end
	end
	expect(tall).to_be(false)
end)

test("project files added to the chat are chips, sent where they are", function()
	local app = mount("chat_fixture.luau")
	app:resize(900, 700)
	open(app, "s2")
	app:command("add_to_chat")
	app:command("add_to_chat")
	settle(app)
	expect(app:count('#chat-composer >> ~"lib.rs"')).to_be(1)
	expect(app:has('#chat-composer >> ~"notes.md"')).to_be(true)
	app:type("role:textbox", "Look at these")
	app:key("Enter")
	settle(app)
	expect(app:wait('~"Look at these"', { timeout_ms = 1000 })).to_be(true)
	settle(app)
	local calls = app:state("calls")
	expect(calls).to_contain("att:/tmp/atlas/src/lib.rs|host")
	expect(calls).to_contain("att:/tmp/atlas/docs/notes.md|host")
end)

local function searching(app: any): boolean
	for line in app:tree():gmatch("[^\n]+") do
		if line:find('textbox "Search', 1, true) and not line:find(" hidden", 1, true) then
			return true
		end
	end
	return false
end
local function listed(app: any): boolean
	for line in app:tree():gmatch("[^\n]+") do
		if line:find(" dialog ", 1, true) and not line:find(" hidden", 1, true) then
			return true
		end
	end
	return false
end

test("the model picker opens on its panel, the list a press away", function()
	local app = mount("chat_fixture.luau")
	app:resize(900, 700)
	open(app, "s2")
	app:click('role:button "Model"')
	settle(app)
	expect(listed(app)).to_be(true)
	expect(searching(app)).to_be(false)
	-- A press on the panel's title goes to the list.
	app:click("#model-picker-title")
	settle(app)
	expect(searching(app)).to_be(true)
	app:key("Escape")
	settle(app)
	expect(listed(app)).to_be(true)
	expect(searching(app)).to_be(false)
	app:key("Escape")
	settle(app)
	expect(listed(app)).to_be(false)
	-- Closed, the keys are the draft's again.
	expect(app:tree('role:textbox "Message"')).to_contain(" focused")
	-- A press outside closes it too.
	app:click('role:button "Model"')
	settle(app)
	expect(listed(app)).to_be(true)
	app:click("#transcript")
	settle(app)
	expect(listed(app)).to_be(false)
end)

test("a model's options are picked under it in the composer's picker", function()
	local app = mount("chat_fixture.luau")
	app:resize(900, 700)
	open(app, "s2")
	app:set_state("chat_model", "fusion")
	settle(app)
	app:click('role:button "Model"')
	settle(app)
	expect(app:has('role:button "Lead"')).to_be(true)
	app:click('role:button "Lead"')
	settle(app)
	app:click('role:option ~"GPT-6 Sol"')
	settle(app)
	expect(((app:state("chat_options") or {}) :: any).lead).to_be("sol")
	app:key("Escape")
	settle(app)
	app:type("role:textbox", "Go")
	app:key("Enter")
	settle(app)
	expect(app:wait('~"Go"', { timeout_ms = 1000 })).to_be(true)
	-- It landed on the chat as it was picked.
	expect(app:state("calls")).to_contain("configure:s2:")
	expect(app:state("calls")).to_contain("model=fusion")
	expect(app:error()).to_be(nil)
end)

test("a project's picture shows as one when the project is on this computer", function()
	local app = mount("chat_fixture.luau")
	app:resize(900, 700)
	open(app, "s2")
	app:command("add_picture_to_chat")
	app:command("add_far_picture_to_chat")
	settle(app)
	local here, far = nil :: string?, nil :: string?
	for line in app:tree("#chat-composer"):gmatch("[^\n]+") do
		if line:find('"zgx.png"', 1, true) and not here then
			here = line
		elseif line:find('"logo.png"', 1, true) and not far then
			far = line
		end
	end
	expect(here ~= nil and far ~= nil).to_be(true)
	-- The picture is a tile of 120; the other a file's tile of 56.
	local w_here = tonumber(string.match(here :: string, " %-?%d+,%-?%d+ (%d+)x%d+"))
	local w_far = tonumber(string.match(far :: string, " %-?%d+,%-?%d+ (%d+)x%d+"))
	expect(w_here).to_be(120)
	expect(w_far).to_be(56)
	expect(app:error()).to_be(nil)
end)

test("the model picker opens from a shortcut", function()
	local app = mount("chat_fixture.luau")
	app:resize(900, 700)
	open(app, "s2")
	local function listed(): boolean
		for line in app:tree():gmatch("[^\n]+") do
			if line:find(" dialog ", 1, true) and not line:find(" hidden", 1, true) then
				return true
			end
		end
		return false
	end
	expect(listed()).to_be(false)
	app:command("open_model_picker")
	settle(app)
	expect(app:state("calls")).to_contain("model_picker:true")
	expect(listed()).to_be(true)
	expect(app:has('role:button "Medium · Sonnet · Change model"')).to_be(true)
	app:key("cmd+-")
	settle(app)
	expect(app:has('role:button "Low · Sonnet · Change model"')).to_be(true)
end)

test("the model picker opens from a shortcut after the composer is swapped", function()
	local app = mount("composer_count_fixture.luau")
	app:command("overlap")
	app:frames(2)
	expect(app:state("calls")).to_be("none:false,swapped:true,gone:false,floor:0")
	app:command("legacy")
	app:frames(2)
	expect(app:state("calls")).to_contain("true:true,counted:true,false:false")
	expect(app:error()).to_be(nil)
end)

test("an agent's completion settings decide what $ and / open", function()
	local app = mount("chat_fixture.luau")
	app:resize(900, 700)
	open(app, "s2")
	local function popup(): boolean
		for line in app:tree():gmatch("[^\n]+") do
			if line:find("mention-popover", 1, true) and not line:find(" hidden", 1, true) then
				return true
			end
		end
		return false
	end
	local function lists(name: string): boolean
		for line in app:tree():gmatch("[^\n]+") do
			if line:find(`"{name}"`, 1, true) and line:find("option", 1, true) and not line:find(" hidden", 1, true) then
				return true
			end
		end
		return false
	end
	local function typed(text: string)
		app:set_state("chat.composer.text", "")
		settle(app)
		app:type('role:textbox "Message"', text)
		settle(app)
	end
	typed("$")
	expect(popup()).to_be(true)
	expect(lists("Code Review")).to_be(true)
	typed("/")
	expect(lists("/review")).to_be(true)
	expect(lists("Code Review")).to_be(false)
	app:set_state("settings_skill_completion", { ["claude-code"] = { dollar = false, separate = false } })
	settle(app)
	typed("$")
	expect(popup()).to_be(false)
	typed("/")
	expect(lists("/review")).to_be(true)
	expect(lists("Code Review")).to_be(true)
	app:set_state("settings_skill_completion", { codex = { dollar = false } })
	settle(app)
	typed("$")
	expect(popup()).to_be(true)
end)

test("a dropped GIF or HEIC is a file chip, with no script error", function()
	local app = mount("chat_fixture.luau")
	app:resize(900, 700)
	open(app, "s2")
	app:command("drop_pictures")
	settle(app)
	local function chip_w(name: string): number
		for line in app:tree("#chat-composer"):gmatch("[^\n]+") do
			if line:find(`"{name}"`, 1, true) then
				return tonumber(string.match(line, " %-?%d+,%-?%d+ (%d+)x%d+")) or 0
			end
		end
		return 0
	end
	-- A picture is a tile of 120; a file's is 56.
	expect(chip_w("Image 3.png")).to_be(120)
	expect(chip_w("spin.gif")).to_be(56)
	expect(chip_w("photo.heic")).to_be(56)
	expect(app:error()).to_be(nil)
end)

test("review comments go with the message as Zeron's block", function()
	local app = mount("chat_fixture.luau")
	app:resize(900, 700)
	open(app, "s2")
	app:command("leave_comments")
	settle(app)
	expect(app:has('#chat-composer >> role:button ~"2 comments"')).to_be(true)
	app:click('role:textbox "Message"')
	app:key("Enter")
	settle(app)
	app:wait("#never-shown", { timeout_ms = 300 })
	settle(app)
	expect(app:state("calls")).to_contain(
		"send:s2:Address the review comments below.\n\nReview comments (each cites the workspace file and line it belongs to):\n- src/app.rs:12: Rename this.\n  It reads badly.\n- docs/guide.md:3: Typo here.\n  And here."
	)
	expect(app:has('#transcript >> ~"2 comments"')).to_be(true)
end)

test("a chat mentioned (a session dropped from the sidebar) goes as production's chat link", function()
	local links = require("../screens/chat/chat_links")
	expect(links.link("Brief  Hello\nInteraction", "0fd51606-ab")).to_be("[Brief Hello Interaction](zeron-chat:0fd51606-ab)")
	expect(links.link("a [b] `c` \\d", "x1")).to_be("[a \\[b\\] \\`c\\` \\\\d](zeron-chat:x1)")
	expect(links.link("t", "../etc")).to_be(nil)
	local app = mount("chat_fixture.luau")
	app:resize(900, 700)
	open(app, "s2")
	app:command("mention_s1")
	app:command("mention_s1")
	settle(app)
	app:type('role:textbox "Message"', "Compare with")
	app:key("Enter")
	settle(app)
	app:wait("#never-shown", { timeout_ms = 100 })
	local calls = app:state("calls")
	expect(calls).to_contain("send:s2:Compare with\n\nChats attached:\n- [")
	expect(calls).to_contain("](zeron-chat:s1)")
	local _, n = string.gsub(calls, "zeron%-chat:s1", "")
	expect(n).to_be(1)
end)

test("a chat's footer shows its own branch, fixed, not the new chat's picker", function()
	local app = mount("chat_fixture.luau")
	app:resize(900, 700)
	app:command("go_s2")
	app:frames(30)
	app:command("session_in_worktree")
	app:frames(30)
	expect(app:state("calls")).to_contain("refs:/tmp/atlas-wt/pr:here")
	expect(app:wait('~"zeron/readme-pr"', { timeout_ms = 2000 })).to_be(true)
	-- Its chip names the folder it works in; its panel, where that is: the worktree, not the project's own folder.
	expect(app:text("#composer-folder[1]")).to_be("Atlas")
	app:click("#composer-folder-glyph")
	app:frames(30)
	expect(app:tree("#composer-folder-menu")).to_contain('#composer-folder-path "/tmp/atlas-wt/pr"')
	app:key("Escape")
	app:frames(30)
	-- No picker: nothing called Branch to open.
	expect(app:has('role:button "Branch"')).to_be(false)
	app:command("go_home")
	app:frames(30)
	expect(app:has('role:button "Branch"')).to_be(true)
	expect(app:error()).to_be(nil)
end)

test("Mission picked from + in a session is its config, Plan mode off in the same write, and comes back with the chat", function()
	local app = mount("chat_fixture.luau")
	app:resize(900, 700)
	open(app, "s1")
	app:command("offer_missions")
	app:set_state("chat_plan", true)
	settle(app)
	pick_mode(app, "mission")
	expect(app:state("calls")).to_contain("configure:s1:mission=by_role/asks;plan=false")
	expect(app:state("chat_plan")).to_be(false)
	app:click("#composer-mission-agents")
	app:click("#composer-mission-approve")
	settle(app)
	expect(app:state("calls")).to_contain("configure:s1:mission=same/runs")
	open(app, "s2")
	expect(app:state("chat_mission")).to_be(false)
	expect(app:state("calls")).never.to_contain("configure:s2")
	open(app, "s1")
	expect(app:state("chat_mission").same_agents).to_be(true)
	app:click("#composer-mode-off")
	settle(app)
	expect(app:state("calls")).to_contain("configure:s1:mission=off")
	pick_mode(app, "mission")
	expect(app:state("chat_mission").same_agents).to_be(false)
end)

test("Plan picked from + turns Mission off in the same write, and Tandem turns Plan and Mission off in its own", function()
	local app = mount("chat_fixture.luau")
	app:resize(900, 700)
	open(app, "s1")
	app:command("offer_missions")
	settle(app)
	pick_mode(app, "mission")
	pick_mode(app, "plan")
	expect(app:state("calls")).to_contain("configure:s1:mission=off;plan=true")
	expect(app:state("chat_mission")).to_be(false)
	app:command("offer_tandem")
	settle(app)
	pick_mode(app, "tandem")
	expect(app:state("calls")).to_contain("configure:s1:plan=false;tandem=claude-code/sonnet/medium")
	pick_mode(app, "mission")
	expect(app:state("calls")).to_contain("configure:s1:mission=by_role/asks;tandem=off")
	pick_mode(app, "tandem")
	expect(app:state("calls")).to_contain("configure:s1:mission=off;tandem=claude-code/sonnet/medium")
	pick_mode(app, "plan")
	expect(app:state("calls")).to_contain("configure:s1:plan=true;tandem=off")
	pick_mode(app, "tandem")
	open(app, "s2")
	expect(app:state("chat_tandem")).to_be(false)
	expect(app:state("calls")).never.to_contain("configure:s2")
	open(app, "s1")
	expect(app:tree("#composer-mode-token")).to_contain('"Tandem"')
	-- A pair the chat already holds, with no reasoning or one its model lacks, is shown, not written back.
	local function writes(): number
		return select(2, string.gsub(app:state("calls"), "configure:", ""))
	end
	local before = writes()
	app:set_state("test_patch", { tandem = { model = "claude-code/sonnet" } })
	app:command("patch_open")
	settle(app)
	app:set_state("test_patch", { tandem = { model = "claude-code/sonnet", effort = "max" } })
	app:command("patch_open")
	settle(app)
	expect(writes()).to_be(before)
	expect(app:state("chat_tandem").effort).to_be("max")
	expect(app:state("composer_tandem_last")).to_be(nil)
end)

test("+ offers Mission only where a mission is offered, and a chat without it sends none", function()
	local app = mount("chat_fixture.luau")
	app:resize(900, 700)
	open(app, "s1")
	app:click('role:button "Attach"')
	settle(app)
	expect(app:has("#composer-mode-plan")).to_be(true)
	expect(app:has("#composer-mode-mission")).to_be(false)
	app:key("Escape")
	settle(app)
	app:command("offer_missions")
	settle(app)
	pick_mode(app, "mission")
	expect(app:tree("#composer-mode-token")).to_contain('"Mission"')
	app:set_state("test_patch", { mission_offered = false })
	app:command("patch_open")
	settle(app)
	expect(app:has("#composer-mode-token")).to_be(false)
	app:type("role:textbox", "Just a thread")
	app:key("Enter")
	settle(app)
	expect(app:state("calls")).to_contain("send:s1:Just a thread")
	expect(app:state("calls")).never.to_contain("send_mission")
end)

test("Mission's Size menu picks a plan size, Option+Tab steps it, and the size goes out with the mission", function()
	local app = mount("chat_fixture.luau")
	app:resize(900, 700)
	open(app, "s1")
	app:command("offer_missions")
	settle(app)
	expect(app:has("#composer-mission-size")).to_be(false)
	pick_mode(app, "mission")
	expect(app:tree("#composer-mission-size")).to_contain('button "Size: Medium"')
	app:click("#composer-mission-size")
	settle(app)
	expect(app:has('role:option ~"Small"')).to_be(true)
	expect(app:has('~"up to 5 steps"')).to_be(true)
	expect(app:has('~"no limit"')).to_be(true)
	expect(app:has('~"next size"')).to_be(true)
	app:click('role:option ~"Large"')
	settle(app)
	expect(app:state("calls")).to_contain("configure:s1:mission=by_role/asks/large")
	expect(app:state("chat_mission").size).to_be("large")
	app:click('role:textbox "Message"')
	app:key("alt+Tab")
	settle(app)
	expect(app:state("chat_mission").size).to_be("unlimited")
	app:key("alt+Tab")
	settle(app)
	expect(app:state("chat_mission").size).to_be("small")
	app:key("alt+shift+Tab")
	settle(app)
	expect(app:state("chat_mission").size).to_be("unlimited")
	expect(app:state("calls")).to_contain("configure:s1:mission=by_role/asks/unlimited")
	expect(app:tree("#composer-mode-token")).to_contain('"Mission"')
	expect(app:error()).to_be(nil)
end)

test("a new chat's Mission or Tandem goes out with its first message", function()
	local app = mount("chat_fixture.luau")
	app:resize(900, 700)
	app:command("go_new")
	app:command("offer_missions")
	settle(app)
	pick_mode(app, "mission")
	expect(app:has('role:button "Start mission"')).to_be(true)
	app:type('role:textbox "Message"', "Rework the checkout")
	app:key("Enter")
	settle(app)
	expect(app:state("calls")).to_contain("send_mission:by_role/asks")
	expect(app:state("calls")).never.to_contain("send_tandem")
	app:command("go_new")
	settle(app)
	pick_mode(app, "tandem")
	app:type('role:textbox "Message"', "Fix the parser")
	app:key("Enter")
	settle(app)
	expect(app:state("calls")).to_contain("send_tandem:claude-code/sonnet/medium")
end)

test("Shift+Tab in the composer steps through the modes offered, its token showing, and moves focus as before where only One is", function()
	local app = mount("chat_fixture.luau")
	app:resize(900, 700)
	open(app, "s1")
	app:command("offer_missions")
	app:set_state("test_patch", { device = "mac" })
	app:command("patch_open")
	settle(app)
	app:click('role:textbox "Message"')
	app:key("shift+Tab")
	settle(app)
	expect(app:state("chat_plan")).to_be(true)
	expect(app:tree("#composer-mode-token")).to_contain('"Plan"')
	app:key("shift+Tab")
	settle(app)
	expect(app:state("chat_plan")).to_be(false)
	expect(app:state("chat_compare")).to_be(true)
	expect(app:tree("#composer-mode-token")).to_contain('"Compare"')
	expect(app:has("#composer-compare-stack")).to_be(true)
	expect(#app:state("chat_compare_agents")).to_be(2)
	app:key("shift+Tab")
	settle(app)
	expect(app:state("chat_compare")).to_be(false)
	expect(app:state("calls")).to_contain("configure:s1:mission=by_role/asks")
	expect(app:tree("#composer-mode-token")).to_contain('"Mission"')
	expect(app:tree('role:textbox "Message"')).to_contain(" focused")
	app:key("shift+Tab")
	settle(app)
	expect(app:state("calls")).to_contain("configure:s1:mission=off")
	expect(app:has("#composer-mode-token")).to_be(false)
	pick_mode(app, "mission")
	expect(app:tree('role:textbox "Message"')).to_contain(" focused")

	app = mount("chat_fixture.luau")
	app:resize(900, 700)
	open(app, "s1")
	app:command("agent_without_plan")
	settle(app)
	app:click('role:textbox "Message"')
	app:key("shift+Tab")
	settle(app)
	expect(app:state("chat_plan")).to_be(false)
	expect(app:tree('role:textbox "Message"')).never.to_contain(" focused")
end)

test("Compare: Send asks the agents picked and goes back to One; the card under the prompt shows each agent, Open, Keep and Retry", function()
	local app = mount("chat_fixture.luau")
	app:resize(1100, 800)
	open(app, "s2")
	app:set_state("test_patch", { device = "mac" })
	app:command("patch_open")
	settle(app)
	pick_mode(app, "compare")
	app:type('role:textbox "Message"', "Review the heroes")
	app:key("Enter")
	settle(app)
	expect(app:state("calls")).to_contain("start_compare:s2:Review the heroes:")
	expect(app:state("calls")).never.to_contain("send:s2:Review the heroes")
	expect(app:state("chat_compare")).to_be(false)
	expect(app:text('role:textbox "Message"')).to_be("")
	app:command("compare")
	settle(app)
	expect(app:has("#compare-card-c1")).to_be(true)
	local card = app:tree("#compare-card-c1")
	expect(card).to_contain("Claude Code")
	expect(card).to_contain("Codex")
	expect(card).to_contain("+1 file")
	expect(card).to_contain("Failed: signed out of Grok")
	app:click("#compare-column-q3 >> .compare-retry")
	settle(app)
	expect(app:state("calls")).to_contain("retry_compare:q3")
	app:click("#compare-column-q2 >> .compare-keep")
	settle(app)
	expect(app:state("calls")).to_contain("keep_compare:q2")
	app:command("compare_kept")
	settle(app)
	local kept = app:tree("#compare-card-c1")
	expect(kept).to_contain("Kept Codex's answer · merged hero-directions.md · 2 not kept")
	expect(kept).to_contain("From Codex · GPT 6.1 Terra")
	expect(kept).to_contain("The whole answer of q2.")
	expect(app:has("#compare-column-q1")).to_be(false)
	app:click("#compare-card-c1 >> .compare-undo")
	settle(app)
	expect(app:state("calls")).to_contain("undo_keep:q2")
	expect(app:error()).to_be(nil)

	app = mount("chat_fixture.luau")
	app:resize(1100, 800)
	open(app, "s2")
	app:set_state("test_patch", { device = "mac" })
	app:command("patch_open")
	settle(app)
	app:set_state("test_compare_refused", true)
	pick_mode(app, "compare")
	app:type('role:textbox "Message"', "Hold this")
	app:key("Enter")
	settle(app)
	expect(app:state("calls")).to_contain("start_compare:s2:Hold this:")
	expect(app:text('role:textbox "Message"')).to_be("Hold this")
	expect(app:state("chat_compare")).to_be(true)
	expect(#app:state("chat_compare_agents")).to_be(2)
	app:set_state("test_compare_refused", false)
	app:command("attach_odd")
	settle(app)
	app:key("Enter")
	settle(app)
	expect(app:tree()).to_contain("Compare sends words only")
	expect(app:text('role:textbox "Message"')).to_contain("Hold this")

	app = mount("chat_fixture.luau")
	app:resize(1100, 800)
	open(app, "s2")
	app:set_state("test_patch", { device = "mac" })
	app:command("patch_open")
	settle(app)
	pick_mode(app, "compare")
	app:type('role:textbox "Message"', "While it runs")
	app:command("start_reply")
	settle(app)
	app:key("Enter")
	settle(app)
	expect(app:state("calls")).never.to_contain("start_compare:s2:While it runs")
	expect(app:state("calls")).never.to_contain("send:s2:While it runs")
	expect(app:text('role:textbox "Message"')).to_be("While it runs")
	expect(app:error()).to_be(nil)
end)

test("Compare from the new chat page makes the chat first, with no message, and asks the agents in it", function()
	local app = mount("chat_fixture.luau")
	app:resize(1100, 800)
	app:command("go_new")
	settle(app)
	pick_mode(app, "compare")
	app:type('role:textbox "Message"', "Try three layouts")
	app:key("Enter")
	settle(app)
	local calls = app:state("calls")
	expect(calls).to_contain("made_id:new1")
	expect(calls).to_contain("rename:new1:Try three layouts")
	expect(calls).to_contain("start_compare:new1:Try three layouts:")
	expect(calls).never.to_contain("send:new1")
	expect(app:error()).to_be(nil)
end)
