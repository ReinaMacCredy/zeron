local function box(app: any, target: string): { x: number, y: number, w: number, h: number }
	local line = app:tree(target):match("[^\n]+") :: string
	local x, y, w, h = line:match(" (%-?[%d%.]+),(%-?[%d%.]+) ([%d%.]+)x([%d%.]+)")
	return { x = tonumber(x) :: number, y = tonumber(y) :: number, w = tonumber(w) :: number, h = tonumber(h) :: number }
end

local function open(): any
	local app = mount("shell_fixture.luau")
	app:resize(1400, 800)
	app:frames(30)
	app:click('#shell-sidebar >> role:button "Fix the build"')
	app:frames(30)
	return app
end

test("a chat carried over a lone chat slides gpui's two split cards in from its edges, tall and 160 wide", function()
	local app = open()
	expect(app:has("#split-card-a1-left")).to_be(false)
	app:set_state("split.dragging", true)
	app:frames(2)
	local page = box(app, "#split-cards-a1")
	expect(box(app, "#split-card-a1-left").x < page.x + 11).to_be(true)
	app:frames(30)
	local left, right = box(app, "#split-card-a1-left"), box(app, "#split-card-a1-right")
	expect(math.abs(left.x - (page.x + 12)) < 1).to_be(true)
	expect(math.abs(right.x + right.w - (page.x + page.w - 12)) < 1).to_be(true)
	expect(math.abs(left.w - 160) < 1).to_be(true)
	expect(math.abs(left.h - (page.h - 36)) < 1).to_be(true)
	app:set_state("split.dragging", false)
	app:frames(2)
	expect(app:has("#split-card-a1-left")).to_be(false)
	expect(app:error()).to_be_nil()
end)

test("in a split, the cards come in on the focused pane until the chat is carried over another", function()
	local app = open()
	app:set_state("inset_split_trees", { { kind = "row", children = { { kind = "leaf", id = "a1" }, { kind = "leaf", id = "a2" } } } })
	app:frames(30)
	app:set_state("split.dragging", true)
	app:frames(30)
	local pane, card = box(app, "#split-cards-a1"), box(app, "#split-card-a1-left")
	expect(math.abs(card.x - (pane.x + 12)) < 1).to_be(true)
	local other, out = box(app, "#split-cards-a2"), box(app, "#split-card-a2-left")
	expect(out.x + out.w <= other.x).to_be(true)
	expect(app:error()).to_be_nil()
end)

local function tab_of(app: any, id: string): any
	for _, t in app:state("inset_split_trees") :: any do
		local function holds(n: any): boolean
			if n.kind == "leaf" then
				return n.id == id
			end
			for _, c in n.children do
				if holds(c) then
					return true
				end
			end
			return false
		end
		if holds(t) then
			return t
		end
	end
	return nil
end

-- The lone chat a1 carried by its own edge: a1's row dragged to the page's right half.
local function split_new(app: any)
	app:set_state("split.dragging", true)
	app:frames(5)
	app:drag('#shell-sidebar >> role:button "Fix the build"', "#split-zone-a1-right")
	app:frames(40)
end

test("a lone chat dropped by its own right edge: the chat on the right, a New chat on the left, focused", function()
	local app = open()
	split_new(app)
	local t = tab_of(app, "a1")
	expect(t.kind).to_be("row")
	expect(t.children[1].id).to_be("new-chat")
	expect(t.children[2].id).to_be("a1")
	expect(app:state("shell_route_path")).to_be("/")
	expect(app:state("shell_home_tab")).to_be(t.key)
	local page, left, right = box(app, "#shell-page"), box(app, "#split-pane-new-chat"), box(app, "#split-pane-a1")
	expect(math.abs(page.x - left.x) < 1).to_be(true)
	expect(math.abs(page.w - left.w) < 1).to_be(true)
	expect(right.x > left.x + left.w).to_be(true)
	local dock = box(app, "#chat-composer-dock")
	expect(dock.x >= left.x and dock.x + dock.w <= left.x + left.w).to_be(true)
	expect(app:has("#session-tab-draft")).to_be(false)
	expect(app:has(`#session-tab-{t.key}-part-new-chat`)).to_be(true)
	expect(app:error()).to_be_nil()
end)

