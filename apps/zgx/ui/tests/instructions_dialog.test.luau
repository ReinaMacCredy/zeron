local SIDE = "#shell-sidebar"

local function eventually(app: any, ok: () -> boolean): boolean
	for _ = 1, 300 do
		if ok() then
			return true
		end
		app:wait('"never shown, only waited past"', { timeout_ms = 50 })
	end
	return ok()
end

local function open(): any
	local app = mount("instructions_fixture.luau")
	app:set_state("live_column", true)
	app:resize(1200, 800)
	app:frames(30)
	app:command("instructions.folders")
	app:frames(5)
	app:click(`{SIDE} >> role:button "Tidy the tests"`)
	expect(app:wait("#sidecar", { timeout_ms = 15000 })).to_be(true)
	app:frames(10)
	return app
end

local ROW = '#sidecar >> role:button "Instructions"'

local function row_says(app: any, words: string): boolean
	return eventually(app, function(): boolean
		return app:has(ROW) and string.find(app:tree(ROW), words, 1, true) ~= nil
	end)
end

local function first_line(app: any, target: string): string
	return string.match(app:tree(target), "^[^\n]*") or ""
end

local function dialog_open(app: any): boolean
	return eventually(app, function(): boolean
		return app:has("#instructions-dialog") and not string.find(first_line(app, "#instructions-dialog"), " hidden", 1, true)
	end)
end

local function dialog_gone(app: any): boolean
	local gone = eventually(app, function(): boolean
		return not app:has("#instructions-dialog") or string.find(first_line(app, "#instructions-dialog"), " hidden", 1, true) ~= nil
	end)
	app:frames(15)
	return gone
end

local function shows(app: any, target: string): boolean
	return eventually(app, function(): boolean
		return app:has(target) and not string.find(first_line(app, target), " hidden", 1, true)
	end)
end

local function open_card(): any
	local app = mount("instructions_fixture.luau")
	app:resize(1200, 800)
	app:frames(30)
	app:command("instructions.folders")
	app:frames(5)
	app:click(`{SIDE} >> role:button "Tidy the tests"`)
	app:frames(20)
	app:click("#chat-toggle-card")
	expect(shows(app, "#chat-card-instructions")).to_be(true)
	return app
end

local CARD_ROW = "#chat-card-instructions"

local function click_card_row(app: any)
	if not app:has(CARD_ROW) or string.find(first_line(app, CARD_ROW), " hidden", 1, true) then
		app:click("#chat-toggle-card")
		expect(shows(app, CARD_ROW)).to_be(true)
	end
	app:click(CARD_ROW)
end

test("instructions: unsaved lines survive closing the dialog, the Sidecar row says so, and Save writes the file", function()
	local app = open()
	expect(row_says(app, "Add")).to_be(true)
	app:click(ROW)
	expect(dialog_open(app)).to_be(true)
	expect(app:tree("#instructions-tabs")).to_contain("Not created")
	expect(app:text("#instructions-status")).to_contain("CLAUDE.md")
	expect(app:text("#instructions-status")).to_contain("Created when you save")
	app:type("#instructions-first", "Run make test before you commit.")
	app:key("Enter")
	expect(eventually(app, function(): boolean
		return app:has("#instructions-add")
	end)).to_be(true)
	expect(app:text("#instructions-status")).to_contain("Unsaved changes")
	app:key("Escape")
	expect(dialog_gone(app)).to_be(true)
	expect(row_says(app, "Unsaved")).to_be(true)

	app:click(`{SIDE} >> role:button "Write the docs"`)
	expect(row_says(app, "Add")).to_be(true)
	app:click(ROW)
	expect(dialog_open(app)).to_be(true)
	app:frames(15)
	expect(app:text("#instructions-status")).to_contain("AGENTS.md")
	expect(app:has("#instructions-first")).to_be(true)
	expect(app:tree("#instructions-dialog")).never.to_contain("Run make test before you commit.")
	app:key("Escape")
	expect(dialog_gone(app)).to_be(true)
	app:click(`{SIDE} >> role:button "Tidy the tests"`)
	expect(row_says(app, "Unsaved")).to_be(true)

	app:click(ROW)
	expect(dialog_open(app)).to_be(true)
	expect(app:tree("#instructions-dialog")).to_contain("Run make test before you commit.")
	app:key("cmd+s")
	expect(dialog_gone(app)).to_be(true)
	expect(app:state("test_instructions_calls")).to_be("create:CLAUDE.md,write:CLAUDE.md")
	expect(eventually(app, function(): boolean
		return app:has('role:status >> "Instructions saved."')
	end)).to_be(true)
	expect(app:has('role:status >> "New sessions will use them. To use them in this session, run /compact."')).to_be(true)
	expect((app:state("test_instructions_disk") :: any)["CLAUDE.md"]).to_be("- Run make test before you commit.\n")
	expect(row_says(app, "CLAUDE.md")).to_be(true)
	expect(app:error()).to_be_nil()
end)

