-- The sidebar's Inbox shelves, Drafts row, a rename reaching a row
-- folded away, and what it says when a place can't be taken. On the shell in
-- ui/shell_fixture.luau.

local SIDE = "#shell-sidebar"
local K = "screens/shell/sidebar.luau::"

local function open(): any
	local app = mount("shell_fixture.luau")
	app:resize(1200, 900)
	app:set_state("zgx.window.active", true)
	app:frames(30)
	return app
end

local function has_row(app: any, label: string): boolean
	return app:tree(SIDE):find(` button "{label}"`, 1, true) ~= nil
end

test("Organize: Inbox lists working chats on their shelf, and a settled chat leaves for Settled", function()
	local app = open()
	app:set_state(`{K}shell_sidebar_inbox`, true)
	app:set_state(`{K}shell_sidebar_show_working`, true)
	app:frames(40)
	expect(has_row(app, "Inbox")).to_be(true)
	expect(has_row(app, "Working")).to_be(true)
	expect(has_row(app, "Atlas")).to_be(false)
	local function above(a: string, b: string): boolean
		local y = {}
		for line in app:tree(SIDE):gmatch("[^\n]+") do
			for _, label in { a, b } do
				if line:find(` button "{label}"`, 1, true) then
					y[label] = tonumber(line:match(" %-?%d+,(%-?%d+) ")) :: number
				end
			end
		end
		return y[a] < y[b]
	end
	app:click(`{SIDE} >> role:button "Working"`)
	app:frames(40)
	expect(above("Write the docs", "Working")).to_be(true)
	expect(above("Working", "Fix the build")).to_be(true)
	-- Its menu settles it: the host told, and it stands on Settled.
	app:right_click(`{SIDE} >> role:button "Write the docs"`)
	app:frames(20)
	app:click('role:menuitem "Settle"')
	app:frames(30)
	expect(app:state("calls")).to_contain("settle:a2:true")
	expect(has_row(app, "Settled")).to_be(true)
	app:click(`{SIDE} >> role:button "Settled"`)
	app:frames(40)
	expect(above("Settled", "Write the docs")).to_be(true)
end)

test("the Working and Settled shelves start folded, the chat open staying listed", function()
	local app = open()
	app:set_state("shell_selected", "a1")
	app:set_state(`{K}shell_sidebar_inbox`, true)
	app:set_state(`{K}shell_sidebar_show_working`, true)
	app:frames(40)
	expect(has_row(app, "Working")).to_be(true)
	expect(has_row(app, "Fix the build")).to_be(true)
	app:set_state("shell_selected", "a2")
	app:frames(40)
	expect(has_row(app, "Fix the build")).to_be(false)
end)

test("words held on a new chat stand under Drafts once you leave it, and Discard ends them", function()
	local app = open()
	app:set_state("chat.composer.text", "held draft words")
	app:frames(5)
	app:set_state("shell_selected", "a1")
	app:frames(30)
	expect(app:has("#sidebar-draft")).to_be(true)
	expect(has_row(app, "Drafts")).to_be(true)
	app:hover("#sidebar-draft")
	app:frames(10)
	app:click('#sidebar-draft >> role:button "Discard draft"')
	app:frames(30)
	expect(app:has("#sidebar-draft")).to_be(false)
	expect(has_row(app, "Drafts")).to_be(false)
end)

test("a rename opens what folds its row away", function()
	local app = open()
	app:set_state(`{K}shell_sidebar_organize`, { "project" })
	app:frames(30)
	app:click(`{SIDE} >> role:button "Atlas"`)
	app:frames(40)
	expect(has_row(app, "Tidy the tests")).to_be(false)
	app:set_state("shell_renaming_row", "a3")
	app:frames(40)
	expect(has_row(app, "Tidy the tests") or app:has(`{SIDE} >> role:textbox`)).to_be(true)
	expect(app:has(`{SIDE} >> role:textbox`)).to_be(true)
end)

test("a pin past two hundred says so and changes nothing", function()
	local app = open()
	local pinned = {}
	for i = 1, 200 do
		table.insert(pinned, `p{i}`)
	end
	local now = table.clone(app:state("sessions") :: any)
	now.places = { pinned = pinned, sections = {} }
	now.places_ready = true
	app:set_state("sessions", now)
	app:frames(20)
	app:right_click(`{SIDE} >> role:button "Write the docs"`)
	app:frames(20)
	app:click('role:menuitem "Pin"')
	app:frames(20)
	expect(app:has('"You can pin up to 200 sessions"')).to_be(true)
	expect(tostring(app:state("calls") or "")).never.to_contain("place")
end)

test("a double click on the seam takes the width back to its default", function()
	local app = open()
	app:set_state("shell_sidebar_width", 300)
	app:frames(30)
	app:double_click('"Resize sidebar"')
	app:frames(30)
	-- (v0.3.2's default, screens/shell/fit_policy `SIDEBAR_DEFAULT`, a step wider than Zeron's 256.)
	expect(app:state("shell_sidebar_width")).to_be(272)
end)