test("a chat started from the split's New chat takes its place there, the split kept; one opened from it has a tab of its own", function()
	local app = open()
	split_new(app)
	local key = tab_of(app, "a1").key
	app:click('#shell-sidebar >> role:button "Write the docs"')
	app:frames(40)
	expect(tab_of(app, "a2").key ~= key).to_be(true)
	expect(tab_of(app, "new-chat").key).to_be(key)
	app:click(`#session-tab-{key}`)
	app:frames(40)
	app:click("#split-new-chat")
	app:frames(40)
	app:command("fixture.start_a3")
	app:frames(40)
	local t = tab_of(app, "a3")
	expect(t.key).to_be(key)
	expect(t.children[1].id).to_be("a3")
	expect(t.children[2].id).to_be("a1")
	expect(app:has("#split-pane-new-chat")).to_be(false)
	expect(#(app:state("inset_split_trees") :: any)).to_be(2)
	local pane, dock = box(app, "#split-pane-a3"), box(app, "#chat-composer-dock")
	expect(dock.x >= pane.x and dock.x + dock.w <= pane.x + pane.w).to_be(true)
	expect(app:error()).to_be_nil()
end)

test("the New chat unfocused stays in the split, quiet; pressed, it is the New chat again", function()
	local app = open()
	split_new(app)
	app:click("#split-pane-a1")
	app:frames(40)
	expect(app:state("shell_route_path")).to_be("/session/a1")
	expect(app:has("#split-pane-new-chat")).to_be(true)
	expect(app:text("#split-new-chat")).to_be("New chat")
	app:click("#split-new-chat")
	app:frames(40)
	expect(app:state("shell_route_path")).to_be("/")
	expect(app:has("#split-pane-a1")).to_be(true)
	expect(app:error()).to_be_nil()
end)

test("a tab's part closed takes that chat out of the split, the other left in the tab", function()
	local app = open()
	split_new(app)
	local key = tab_of(app, "a1").key
	app:click(`#session-tab-{key}-close-new-chat`)
	app:frames(40)
	local t = tab_of(app, "a1")
	expect(t.kind).to_be("leaf")
	expect(app:state("shell_route_path")).to_be("/session/a1")
	expect(tab_of(app, "new-chat")).to_be_nil()
	expect(app:error()).to_be_nil()
end)

test("a New chat asked for elsewhere is a page of its own: no split", function()
	local app = open()
	split_new(app)
	app:click("#split-pane-a1")
	app:frames(40)
	app:command("shell.new_chat")
	app:frames(40)
	expect(app:state("shell_route_path")).to_be("/")
	expect(app:state("shell_home_tab")).to_be_nil()
	expect(app:has("#split-pane-a1")).to_be(false)
	local draft = app:state("shell_new_draft") :: string
	expect(draft ~= app:state("split_new_draft")).to_be(true)
	expect(app:has(`#session-tab-draft-{draft}`)).to_be(true)
	expect(tab_of(app, "new-chat") ~= nil).to_be(true)
	expect(app:error()).to_be_nil()
end)

test("a New chat kept in a tab from before is a quiet part of it: the chats coming and going keep it, nothing opens it", function()
	local app = open()
	app:set_state("inset_split_trees", { { kind = "row", key = "a1", children = { { kind = "leaf", id = "new-chat" }, { kind = "leaf", id = "a1" } } } })
	app:frames(30)
	app:command("arrive")
	app:frames(30)
	expect(tab_of(app, "new-chat") ~= nil).to_be(true)
	expect(app:state("shell_route_path")).to_be("/session/a1")
	expect(app:text("#split-new-chat")).to_be("New chat")
	expect(app:has("#session-tab-a1-part-new-chat")).to_be(true)
	app:click("#session-tab-a1")
	app:frames(30)
	expect(app:state("shell_route_path")).to_be("/session/a1")
	expect(app:error()).to_be_nil()
end)

test("a second lone chat dropped by its edge takes the New chat from the first", function()
	local app = open()
	split_new(app)
	app:click('#shell-sidebar >> role:button "Ship the release"')
	app:frames(40)
	app:set_state("split.dragging", true)
	app:frames(5)
	app:drag('#shell-sidebar >> role:button "Ship the release"', "#split-zone-b1-left")
	app:frames(40)
	local t = tab_of(app, "new-chat")
	expect(t.children[1].id).to_be("b1")
	expect(t.children[2].id).to_be("new-chat")
	expect(tab_of(app, "a1").kind).to_be("leaf")
	expect(app:error()).to_be_nil()
end)

test("⌘W on the split's New chat takes it out, the chat beside it focused", function()
	local app = open()
	split_new(app)
	app:command("shell.close")
	app:frames(40)
	expect(app:state("shell_route_path")).to_be("/session/a1")
	expect(tab_of(app, "new-chat")).to_be_nil()
	expect(tab_of(app, "a1").kind).to_be("leaf")
	expect(app:error()).to_be_nil()
end)

test("the chat's own part closed leaves its New chat open as a page of its own, its draft kept", function()
	local app = open()
	split_new(app)
	local key = tab_of(app, "a1").key
	local draft = app:state("split_new_draft")
	app:click(`#session-tab-{key}-close-a1`)
	app:frames(40)
	expect(app:state("shell_route_path")).to_be("/")
	expect(app:state("shell_new_draft")).to_be(draft)
	expect(tab_of(app, "new-chat")).to_be_nil()
	expect(app:has("#split-pane-a1")).to_be(false)
	expect(app:error()).to_be_nil()
end)