test("instructions: Stop, or closing the dialog, stops a draft on the host; a failed draft says why; a landed draft shows each line and its file", function()
	local app = open()
	app:click(ROW)
	expect(dialog_open(app)).to_be(true)
	app:click("#instructions-draft")
	expect(shows(app, "#instructions-drafting")).to_be(true)
	app:click("#instructions-stop")
	expect(shows(app, "#instructions-first")).to_be(true)
	app:frames(15)
	expect(app:state("test_instructions_calls")).to_be("draft:CLAUDE.md,stop")

	app:click("#instructions-draft")
	expect(shows(app, "#instructions-drafting")).to_be(true)
	app:key("Escape")
	expect(dialog_gone(app)).to_be(true)
	expect(app:state("test_instructions_calls")).to_be("draft:CLAUDE.md,stop,draft:CLAUDE.md,stop")
	expect(row_says(app, "Add")).to_be(true)

	app:click(ROW)
	expect(dialog_open(app)).to_be(true)
	app:frames(15)
	app:click("#instructions-draft")
	app:frames(5)
	app:command("instructions.draft_fails")
	expect(eventually(app, function(): boolean
		return app:has("#instructions-error") and string.find(app:text("#instructions-error"), "No agent on this device can draft instructions.", 1, true) ~= nil
	end)).to_be(true)
	expect(shows(app, "#instructions-first")).to_be(true)
	app:frames(15)
	app:click("#instructions-draft")
	app:frames(5)
	app:command("instructions.draft_lands")
	expect(eventually(app, function(): boolean
		return app:has("#instructions-dialog") and string.find(app:tree("#instructions-dialog"), "Checkout lives in src/checkout/.", 1, true) ~= nil
	end)).to_be(true)
	local tree = app:tree("#instructions-dialog")
	expect(tree).to_contain("Drafted by Haiku 4.5. Check each line before you save.")
	expect(tree).to_contain("Makefile")
	expect(tree).to_contain("README.md")
	expect(app:error()).to_be_nil()
end)

test("instructions: a Lines edit saves only that line, survives a trip to Source and a conflict, and a new CLAUDE.md beside AGENTS.md starts with its import", function()
	local app = open()
	app:command("instructions.agents_md")
	app:click(ROW)
	expect(dialog_open(app)).to_be(true)
	app:frames(15)
	expect(row_says(app, "AGENTS.md")).to_be(true)
	expect(app:text("#instructions-status")).to_contain("AGENTS.md")
	expect(app:text("#instructions-status")).to_contain("in /work/atlas")
	expect(app:tree("#instructions-dialog")).to_contain("Edit in Source")
	app:fill('#instructions-dialog >> "Line"[1]', "Run make preview first.")
	app:frames(5)
	expect(app:text("#instructions-status")).to_contain("Unsaved changes")
	app:click('#instructions-view >> "Source"')
	app:frames(20)
	app:click('#instructions-view >> "Lines"')
	app:frames(20)
	expect(app:text("#instructions-status")).to_contain("Unsaved changes")

	app:click("#instructions-tab-CLAUDE.md")
	app:frames(20)
	expect(app:tree("#instructions-dialog")).to_contain("Claude reads AGENTS.md through this line")
	app:type("#instructions-first", "Ask before adding a payment provider.")
	app:key("Enter")
	app:frames(10)
	app:command("instructions.agents_md_changes")
	app:click("#instructions-save")
	expect(shows(app, "#instructions-conflict")).to_be(true)
	expect(app:text("#instructions-conflict")).to_contain("AGENTS.md changed on disk.")
	expect(dialog_open(app)).to_be(true)
	expect((app:state("test_instructions_disk") :: any)["AGENTS.md"]).to_be("# Atlas, changed elsewhere\n")
	expect(app:tree("#instructions-save")).to_contain("disabled")
	app:key("cmd+s")
	app:frames(15)
	expect(app:state("test_instructions_calls")).to_be("write:AGENTS.md")
	expect((app:state("test_instructions_disk") :: any)["AGENTS.md"]).to_be("# Atlas, changed elsewhere\n")
	app:click('#instructions-conflict >> role:button "Keep mine"')
	expect(eventually(app, function(): boolean
		return not app:has("#instructions-conflict")
	end)).to_be(true)
	app:click("#instructions-save")
	expect(dialog_gone(app)).to_be(true)
	local disk = app:state("test_instructions_disk") :: any
	expect(disk["AGENTS.md"]).to_be("# Atlas\n\n## Build\n- Run make preview first.\n- Run make test before you commit.\n  It needs the fake payment server.\n\n```sh\nmake test\n```\n")
	expect(disk["CLAUDE.md"]).to_be("@AGENTS.md\n\n- Ask before adding a payment provider.\n")
	expect(row_says(app, "2 files")).to_be(true)
	expect(app:error()).to_be_nil()
end)

