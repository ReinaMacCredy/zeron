local mentions = require("@ds/mention_tokens")

local FILES: { mentions.Item } = {
	{ value = "crates/ui/src/queue.rs", label = "queue.rs", file = true },
	{ value = "crates/engine/tests/message_queue.rs", label = "message_queue.rs", file = true },
	{ value = "apps/zgx/ui/ds/init.luau", label = "init.luau", file = true },
	{ value = "apps/zgx/ui/screens/onboarding/init.luau", label = "init.luau", file = true },
}
local COMMANDS: { mentions.Item } = {
	{ value = "commit", label = "/commit" },
	{ value = "compact", label = "/compact" },
}
local SKILLS: { mentions.Item } = {
	{ value = "code-review", label = "Code review" },
	{ value = "release", label = "Release" },
}
local SOURCES: mentions.Sources = { ["@"] = FILES, ["/"] = COMMANDS, ["$"] = SKILLS }
local MESSAGE_QUEUE = FILES[2]

local function picked(text: string, caret: number, item: mentions.Item): string
	local from, to, replacement = mentions.pick(text, caret, item, SOURCES)
	assert(from and to and replacement, "no token at the caret")
	return string.sub(text, 1, from) .. replacement .. string.sub(text, to + 1)
end

test("the token runs from its trigger to its end, past the caret", function()
	local text = "Compare @queue.rs with"
	local t = mentions.token(text, 12)
	expect(t).to_be_truthy()
	assert(t, "no token at the caret")
	expect(t.trigger).to_be("@")
	expect(t.query).to_be("que")
	expect(t.from).to_be(8)
	expect(t.to).to_be(17)
end)

test("a pick replaces the whole token, caret at its end, middle or start", function()
	local text = "Compare @queue.rs with"
	expect(picked(text, 17, MESSAGE_QUEUE)).to_be("Compare @message_queue.rs with")
	expect(picked(text, 12, MESSAGE_QUEUE)).to_be("Compare @message_queue.rs with")
	expect(picked(text, 9, MESSAGE_QUEUE)).to_be("Compare @message_queue.rs with")
end)

test("a pick adds one space, never a second", function()
	expect(picked("Read @que", 9, MESSAGE_QUEUE)).to_be("Read @message_queue.rs ")
	expect(picked("Read @que then", 9, MESSAGE_QUEUE)).to_be("Read @message_queue.rs then")
end)

test("two tokens side by side: only the one the caret is in changes", function()
	local text = "@queue.rs @init.luau"
	expect(picked(text, 4, MESSAGE_QUEUE)).to_be("@message_queue.rs @init.luau")
	expect(picked(text, 14, FILES[1])).to_be("@queue.rs @queue.rs ")
end)

test("commands and skills replace to their end too", function()
	expect(picked("then $code-review it", 9, SKILLS[2])).to_be("then $release it")
	expect(picked("and /commit now", 8, COMMANDS[2])).to_be("and /compact now")
	expect(mentions.token("see /usr/bin", 12)).to_be_nil()
	expect(mentions.token("costs $12", 7)).to_be_nil()
end)