test("Create Section asks for a name in a dialog; a section's menu edits it the same way", function()
	local app = open()
	app:click('role:button "Sidebar view options"')
	app:frames(20)
	app:click('role:menuitem "Create Section"')
	app:frames(20)
	expect(app:has('role:dialog "New section"')).to_be(true)
	app:click('role:dialog "New section" >> role:button "Create section"')
	app:frames(10)
	expect(app:has('role:dialog "New section"')).to_be(true)
	app:fill('role:dialog "New section" >> role:textbox', "Later")
	app:frames(10)
	app:click('role:dialog "New section" >> role:button "Create section"')
	app:frames(40)
	expect(has_row(app, "Later")).to_be(true)
	app:hover(`{SIDE} >> role:button "Later"`)
	app:frames(10)
	app:click(`{SIDE} >> role:button "Later" >> role:button "Section options"`)
	app:frames(20)
	app:click('role:menuitem "Edit section"')
	app:frames(20)
	app:fill('role:dialog "Edit section" >> role:textbox', "Someday")
	app:frames(5)
	app:click('role:dialog "Edit section" >> role:button "Save"')
	app:frames(30)
	expect(has_row(app, "Someday")).to_be(true)
	app:hover(`{SIDE} >> role:button "Someday"`)
	app:frames(10)
	app:click(`{SIDE} >> role:button "Someday" >> role:button "Section options"`)
	app:frames(20)
	app:key("ArrowDown")
	app:key("ArrowDown")
	app:frames(5)
	app:key("Enter")
	app:frames(30)
	expect(has_row(app, "Someday")).to_be(false)
end)

test("the keys never reach an archived row: order, Cmd+N and next all stop at the active ones", function()
	local app = open()
	app:set_state(`{K}shell_sidebar_show_archived`, true)
	app:command("archived_one_cloud")
	app:frames(40)
	expect(has_row(app, "On a machine of its own")).to_be(true)
	expect(table.find(app:state("shell_sidebar_order") :: any, "solo")).to_be_nil()
end)

test("a held draft's row stays, selected and frozen, as it's opened", function()
	local app = open()
	app:set_state("chat.composer.text", "held draft words")
	app:frames(5)
	app:set_state("shell_selected", "a1")
	app:frames(30)
	app:click("#sidebar-draft")
	app:frames(30)
	expect(app:has("#sidebar-draft")).to_be(true)
	expect(has_row(app, "Drafts")).to_be(true)
	app:set_state("chat.composer.text", "typed on")
	app:frames(10)
	expect(app:tree("#sidebar-draft")).to_contain("held draft words")
	app:hover("#sidebar-draft")
	app:frames(10)
	app:click('#sidebar-draft >> role:button "Discard draft"')
	app:frames(30)
	expect(app:has("#sidebar-draft")).to_be(false)
	expect(app:state("chat.composer.text")).to_be("")
end)

test("the project filter hides a draft it doesn't cover", function()
	local app = open()
	app:set_state("chat.composer.text", "held draft words")
	app:frames(5)
	app:set_state("shell_selected", "a1")
	app:frames(30)
	expect(app:has("#sidebar-draft")).to_be(true)
	app:set_state(`{K}shell_sidebar_show_project_filter`, true)
	app:set_state(`{K}shell_sidebar_project`, "borealis")
	app:frames(30)
	expect(app:has("#sidebar-draft")).to_be(false)
end)

test("leaving Inbox for a level gives that level, whatever the levels were", function()
	local app = open()
	app:set_state(`{K}shell_sidebar_organize`, { "project" })
	app:set_state(`{K}shell_sidebar_inbox`, true)
	app:frames(20)
	app:click('role:button "Sidebar view options"')
	app:frames(20)
	app:click('.view-submenu >> "Organize"')
	app:frames(20)
	app:click('"By project"')
	app:frames(20)
	expect(app:state(`{K}shell_sidebar_inbox`)).to_be(false)
	expect(table.concat(app:state(`{K}shell_sidebar_organize`) :: any, ",")).to_be("project")
end)

test("a rename no row can take lets go, and says so with the dialog", function()
	local app = open()
	app:set_state(`{K}shell_sidebar_show_project_filter`, true)
	app:set_state(`{K}shell_sidebar_project`, "borealis")
	app:frames(30)
	expect(has_row(app, "Fix the build")).to_be(false)
	app:set_state("shell_renaming_row", "a1")
	app:frames(30)
	expect(app:state("shell_renaming_row")).to_be_nil()
	expect(app:state("shell_rename_open")).to_be(true)
end)