test("instructions: the nudge under a finished reply drafts on the harness's tab at once, and its dismissal holds for the project", function()
	local app = open()
	app:set_state("fixture.chats", {
		a3 = {
			session = { id = "a3", state = "ready", model = "opus" },
			messages = { { id = "a3-0", role = "user", text = "Add a checkout button." }, { id = "a3-m", role = "assistant", text = "The cart page now has a checkout button." } },
		},
	})
	app:click(`{SIDE} >> role:button "Write the docs"`)
	app:frames(10)
	app:click(`{SIDE} >> role:button "Tidy the tests"`)
	expect(shows(app, "#instructions-nudge")).to_be(true)
	expect(app:tree("#instructions-nudge")).to_contain("Save how this project works for next time?")
	app:click("#instructions-nudge-draft")
	expect(dialog_open(app)).to_be(true)
	expect(app:state("test_instructions_calls")).to_be("draft:CLAUDE.md")
	app:key("Escape")
	expect(dialog_gone(app)).to_be(true)
	expect(app:state("test_instructions_calls")).to_be("draft:CLAUDE.md,stop")
	app:click("#instructions-nudge-dismiss")
	expect(eventually(app, function(): boolean
		return not app:has("#instructions-nudge")
	end)).to_be(true)
	expect((app:state("screens/instructions/store.luau::instructions_nudge_dismissed") :: any).atlas).to_be(true)

	app = open()
	app:set_state("fixture.chats", {
		a3 = {
			session = { id = "a3", state = "ready", model = "opus" },
			messages = { { id = "a3-0", role = "user", text = "Add a checkout button." }, { id = "a3-m", role = "assistant", text = "The cart page now has a checkout button." } },
		},
	})
	app:click(`{SIDE} >> role:button "Write the docs"`)
	app:frames(10)
	app:click(`{SIDE} >> role:button "Tidy the tests"`)
	app:frames(30)
	expect(app:has("#transcript")).to_be(true)
	expect(row_says(app, "Add")).to_be(true)
	expect(app:has("#instructions-nudge")).to_be(false)
	expect(app:error()).to_be_nil()
end)

