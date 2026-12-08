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

local function first_line(app: any, target: string): string
	return string.match(app:tree(target), "^[^\n]*") or ""
end

local function visible(app: any, target: string): boolean
	return app:has(target) and not string.find(first_line(app, target), " hidden", 1, true)
end

local function shows(app: any, target: string): boolean
	return eventually(app, function(): boolean
		return visible(app, target)
	end)
end

local function hides(app: any, target: string): boolean
	local gone = eventually(app, function(): boolean
		return not visible(app, target)
	end)
	app:frames(15)
	return gone
end

local function says(app: any, target: string, words: string): boolean
	return eventually(app, function(): boolean
		local read, text = pcall(function(): string
			return app:text(target)
		end)
		return read and visible(app, target) and string.find(text, words, 1, true) ~= nil
	end)
end

local function disk(app: any, name: string): string?
	return (app:state("test_memory_disk") :: any)[name]
end

local function open_row(app: any)
	if not visible(app, "#chat-card-memory") then
		app:click("#chat-toggle-card")
		expect(shows(app, "#chat-card-memory")).to_be(true)
	end
	app:click("#chat-card-memory")
	expect(shows(app, "#memory-dialog")).to_be(true)
	app:frames(15)
end

local function delete_selected(app: any)
	app:click("#memory-delete")
	expect(says(app, "#memory-confirm", "Delete this note? Claude will no longer remember it.")).to_be(true)
	app:click("#memory-confirm-delete")
end

test("memory: the card's Memory row waits for the folder Claude reports; the dialog edits a note, asks before saving over a change on disk, drops an edit on close, and deletes to the next note down to the empty state", function()
	local app = mount("memory_fixture.luau")
	app:resize(1200, 800)
	app:frames(30)
	app:command("memory.claude")
	app:frames(5)
	app:click(`{SIDE} >> role:button "Tidy the tests"`)
	app:frames(20)
	app:click("#chat-toggle-card")
	expect(shows(app, "#chat-card-instructions")).to_be(true)
	app:frames(20)
	expect(visible(app, "#chat-card-memory")).to_be(false)

	app:command("memory.reported")
	app:command("memory.turn_ends")
	expect(says(app, "#chat-card-memory-value", "3 notes")).to_be(true)
	open_row(app)
	expect(app:text("#memory-sub")).to_be("What Claude has saved about this project. It reads these at the start of every session here.")
	expect(app:tree("#memory-list")).to_contain("Saved by Claude")
	expect(app:text("#memory-path")).to_be("~/.claude/projects/-work-atlas/memory/prices-in-cents.md")
	expect(app:text("#memory-saved")).to_be("Saved 2 hours ago · also used by other Claude sessions in this folder or repository, including the terminal")
	expect(says(app, "#memory-body", "Prices are integers in cents.")).to_be(true)

	local SEARCH = '#memory-dialog >> role:textbox "Search notes"'
	app:type(SEARCH, "port 4010")
	expect(eventually(app, function(): boolean
		return app:has("#memory-note-fake-payment-server.md") and not app:has("#memory-note-prices-in-cents.md") and not app:has("#memory-note-dist-is-generated.md")
	end)).to_be(true)
	expect(app:state("test_memory_calls")).to_contain("search:port 4010")
	expect(says(app, "#memory-title", "Tests use the fake payment server")).to_be(true)
	app:fill(SEARCH, "  MAKE ")
	expect(says(app, "#memory-title", "Do not edit files under dist/")).to_be(true)
	expect(eventually(app, function(): boolean
		return app:has("#memory-note-fake-payment-server.md") and app:has("#memory-note-dist-is-generated.md") and not app:has("#memory-note-prices-in-cents.md")
	end)).to_be(true)
	app:fill(SEARCH, "nothing like this")
	expect(says(app, "#memory-no-match", "No notes match “nothing like this”")).to_be(true)
	app:fill(SEARCH, "")
	expect(eventually(app, function(): boolean
		return app:has("#memory-note-prices-in-cents.md") and app:has("#memory-note-dist-is-generated.md")
	end)).to_be(true)

	app:click("#memory-note-fake-payment-server.md")
	expect(says(app, "#memory-title", "Tests use the fake payment server")).to_be(true)
	expect(says(app, "#memory-body", "make test needs the fake payment server.")).to_be(true)
	app:frames(20)
	app:click("#memory-edit")
	expect(shows(app, "#memory-save")).to_be(true)
	app:fill('#memory-dialog >> role:textbox "Note"', "make dev starts it on port 4010. Stop it with make stop.")
	app:frames(5)
	app:command("memory.note_changes")
	app:click("#memory-save")
	expect(says(app, "#memory-conflict", "This note changed on disk.")).to_be(true)
	expect(disk(app, "fake-payment-server.md")).to_be("make dev starts the fake payment server on port 4011.")
	app:command("memory.turn_ends")
	app:frames(20)
	expect(visible(app, "#memory-save")).to_be(true)
	expect(first_line(app, '#memory-dialog >> role:textbox "Note"')).to_contain("port 4010. Stop it")
	app:click('#memory-conflict >> "Keep mine"')
	expect(hides(app, "#memory-conflict")).to_be(true)
	app:click("#memory-save")
	expect(eventually(app, function(): boolean
		return disk(app, "fake-payment-server.md") == "make dev starts it on port 4010. Stop it with make stop."
	end)).to_be(true)
	expect(says(app, "#memory-saved", "Saved just now")).to_be(true)
	expect(visible(app, "#memory-save")).to_be(false)

	app:click("#memory-edit")
	expect(shows(app, "#memory-save")).to_be(true)
	app:fill('#memory-dialog >> role:textbox "Note"', "Half typed")
	app:frames(5)
	app:key("Escape")
	expect(hides(app, "#memory-dialog")).to_be(true)
	open_row(app)
	expect(visible(app, "#memory-save")).to_be(false)
	expect(app:tree("#memory-dialog")).never.to_contain("Half typed")
	expect(disk(app, "fake-payment-server.md")).to_be("make dev starts it on port 4010. Stop it with make stop.")

	app:click("#memory-note-fake-payment-server.md")
	app:frames(20)
	delete_selected(app)
	expect(eventually(app, function(): boolean
		return disk(app, "fake-payment-server.md") == nil and not app:has("#memory-note-fake-payment-server.md")
	end)).to_be(true)
	expect(says(app, "#memory-title", "Do not edit files under dist/, regenerate them with make build")).to_be(true)
	expect(says(app, "#chat-card-memory-value", "2 notes")).to_be(true)
	app:frames(20)
	delete_selected(app)
	expect(says(app, "#memory-title", "Prices are stored in cents")).to_be(true)
	app:frames(20)
	delete_selected(app)
	expect(says(app, "#memory-empty", "No notes yet.")).to_be(true)
	expect(app:text("#memory-empty-body")).to_be("Claude saves what it learns about this project here as it works.")
	expect(says(app, "#chat-card-memory-value", "None")).to_be(true)
	app:key("Escape")
	expect(hides(app, "#memory-dialog")).to_be(true)
	expect(app:error()).to_be_nil()
end)