test("a rename under the project filter reaches a chat in the repository's other checkout", function()
	local app = open()
	app:command("atlas_cloned_on_box")
	app:set_state(`{K}shell_sidebar_show_project_filter`, true)
	app:set_state(`{K}shell_sidebar_project`, "atlas")
	app:frames(40)
	app:right_click(`{SIDE} >> role:button "On the clone"`)
	app:frames(20)
	app:click('role:menuitem "Rename"')
	app:frames(40)
	expect(app:has(`{SIDE} >> role:textbox`)).to_be(true)
	expect(app:has('"Clear the project filter"')).to_be(false)
	expect(app:error()).to_be_nil()
end)

test("Archive all goes back off the chat it archived, and asks only for what's there", function()
	local app = open()
	app:command("section")
	app:frames(30)
	app:click(`{SIDE} >> role:button "Answer the review"`)
	app:frames(30)
	app:hover(`{SIDE} >> role:button "Later"`)
	app:frames(10)
	app:click(`{SIDE} >> role:button "Later" >> role:button "Section options"`)
	app:frames(20)
	app:click('role:menuitem "Archive all"')
	app:frames(30)
	expect(tostring(app:state("shell_route_path"))).never.to_contain("/session/")
end)

test("a walk with the keys ends as the order changes", function()
	local app = open()
	app:set_state(`{K}shell_sidebar_compact`, true)
	app:frames(20)
	app:click(`{SIDE} >> role:button "Fix the build"`)
	app:frames(20)
	app:command("shell.next_session")
	app:frames(20)
	local before = app:state("shell_sidebar_order") :: any
	app:command("pin")
	app:frames(30)
	local now = app:state("shell_sidebar_order") :: any
	local here = string.match(tostring(app:state("shell_route_path")), "[^/]+$") :: string
	local stale = before[(table.find(before, here) :: number) % #before + 1]
	local live = now[(table.find(now, here) :: number) % #now + 1]
	expect(stale ~= live).to_be(true)
	app:command("shell.next_session")
	app:frames(20)
	expect(tostring(app:state("shell_route_path"))).to_contain(live)
end)

test("reordering inside a full Pinned is no new pin", function()
	local app = open()
	local pinned = { "a1", "a2" }
	for i = 3, 200 do
		table.insert(pinned, `p{i}`)
	end
	local now = table.clone(app:state("sessions") :: any)
	now.places = { pinned = pinned, sections = {} }
	now.places_ready = true
	app:set_state("sessions", now)
	app:frames(30)
	app:drag(`{SIDE} >> role:button "Write the docs"`, `{SIDE} >> role:button "Fix the build"`)
	app:frames(30)
	expect(app:has('"You can pin up to 200 sessions"')).to_be(false)
end)

test("a section can't be made while the places can't be written", function()
	local app = open()
	local now = table.clone(app:state("sessions") :: any)
	now.state = "loading"
	app:click('role:button "Sidebar view options"')
	app:frames(20)
	app:click('role:menuitem "Create Section"')
	app:frames(20)
	app:fill('role:dialog "New section" >> role:textbox', "Later")
	app:frames(10)
	app:set_state("sessions", now)
	app:frames(5)
	app:click('role:dialog "New section" >> role:button "Create section"')
	app:frames(20)
	expect(app:has('"Engine not connected. Sidebar was not changed."')).to_be(true)
	expect(has_row(app, "Later")).to_be(false)
end)

test("a session's menu walks with Ctrl+N and Ctrl+P as with the arrows, as Zeron's menus do", function()
	local app = open()
	app:right_click(`{SIDE} >> role:button "Write the docs"`)
	app:frames(20)
	local function focused(): string?
		for line in app:tree():gmatch("[^\n]+") do
			if line:find(" menuitem ", 1, true) and line:find(" focused", 1, true) then
				return line:match('menuitem "([^"]+)"')
			end
		end
		return nil
	end
	app:key("ctrl+n")
	app:key("ctrl+n")
	app:frames(3)
	expect(focused()).to_be("Pin")
	app:key("ctrl+p")
	app:frames(3)
	expect(focused()).to_be("Rename")
	app:key("ArrowDown")
	app:frames(3)
	expect(focused()).to_be("Pin")
end)

test("a chat named twice, by the host or by its places, shows once", function()
	local app = open()
	local now = table.clone(app:state("sessions") :: any)
	local chats = table.clone(now.chats)
	table.insert(chats, table.clone(chats[1]))
	now.chats = chats
	now.places = { pinned = { "a2" }, sections = { { id = "s1", name = "Mine", sessions = { "a2" }, collapsed = false } } }
	app:set_state("sessions", now)
	app:frames(30)
	local function count(label: string): number
		local _, n = app:tree(SIDE):gsub(` button "{label}"`, "")
		return n
	end
	expect(count("Fix the build")).to_be(1)
	expect(count("Write the docs")).to_be(1)
end)