test("instructions: until a chat's files are read the dialog says so and offers nothing; a file that can't be read says why; the nudge waits for the finished turn's reads", function()
	local app = mount("instructions_fixture.luau")
	app:resize(1200, 800)
	app:frames(30)
	app:command("instructions.hold_reads")
	app:command("instructions.folders")
	app:frames(5)
	app:click(`{SIDE} >> role:button "Tidy the tests"`)
	app:frames(20)
	app:click("#chat-toggle-card")
	expect(shows(app, CARD_ROW)).to_be(true)
	app:click(CARD_ROW)
	expect(dialog_open(app)).to_be(true)
	expect(shows(app, "#instructions-reading")).to_be(true)
	expect(app:tree("#instructions-tabs")).never.to_contain("Not created")
	expect(app:has("#instructions-draft")).to_be(false)
	expect(app:tree("#instructions-save")).to_contain("disabled")
	app:command("instructions.release_reads")
	expect(shows(app, "#instructions-first")).to_be(true)
	app:key("Escape")
	expect(dialog_gone(app)).to_be(true)

	app:command("instructions.agents_md")
	app:command("instructions.fail_reads")
	app:command("instructions.turn_ends")
	app:frames(20)
	click_card_row(app)
	expect(dialog_open(app)).to_be(true)
	app:click("#instructions-tab-AGENTS.md")
	expect(shows(app, "#instructions-unread")).to_be(true)
	expect(app:text("#instructions-unread")).to_contain("AGENTS.md couldn't be read. Permission denied")
	expect(app:tree("#instructions-tab-AGENTS.md")).never.to_contain("Not created")
	app:key("Escape")
	expect(dialog_gone(app)).to_be(true)
	app:command("instructions.fail_reads")
	app:command("instructions.agents_md_deleted")

	app:set_state("fixture.chats", {
		a3 = {
			session = { id = "a3", state = "ready", model = "opus" },
			messages = { { id = "a3-0", role = "user", text = "Add a checkout button." }, { id = "a3-m", role = "assistant", text = "The cart page now has a checkout button." } },
		},
	})
	app:command("instructions.turn_ends")
	app:click(`{SIDE} >> role:button "Write the docs"`)
	app:frames(10)
	app:click(`{SIDE} >> role:button "Tidy the tests"`)
	expect(shows(app, "#instructions-nudge")).to_be(true)
	app:command("instructions.hold_reads")
	app:command("instructions.agents_md")
	app:command("instructions.turn_ends")
	app:frames(20)
	expect(app:has("#instructions-nudge")).to_be(false)
	app:command("instructions.release_reads")
	app:frames(20)
	expect(app:has("#instructions-nudge")).to_be(false)
	expect(app:error()).to_be_nil()
end)

test("instructions: Reload after a save conflict shows the file on disk and drops the edits; a deleted file says so, and Keep mine makes it again", function()
	local app = open_card()
	app:command("instructions.agents_md")
	app:command("instructions.turn_ends")
	app:frames(10)
	click_card_row(app)
	expect(dialog_open(app)).to_be(true)
	expect(shows(app, '#instructions-dialog >> "Line"[1]')).to_be(true)
	app:fill('#instructions-dialog >> "Line"[1]', "Run make preview first.")
	app:frames(5)
	app:command("instructions.agents_md_changes")
	app:key("cmd+s")
	expect(shows(app, "#instructions-conflict")).to_be(true)
	app:click('#instructions-conflict >> role:button "Reload"')
	expect(eventually(app, function(): boolean
		return not app:has("#instructions-conflict") and string.find(app:tree("#instructions-dialog"), "Atlas, changed elsewhere", 1, true) ~= nil
	end)).to_be(true)
	expect(app:text("#instructions-status")).never.to_contain("Unsaved")
	expect(app:tree("#instructions-dialog")).never.to_contain("Run make preview first.")
	expect(app:tree("#instructions-save")).to_contain("disabled")
	expect((app:state("test_instructions_disk") :: any)["AGENTS.md"]).to_be("# Atlas, changed elsewhere\n")

	app:frames(20)
	app:fill('#instructions-dialog >> "Heading"[1]', "Atlas, mine")
	app:frames(5)
	app:command("instructions.agents_md_deleted")
	expect(app:text("#instructions-status")).to_contain("Unsaved")
	app:click("#instructions-save")
	expect(shows(app, "#instructions-conflict")).to_be(true)
	expect(app:text("#instructions-conflict")).to_contain("AGENTS.md was deleted on disk.")
	expect((app:state("test_instructions_disk") :: any)["AGENTS.md"]).to_be_nil()
	app:click('#instructions-conflict >> role:button "Keep mine"')
	app:frames(10)
	app:click("#instructions-save")
	expect(dialog_gone(app)).to_be(true)
	expect((app:state("test_instructions_disk") :: any)["AGENTS.md"]).to_be("# Atlas, mine\n")
	expect(app:error()).to_be_nil()
end)