test("memory: changed text stays when another note is chosen; Cancel goes once a delete is sent; a note changed under its delete question is kept; a folder that isn't Claude's own is read-only", function()
	local app = mount("memory_fixture.luau")
	app:resize(1200, 800)
	app:frames(30)
	app:command("memory.claude")
	app:command("memory.reported")
	app:frames(5)
	app:click(`{SIDE} >> role:button "Tidy the tests"`)
	app:frames(20)
	open_row(app)

	app:command("memory.fail_reads")
	app:click("#memory-note-fake-payment-server.md")
	expect(says(app, "#memory-body", "Permission denied (os error 13)")).to_be(true)
	expect(shows(app, "#memory-retry")).to_be(true)
	app:click("#memory-delete")
	app:frames(10)
	expect(visible(app, "#memory-confirm")).to_be(false)
	app:command("memory.fail_reads")
	app:click("#memory-retry")
	expect(says(app, "#memory-body", "make test needs the fake payment server.")).to_be(true)
	expect(visible(app, "#memory-retry")).to_be(false)
	app:frames(20)
	app:click("#memory-edit")
	expect(shows(app, "#memory-save")).to_be(true)
	app:fill('#memory-dialog >> role:textbox "Note"', "Typed and not saved.")
	app:frames(5)
	expect(visible(app, "#memory-held")).to_be(false)
	app:click("#memory-note-prices-in-cents.md")
	app:frames(20)
	expect(visible(app, "#memory-save")).to_be(true)
	expect(app:text("#memory-title")).to_be("Tests use the fake payment server")
	expect(says(app, "#memory-held", "Save or cancel this edit first.")).to_be(true)
	expect(first_line(app, '#memory-dialog >> role:textbox "Note"')).to_contain("Typed and not saved.")
	app:click("#memory-note-fake-payment-server.md")
	app:frames(20)
	expect(first_line(app, '#memory-dialog >> role:textbox "Note"')).to_contain("Typed and not saved.")
	app:click("#memory-cancel")
	expect(hides(app, "#memory-save")).to_be(true)
	expect(visible(app, "#memory-held")).to_be(false)
	app:click("#memory-edit")
	expect(shows(app, "#memory-save")).to_be(true)
	app:click("#memory-note-prices-in-cents.md")
	expect(says(app, "#memory-title", "Prices are stored in cents")).to_be(true)
	expect(visible(app, "#memory-save")).to_be(false)

	app:click("#memory-note-dist-is-generated.md")
	app:frames(20)
	app:click("#memory-delete")
	expect(shows(app, "#memory-confirm")).to_be(true)
	app:click("#memory-confirm-cancel")
	expect(hides(app, "#memory-confirm")).to_be(true)
	expect(app:state("test_memory_calls")).never.to_contain("delete:")
	expect(disk(app, "dist-is-generated.md")).never.to_be_nil()

	app:click("#memory-note-fake-payment-server.md")
	app:frames(20)
	app:click("#memory-delete")
	expect(shows(app, "#memory-confirm")).to_be(true)
	app:command("memory.note_changes")
	app:command("memory.turn_ends")
	app:frames(20)
	app:click("#memory-confirm-delete")
	expect(says(app, "#memory-error", "changed on disk since it was shown")).to_be(true)
	expect(disk(app, "fake-payment-server.md")).to_be("make dev starts the fake payment server on port 4011.")
	expect(says(app, "#memory-body", "port 4011")).to_be(true)

	app:command("memory.hold_deletes")
	delete_selected(app)
	app:frames(10)
	expect(visible(app, "#memory-confirm")).to_be(true)
	expect(visible(app, "#memory-confirm-cancel")).to_be(false)
	expect(disk(app, "fake-payment-server.md")).never.to_be_nil()
	app:key("Escape")
	expect(hides(app, "#memory-dialog")).to_be(true)
	open_row(app)
	expect(says(app, "#memory-title", "Tests use the fake payment server")).to_be(true)
	expect(says(app, "#memory-deleting", "Deleting this note…")).to_be(true)
	expect(visible(app, "#memory-edit")).to_be(false)
	expect(visible(app, "#memory-delete")).to_be(false)
	app:click("#memory-note-dist-is-generated.md")
	expect(says(app, "#memory-title", "Do not edit files under dist/")).to_be(true)
	expect(says(app, "#memory-body", "Everything under dist/ is generated.")).to_be(true)
	app:frames(20)
	app:click("#memory-edit")
	expect(shows(app, "#memory-save")).to_be(true)
	app:click("#memory-cancel")
	expect(hides(app, "#memory-save")).to_be(true)
	app:click("#memory-delete")
	expect(shows(app, "#memory-confirm-cancel")).to_be(true)
	app:click("#memory-confirm-cancel")
	expect(hides(app, "#memory-confirm")).to_be(true)
	app:command("memory.release_deletes")
	expect(eventually(app, function(): boolean
		return disk(app, "fake-payment-server.md") == nil and not app:has("#memory-note-fake-payment-server.md")
	end)).to_be(true)
	expect(says(app, "#chat-card-memory-value", "2 notes")).to_be(true)

	expect(says(app, "#memory-body", "Everything under dist/ is generated.")).to_be(true)
	app:frames(20)
	app:click("#memory-edit")
	expect(shows(app, "#memory-save")).to_be(true)
	app:fill('#memory-dialog >> role:textbox "Note"', "Edited as the folder moved.")
	app:frames(5)
	app:command("memory.foreign")
	app:command("memory.turn_ends")
	expect(shows(app, "#memory-readonly")).to_be(true)
	expect(hides(app, "#memory-save")).to_be(true)
	expect(says(app, "#memory-body", "Edited as the folder moved.")).to_be(true)
	expect(visible(app, "#memory-cancel")).to_be(true)
	app:key("Escape")
	expect(hides(app, "#memory-dialog")).to_be(true)
	open_row(app)
	expect(says(app, "#memory-readonly", "isn't Claude's own project memory, so they can't be changed here.")).to_be(true)
	expect(app:text("#memory-readonly")).to_contain("~/.claude/projects/-work-atlas/memory")
	expect(says(app, "#memory-body", "Everything under dist/ is generated.")).to_be(true)
	expect(visible(app, "#memory-edit")).to_be(false)
	expect(visible(app, "#memory-delete")).to_be(false)
	expect(app:error()).to_be_nil()
end)
