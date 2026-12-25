local function shapes(): { [string]: any }
	local app = mount("markdown_pictures_fixture.luau")
	app:frames(2)
	expect(app:error()).to_be_nil()
	return app:state("fixture_markdown_pictures")
end

test("find parses as markdown draws: pictures together are one block", function()
	local s = shapes()
	expect(s["find:Three:\n![a](a.png)\n![b](b.png)\nDone."]).to_be("p:Three: pics:a.png,b.png p:Done.")
	expect(s["find:![a](a.png)\n\n![b](b.png)"]).to_be("pics:a.png,b.png")
	expect(s["find:![a](a.png)\n\nWords.\n\n![b](b.png)"]).to_be("img:a.png p:Words. img:b.png")
end)

test("find counts a paragraph's words, not a picture's alt, and no match spans a picture", function()
	local s = shapes()
	expect(s["count:A shot ![shot](a.png) of the shot.|shot"]).to_be(2)
	expect(s["count:Fi![x](a.png)sh|fish"]).to_be(0)
end)