test("instructions: a new file the agent made meanwhile is saved through the conflict question, and a first save that failed is completed by the next", function()
	local app = open_card()
	click_card_row(app)
	expect(dialog_open(app)).to_be(true)
	expect(shows(app, "#instructions-first")).to_be(true)
	app:type("#instructions-first", "Use pnpm.")
	app:key("Enter")
	app:frames(10)
	app:command("instructions.claude_md_appears")
	app:command("instructions.turn_ends")
	app:frames(10)
	app:key("cmd+s")
	expect(shows(app, "#instructions-conflict")).to_be(true)
	expect(app:text("#instructions-conflict")).to_contain("CLAUDE.md changed on disk.")
	expect(app:tree("#instructions-dialog")).never.to_contain("Something already has that name")
	expect((app:state("test_instructions_disk") :: any)["CLAUDE.md"]).to_be("- From the agent.\n")
	app:click('#instructions-conflict >> role:button "Keep mine"')
	app:frames(10)
	app:click("#instructions-save")
	expect(dialog_gone(app)).to_be(true)
	expect((app:state("test_instructions_disk") :: any)["CLAUDE.md"]).to_be("- Use pnpm.\n")

	app = open_card()
	click_card_row(app)
	expect(dialog_open(app)).to_be(true)
	expect(shows(app, "#instructions-first")).to_be(true)
	app:type("#instructions-first", "Use pnpm.")
	app:key("Enter")
	app:frames(10)
	app:command("instructions.fail_writes")
	app:key("cmd+s")
	expect(eventually(app, function(): boolean
		return app:has("#instructions-error") and string.find(app:text("#instructions-error"), "CLAUDE.md couldn't be saved.", 1, true) ~= nil
	end)).to_be(true)
	app:command("instructions.fail_writes")
	app:command("instructions.turn_ends")
	app:frames(10)
	app:key("cmd+s")
	expect(dialog_gone(app)).to_be(true)
	expect((app:state("test_instructions_disk") :: any)["CLAUDE.md"]).to_be("- Use pnpm.\n")
	expect(app:state("test_instructions_calls")).to_be("create:CLAUDE.md,write:CLAUDE.md,write:CLAUDE.md")
	expect(app:error()).to_be_nil()
end)

test("instructions: a reload under Source or Lines shows the file as it now is and writes nothing back; a row removed after a reload removes the item it shows", function()
	local app = open_card()
	app:command("instructions.agents_md")
	app:command("instructions.turn_ends")
	app:frames(10)
	click_card_row(app)
	expect(dialog_open(app)).to_be(true)
	expect(shows(app, "#instructions-view")).to_be(true)
	app:click('#instructions-view >> "Source"')
	app:frames(20)
	app:command("instructions.agents_md_changes")
	app:command("instructions.turn_ends")
	expect(eventually(app, function(): boolean
		return string.find(app:tree("#instructions-dialog"), "changed elsewhere", 1, true) ~= nil
	end)).to_be(true)
	app:frames(20)
	expect(app:text("#instructions-status")).never.to_contain("Unsaved")
	expect(app:tree("#instructions-save")).to_contain("disabled")
	app:key("cmd+s")
	app:frames(15)
	app:key("Escape")
	expect(dialog_gone(app)).to_be(true)
	app:command("instructions.agents_md")
	click_card_row(app)
	expect(dialog_open(app)).to_be(true)
	expect(eventually(app, function(): boolean
		return string.find(app:tree("#instructions-dialog"), "Run make preview.", 1, true) ~= nil
	end)).to_be(true)
	app:frames(20)
	expect(app:text("#instructions-status")).never.to_contain("Unsaved")
	expect(app:state("test_instructions_calls")).to_be("")
	expect((app:state("test_instructions_disk") :: any)["AGENTS.md"]).to_contain("Run make preview.")

	app:click('#instructions-view >> "Lines"')
	app:frames(20)
	app:command("instructions.agents_md_restructured")
	app:command("instructions.turn_ends")
	expect(eventually(app, function(): boolean
		return string.find(app:tree("#instructions-dialog"), "secret code", 1, true) ~= nil
	end)).to_be(true)
	app:frames(20)
	expect(app:tree('#instructions-dialog >> role:button "Remove line"[1]')).to_be_truthy()
	expect(app:has('#instructions-dialog >> role:button "Remove line"[2]')).to_be(false)
	expect(app:tree("#instructions-dialog")).to_contain("Edit in Source")
	app:click('#instructions-dialog >> role:button "Remove line"[1]')
	app:frames(20)
	app:click("#instructions-save")
	expect(dialog_gone(app)).to_be(true)
	expect((app:state("test_instructions_disk") :: any)["AGENTS.md"]).to_be("# Atlas\n\n## Build\n```sh\nsecret code\n```\n")
	expect(app:error()).to_be_nil()
end)

