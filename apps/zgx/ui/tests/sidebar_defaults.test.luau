-- What the sidebar opens with before anyone changes it: Activity off (it is
-- offered nowhere), the person's own groups and nothing else grouped, last
-- updated first, no empty projects, archived chats shown (the fork's default).

test("the sidebar opens without Activity, on the person's own groups", function()
	local app = mount("sidebar_defaults_fixture.luau")
	app:frames(2)
	local seen = app:state("sidebar_defaults")
	expect(seen.activity).to_be(false)
	expect(seen.organize).to_be("")
	expect(seen.sort).to_be("updated")
	expect(seen.empty_projects).to_be(false)
	expect(seen.archived).to_be(true)
end)