test("a token on a draft's later line, and none in a fence, however long the draft", function()
	local head = string.rep("a line of the draft before it\n", 3000)
	local text = head .. "Compare @queue.rs with"
	local t = mentions.token(text, #head + 12)
	assert(t, "no token at the caret")
	expect(t.query).to_be("que")
	expect(t.from).to_be(#head + 8)
	expect(t.to).to_be(#head + 17)
	expect(picked(text, #head + 12, MESSAGE_QUEUE)).to_be(head .. "Compare @message_queue.rs with")
	local fence = head .. "  ```lua\n@queue"
	expect(mentions.token(fence, #fence)).to_be_nil()
	local closed = fence .. "\nnot a ``` fence\n```\n/com"
	local c = mentions.token(closed, #closed)
	assert(c, "no command after the fence")
	expect(c.trigger).to_be("/")
	expect(c.query).to_be("com")
	expect(c.from).to_be(#closed - 4)
end)

test("a file is named by the shortest end of its path that is its own", function()
	expect(mentions.short(FILES, FILES[1])).to_be("queue.rs")
	expect(mentions.short(FILES, FILES[2])).to_be("message_queue.rs")
	expect(mentions.short(FILES, FILES[3])).to_be("ds/init.luau")
	expect(mentions.short(FILES, FILES[4])).to_be("onboarding/init.luau")
	local edge: { mentions.Item } = {
		{ value = "a//b/init.luau", label = "init.luau", file = true },
		{ value = "c/b/init.luau", label = "init.luau", file = true },
		{ value = "README.md", label = "README.md", file = true },
	}
	expect(mentions.short(edge, edge[1])).to_be("a/b/init.luau")
	expect(mentions.short(edge, edge[2])).to_be("c/b/init.luau")
	expect(mentions.short(edge, edge[3])).to_be("README.md")
	local first = mentions.filter(FILES, "que")
	local second = mentions.filter(FILES, "QUE")
	expect(#first).to_be(2)
	expect(first[1].label).to_be("queue.rs")
	expect(first[2].label).to_be("message_queue.rs")
	expect(#second).to_be(2)
	expect(second[1].label).to_be("queue.rs")
	expect(second[2].label).to_be("message_queue.rs")
end)

test("the draft's highlight styles a token in type alone", function()
	local spans = mentions.highlight("Read @queue.rs and /commit", 0)
	local glyphs, names = 0, 0
	for _, span in spans do
		local s = span :: { [number]: any, weight: number?, bg: string? }
		if s[3] == "$zeron.composer.token.trigger" then
			glyphs += 1
		elseif s.weight == 500 then
			names += 1
			expect(s.bg).to_be_nil()
		end
	end
	expect(glyphs).to_be(2)
	expect(names).to_be(2)
end)

test("a `$` that is money, a variable or a path opens nothing", function()
	expect(mentions.token("$HOME", 5)).to_be_nil()
	expect(mentions.token("$12", 3)).to_be_nil()
	expect(mentions.token("$a/b", 4)).to_be_nil()
	expect(mentions.token("$code-review", 12)).to_be_truthy()
end)

test("a skill's name takes its own ink, a command's the accent", function()
	local function ink(line: string): string?
		for _, span in mentions.highlight(line, 0) do
			local s = span :: { [number]: any, weight: number? }
			if s.weight == 500 then
				return s[3]
			end
		end
		return nil
	end
	expect(ink("$code-review")).to_be("$zeron.composer.token.skill")
	expect(ink("/commit")).to_be("$zeron.composer.token.action")
end)

test("a staged attachment matches ignoring case and spaces, and lands as plain words", function()
	local staged: { mentions.Item } = {
		{ value = "/tmp/a.png", label = "Screen Shot.png", src = "/tmp/a.png" },
		{ value = "/tmp/b.txt", label = "notes.txt", file = true },
	}
	local rows = mentions.attachments(staged, "screensh")
	expect(#rows).to_be(1)
	expect(rows[1].label).to_be("Screen Shot.png")
	expect(picked("see @screensh", 13, rows[1])).to_be("see Screen Shot.png ")
end)

test("what a search found stays as it found it", function()
	local fuzzy: { mentions.Item } = { { value = "src/queue.rs", label = "queue.rs", searched = true } }
	expect(#mentions.filter(fuzzy, "qrs")).to_be(1)
	expect(#mentions.filter(COMMANDS, "qrs")).to_be(0)
end)

-- The menu itself, on a plain field (completions_fixture.luau): upstream's
-- popover at the caret, wired as ds/composer wires it.

-- Whether the menu shows `target` (a closed popover keeps its rows, hidden).
local function shown(app: any, target: string): boolean
	if not app:has(target) or not app:has("#mention-popover") then
		return false
	end
	return string.find(string.match(app:tree("#mention-popover"), "^[^\n]*") or "", " hidden", 1, true) == nil
end

local REVIEW = string.rep("\u{a0}", 6) .. "/review" .. string.rep("\u{a0}", 2)

local function menu_app(): any
	local app = mount("completions_fixture.luau")
	app:resize(900, 700)
	app:frames(5)
	return app
end

test("the mention menu: Escape holds while the caret moves in the token, an edit opens it again", function()
	local app = menu_app()
	app:type("#field", "/rev")
	app:frames(2)
	expect(shown(app, 'role:option "/review"')).to_be(true)
	app:key("Escape")
	app:frames(2)
	expect(shown(app, 'role:option "/review"')).to_be(false)
	expect(app:text("#field")).to_be("/rev")
	app:key("ArrowLeft")
	app:frames(2)
	expect(shown(app, 'role:option "/review"')).to_be(false)
	-- (Upstream's launcher: typed further at, it stays away; the caret out of the token ends that.)
	app:key("Backspace")
	app:frames(2)
	expect(shown(app, "role:option")).to_be(false)
end)

test("the mention menu: a row pressed is picked and closes it", function()
	local app = menu_app()
	app:type("#field", "/rev")
	app:frames(2)
	app:click('role:option "/review"')
	app:frames(2)
	expect(app:text("#field")).to_be(REVIEW .. " ")
	expect(shown(app, 'role:option "/review"')).to_be(false)
	app:key("ArrowLeft")
	app:key("ArrowLeft")
	app:frames(2)
	-- The caret back in what was picked: closed, it's a reference now.
	expect(shown(app, 'role:option "/review"')).to_be(false)
end)

-- Upstream's popover stands at the caret and lets presses through: a press
-- outside it still acts where it landed, and puts it away as Escape does.
test("the mention menu: a press outside closes it and still acts; back in the draft it shows again", function()
	local app = menu_app()
	app:type("#field", "/rev")
	app:frames(2)
	expect(shown(app, 'role:option "/review"')).to_be(true)
	app:click("#other")
	app:frames(2)
	expect(shown(app, 'role:option "/review"')).to_be(false)
	expect(app:state("calls")).to_contain("other")
	-- Back in the draft at the token's end: upstream's launcher was hidden as the draft lost the keys, not put away, so it shows again.
	app:click("#field")
	app:frames(2)
	expect(shown(app, 'role:option "/review"')).to_be(true)
	app:fill("#field", "/revi")
	app:frames(2)
	expect(shown(app, 'role:option "/review"')).to_be(true)
	-- (A press on the draft itself leaves it, upstream's launcher: the caret stays in the token.)
	app:click("#field")
	app:frames(2)
	expect(shown(app, 'role:option "/review"')).to_be(true)
end)

test("the mention menu: a row pressed leaves the keys in the draft, the caret where the pick put it", function()
	local app = menu_app()
	app:type("#field", "/rev")
	app:frames(2)
	app:click('role:option "/review"')
	app:frames(2)
	expect(app:text("#field")).to_be(REVIEW .. " ")
	expect(app:tree("#field")).to_contain(" focused")
	expect(app:selection("#field")).to_be(#REVIEW + 1)
	-- Two steps back from past the space, the second over the chip whole: the keys never left the draft.
	app:key("ArrowLeft")
	app:key("ArrowLeft")
	app:frames(2)
	expect(app:selection("#field")).to_be(0)
	expect(app:tree("#field")).to_contain(" focused")
end)

test("the mention menu: a new draft's token where the last one's was opens it", function()
	local app = menu_app()
	app:type("#field", "/rev")
	app:frames(2)
	app:key("Enter")
	app:frames(2)
	expect(app:text("#field")).to_be(REVIEW .. " ")
	app:fill("#field", "")
	app:frames(1)
	app:type("#field", "/rev")
	app:frames(2)
	expect(shown(app, 'role:option "/review"')).to_be(true)
end)

test("the mention menu: a burst of typing searches once", function()
	local app = menu_app()
	app:set_state("search_script", { "hold" })
	app:type("#field", "@a")
	app:type("#field", "b")
	expect(app:wait('~"search:ab"', { timeout_ms = 300 })).to_be(false)
	expect(app:state("calls")).to_contain("search:ab;")
	expect(app:state("calls")).never.to_contain("search:a;")
end)

test("the mention menu: an empty `@` says so by what was typed", function()
	local app = menu_app()
	app:set_state("found", {})
	app:type("#field", "@")
	expect(app:wait('~"No files available"', { timeout_ms = 1000 })).to_be(true)
	app:type("#field", "zz")
	expect(app:wait('~"No matching files"', { timeout_ms = 1000 })).to_be(true)
end)

local SPACED = "assets/Sample-kit  サンプルちゃん｜Free Model + Layered PSD  無料モデル・PSD"
-- (ds/references cuts a chip's name at 32 characters.)
local NB = "\u{a0}"
local SPACED_CHIP = string.rep(NB, 6)
	.. string.gsub("Sample-kit  サンプルちゃん｜Free Model …", " ", NB)
	.. string.rep(NB, 2)

test("a folder whose name holds spaces and CJK lands as one chip and goes as its whole path", function()
	local links = require("../screens/chat/file_links")
	local app = menu_app()
	app:set_state("found", { { path = SPACED, dir = true }, { path = "src/sample.rs", dir = false } })
	app:type("#field", "see @Sample-k")
	expect(app:wait('role:option ~"Sample-kit"', { timeout_ms = 1000 })).to_be(true)
	app:key("Enter")
	app:frames(2)
	expect(app:text("#field")).to_be(`see {SPACED_CHIP} `)
	app:command("encode")
	app:frames(2)
	local link = links.link(SPACED, true)
	expect(link).to_contain("zeron-file:assets/Sample-kit%20%20")
	expect(links.path_of(string.match(link, "%((zeron%-file:.*)%)$") :: string)).to_be(SPACED .. "/")
	expect(app:state("calls")).to_contain(`encoded:see {link} ;`)
	app:fill("#field", `again {link} now`)
	app:command("decode")
	app:frames(2)
	expect(app:text("#field")).to_be(`again {SPACED_CHIP} now`)
end)

local function box(tree: string, target: string): { x: number, y: number, w: number, h: number }?
	local x, y, w, h = string.match(tree, target .. "[^\n]- (%-?%d+),(%-?%d+) (%d+)x(%d+)")
	if not x then
		return nil
	end
	return { x = tonumber(x) :: number, y = tonumber(y) :: number, w = tonumber(w) :: number, h = tonumber(h) :: number }
end

test("the @ launcher opens beside its composer, never over it, when neither side has room for all its rows", function()
	local app = menu_app()
	app:resize(900, 560)
	app:set_state("launcher", true)
	app:set_state("below", 234)
	local many = {}
	for i = 1, 12 do
		table.insert(many, { path = `src/sample_{i}.rs`, dir = false })
	end
	app:set_state("found", many)
	app:frames(2)
	app:type("#field", "@sampl")
	expect(app:wait('role:option "sample_1.rs"', { timeout_ms = 1000 })).to_be(true)
	app:frames(1)
	local tree = app:tree()
	local pill = box(tree, "#pill") :: any
	local panel = box(tree, "#mention%-popover") :: any
	expect(pill ~= nil and panel ~= nil).to_be(true)
	local overlaps = panel.y < pill.y + pill.h and pill.y < panel.y + panel.h
	expect(overlaps).to_be(false)
	expect(panel.y >= 0 and panel.y + panel.h <= 560).to_be(true)
end)

test("`@` lists folders under a tab of their own; one picked lands as its chip and goes as its path with a slash", function()
	local links = require("../screens/chat/file_links")
	local app = menu_app()
	app:set_state("launcher", true)
	app:set_state("found", {
		{ path = "src/sample.rs", dir = false },
		{ path = "docs/samples", dir = true },
		{ path = SPACED, dir = true },
	})
	app:type("#field", "@sampl")
	expect(app:wait('role:option "samples"', { timeout_ms = 1000 })).to_be(true)
	expect(app:tree('role:tab "Folders"')).to_contain('text "2"')
	expect(app:tree('role:tab "Files"')).to_contain('text "1"')
	app:key("Tab")
	app:key("Tab")
	app:frames(2)
	expect(app:has('role:option "sample.rs"')).to_be(false)
	expect(app:has('role:option "samples"')).to_be(true)
	app:key("Enter")
	app:frames(2)
	expect(app:text("#field")).to_be(`{string.rep(NB, 6)}samples{string.rep(NB, 2)} `)
	app:command("encode")
	app:frames(2)
	expect(app:state("calls")).to_contain(`encoded:{links.link("docs/samples", true)} ;`)
	expect(links.link("docs/samples", true)).to_be("[samples](zeron-file:docs/samples/)")
end)

test("mention token helpers handle nil sources, clamped carets, and UTF-8 labels", function()
	expect(mentions.token("hello @abc", 999)).to_be_truthy()
	expect(mentions.token("hello @abc", -5)).to_be_nil()
	local from, to, rep, tok = mentions.pick("see @que", 8, MESSAGE_QUEUE, nil :: any)
	expect(from).to_be(4)
	expect(to).to_be(8)
	expect(rep).to_be("@message_queue.rs ")
	expect(tok).to_be("@message_queue.rs")
	local utf8_items: { mentions.Item } = {
		{ value = "docs/résumé—日本語.md", label = "résumé—日本語.md", file = true },
		{ value = "docs/🔥notes.txt", label = "🔥notes.txt", file = true },
	}
	expect(#mentions.filter(utf8_items, "日本語")).to_be(1)
	expect(#mentions.filter(utf8_items, "🔥")).to_be(1)
	expect(#mentions.filter(nil :: any, "q")).to_be(0)
	expect(mentions.short(utf8_items, utf8_items[1])).to_be("résumé—日本語.md")
end)