test("instructions: a line removed just before Save is not written; an edit made while a save runs stays unsaved after it; a save that lands after its dialog closed leaves another chat's dialog open", function()
	local app = open_card()
	click_card_row(app)
	expect(dialog_open(app)).to_be(true)
	expect(shows(app, "#instructions-first")).to_be(true)
	app:type("#instructions-first", "Keep me.")
	app:key("Enter")
	app:frames(10)
	app:type("#instructions-add", "Remove me.")
	app:key("Enter")
	app:frames(10)
	app:click('#instructions-dialog >> role:button "Remove line"[2]')
	app:key("cmd+s")
	expect(dialog_gone(app)).to_be(true)
	app:frames(30)
	expect((app:state("test_instructions_disk") :: any)["CLAUDE.md"]).to_be("- Keep me.\n")
	expect((app:state("screens/instructions/store.luau::instructions_chats") :: any).a3.files["CLAUDE.md"].mode).to_be("file")

	app:command("instructions.agents_md")
	app:command("instructions.turn_ends")
	app:frames(10)
	click_card_row(app)
	expect(dialog_open(app)).to_be(true)
	app:click("#instructions-tab-AGENTS.md")
	expect(shows(app, '#instructions-dialog >> "Line"[2]')).to_be(true)
	app:fill('#instructions-dialog >> "Line"[1]', "Run make preview first.")
	app:frames(5)
	app:command("instructions.hold_writes")
	app:click("#instructions-save")
	app:frames(5)
	app:fill('#instructions-dialog >> "Line"[2]', "Run the tests.")
	app:frames(5)
	app:command("instructions.release_writes")
	app:frames(30)
	expect(dialog_open(app)).to_be(true)
	expect(app:text("#instructions-status")).to_contain("Unsaved")
	local disk = (app:state("test_instructions_disk") :: any)["AGENTS.md"]
	expect(disk).to_contain("Run make preview first.")
	expect(disk).never.to_contain("Run the tests.")

	app:command("instructions.hold_writes")
	app:click("#instructions-save")
	app:frames(5)
	app:key("Escape")
	expect(dialog_gone(app)).to_be(true)
	app:click(`{SIDE} >> role:button "Write the docs"`)
	app:frames(20)
	click_card_row(app)
	expect(dialog_open(app)).to_be(true)
	app:command("instructions.release_writes")
	app:frames(30)
	expect(dialog_open(app)).to_be(true)
	expect((app:state("test_instructions_disk") :: any)["AGENTS.md"]).to_contain("Run the tests.")
	expect(app:error()).to_be_nil()
end)

test("instructions: a CLAUDE.md that is a link says it is edited where it points, and a draft with no lines says so", function()
	local app = open_card()
	click_card_row(app)
	expect(dialog_open(app)).to_be(true)
	expect(shows(app, "#instructions-draft")).to_be(true)
	app:click("#instructions-draft")
	app:frames(5)
	app:command("instructions.draft_lands_empty")
	expect(eventually(app, function(): boolean
		return app:has("#instructions-error") and string.find(app:text("#instructions-error"), "The draft came back with no lines.", 1, true) ~= nil
	end)).to_be(true)
	expect(shows(app, "#instructions-first")).to_be(true)
	app:key("Escape")
	expect(dialog_gone(app)).to_be(true)

	app:command("instructions.agents_md")
	app:command("instructions.claude_link")
	app:command("instructions.turn_ends")
	app:frames(10)
	click_card_row(app)
	expect(dialog_open(app)).to_be(true)
	app:click("#instructions-tab-CLAUDE.md")
	expect(shows(app, "#instructions-locked")).to_be(true)
	expect(app:text("#instructions-locked")).to_contain("CLAUDE.md is a link to another file, so it is edited there, not here.")
	expect(app:text("#instructions-status")).to_contain("is a link to another file, edited there")
	expect(app:has("#instructions-view")).to_be(false)
	expect(app:error()).to_be_nil()
end)
