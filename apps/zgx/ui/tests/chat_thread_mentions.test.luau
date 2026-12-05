-- On ui/chat_fixture.luau.

local function open(): any
	local app = mount("chat_fixture.luau")
	app:resize(900, 700)
	app:command("go_s2")
	app:frames(30)
	app:command("threads_listed")
	app:frames(10)
	return app
end

test("@ threads: the open chat can't be dropped into its own draft", function()
	local app = open()
	app:command("mention_s2")
	app:frames(10)
	expect(app:tree("#chat-composer")).to_contain("This is the open thread")
end)

local function mentioned(command: string): any
	local app = mount("chat_fixture.luau")
	app:resize(1100, 2400)
	app:frames(30)
	app:command("go_s1")
	app:frames(30)
	app:command(command)
	app:frames(40)
	return app
end

test("mentions: once the reply ends, the thread named alone is a card, the subagent named in bold a chip, and the rows they name fold", function()
	local app = mentioned("thread_mentions_streaming")
	expect(app:count(".mention-card")).to_be(0)
	expect(app:count(".started-thread")).to_be(3)
	expect(app:has('role:button "Codex Review the config fix Completed in 3m 20s"')).to_be(true)
	expect(app:has('role:button "Open subagent Find every goal card renderer"')).to_be(true)
	expect(app:has('role:link "Find every goal card renderer"')).to_be(false)
	app:command("thread_mentions_settle")
	app:frames(40)
	expect(app:count(".mention-card")).to_be(1)
	expect(app:count(".started-thread")).to_be(1)
	expect(app:has('role:button "Codex Review the config fix Completed in 3m 20s"')).to_be(false)
	expect(app:has('role:button "Open subagent Find every goal card renderer"')).to_be(false)
	expect(app:has('role:link "Find every goal card renderer"')).to_be(true)
	expect(app:has('role:link "Audit video 2: /goal card, steer subagent, Cmd+Shift+J"')).to_be(true)
end)

test("mentions: a subagent's chip opens it in the panel", function()
	local app = mentioned("thread_mentions")
	app:click('role:link "Find every goal card renderer"')
	app:frames(10)
	expect(app:state("calls") or "").to_contain("lane:s1:subagent:s1--sub--9")
end)
