local Lines = require("../screens/instructions/lines")

local function round(text: string): string
	return Lines.serialize(Lines.parse(text))
end

local function lines_of(text: string): { string }
	local out = {}
	for l in string.gmatch(text, "[^\n]*\n?") do
		if l ~= "" then
			table.insert(out, l)
		end
	end
	return out
end

local function item(doc: any, text: string): any
	for _, it in doc.items do
		if it.text == text then
			return it
		end
	end
	error(`no item {text}`)
end

local function kinds(doc: any): string
	local out = {}
	for _, it in doc.items do
		table.insert(out, it.kind)
	end
	return table.concat(out, ",")
end

test("instructions lines: this repository's AGENTS.md reads and writes back byte for byte", function()
	local app = mount("instructions_fixture.luau")
	app:copy_file("tests/fixtures/instructions/repo-agents.md", "AGENTS.md")
	local text = app:read_file("AGENTS.md")
	expect(#text > 1000).to_be(true)
	local doc = Lines.parse(text)
	expect(Lines.serialize(doc)).to_be(text)
	expect(string.find(kinds(doc), "heading", 1, true) ~= nil).to_be(true)
	expect(string.find(kinds(doc), "bullet", 1, true) ~= nil).to_be(true)
	local target: any = nil
	for _, it in doc.items do
		if it.kind == "bullet" and string.find(it.raw, "\n.", 1) then
			target = it
			break
		end
	end
	expect(target ~= nil).to_be(true)
	local from = string.find(text, target.raw, 1, true) :: number
	Lines.set_text(doc, target.key, "Edited.")
	local out = Lines.serialize(doc)
	expect(string.sub(out, 1, from - 1)).to_be(string.sub(text, 1, from - 1))
	expect(string.sub(out, from, from + #target.prefix + 7)).to_be(target.prefix .. "Edited.\n")
	local rest = string.sub(out, from + #target.prefix + 8)
	expect(string.sub(text, #text - #rest + 1)).to_be(rest)
end)

test("instructions lines: odd files read and write back byte for byte", function()
	local cases = {
		"",
		"\n\n  \n",
		"no final newline",
		"# Title  \n\n- trailing spaces   \n- tab\tinside\n",
		"\t- tab indented\n\t\t- deeper\n",
		"* star\n+ plus\n1. one\n2) two\n",
		"# A\r\n\r\n- crlf one\r\n- crlf two\r\n",
		"---\ntitle: x\n---\n# After\n",
		"```sh\nmake test\n```\n- after\n",
		"```\nnever closed\n- not a bullet\n",
		"~~~\ntilde\n~~~\n",
		"| a | b |\n|---|---|\n| 1 | 2 |\n",
		"<details>\n<summary>x</summary>\n</details>\n",
		"@AGENTS.md\n\n- more\n",
		"Setext\n======\n\nTwo\n---\n",
		"    indented code\n    more\n",
		"- a bullet that wraps\n  onto a second line\n  and a third\n- next\n",
		"A paragraph\nof two lines.\n",
		"#notaheading\n####### seven\n- \n",
		"> one\n> two\n",
		"- a\n\n      code\n",
		"- a\n  ```sh\n  x\n  ```\n",
		"## T ##\n",
		"<!-- a\n\nb -->\n",
		"   \n- a\n  \n",
		"- héllo 日本\n",
		"para\n@AGENTS.md\nmore\n",
		"a\rb\n",
		"- top\n  - sub\n    ```bash\n    cargo build\n    ```\n- next\n",
		"10. ten\n    ```\n    code\n    ```\n",
		"a | b\n--- | ---\n1 | 2\n",
		"Intro words\na | b\n-|-\n",
		"- Run the tests with\n  ```make test``` before commit.\n- next\n",
		"```npm test``` runs the suite.\n\n- keep\n",
	}
	for _, text in cases do
		expect(round(text)).to_be(text)
	end
end)

test("instructions lines: locked blocks, headings, bullets and paragraphs are told apart", function()
	local doc = Lines.parse("# Shop\n\n## Build\n- Run make.\n  - Nested.\n\nPlain words\nmore words.\n\n```sh\nmake\n```\n| a |\n<b>x</b>\n\n@AGENTS.md\n")
	expect(kinds(doc)).to_be("heading,blank,heading,bullet,bullet,blank,para,blank,locked,locked,locked,blank,import")
	expect(item(doc, "Shop").depth).to_be(1)
	expect(item(doc, "Build").depth).to_be(2)
	expect(item(doc, "Nested.").depth).to_be(1)
	expect(item(doc, "Plain words more words.").kind).to_be("para")
	expect(Lines.editable(doc.items[9])).to_be(false)
	local nested = Lines.parse("- top\n  - sub\n    ```bash\n    cargo build\n    ```\n- next\n")
	expect(kinds(nested)).to_be("bullet,bullet,locked,bullet")
	Lines.set_text(nested, nested.items[2].key, "sub!")
	expect(Lines.serialize(nested)).to_be("- top\n  - sub!\n    ```bash\n    cargo build\n    ```\n- next\n")
	expect(kinds(Lines.parse("10. ten\n    ```\n    code\n\n    more\n    ```\n- after\n"))).to_be("bullet,locked,bullet")
	expect(kinds(Lines.parse("a | b\n--- | ---\n1 | 2\n\nwords\n"))).to_be("locked,blank,para")
	expect(kinds(Lines.parse("Intro words\na | b\n:-|-:\n"))).to_be("para,locked")
end)

test("instructions lines: an edit rewrites only its item, as one line, keeping its marker", function()
	local text = "# Notes\n\n* star bullet  \n\t- tab bullet\n- wraps here\n  and here\n- untouched   \n\nlast line"
	local doc = Lines.parse(text)
	Lines.set_text(doc, item(doc, "star bullet").key, "starred")
	Lines.set_text(doc, item(doc, "tab bullet").key, "tabbed\nwith a break")
	Lines.set_text(doc, item(doc, "wraps here and here").key, "joined")
	local out = Lines.serialize(doc)
	expect(out).to_be("# Notes\n\n* starred\n\t- tabbed with a break\n- joined\n- untouched   \n\nlast line")
	local crlf = Lines.parse("- a\r\n- b\r\n")
	Lines.set_text(crlf, item(crlf, "a").key, "A")
	expect(Lines.serialize(crlf)).to_be("- A\r\n- b\r\n")
	local same = Lines.parse("- keep  \n")
	Lines.set_text(same, same.items[1].key, "keep")
	expect(Lines.serialize(same)).to_be("- keep  \n")
end)

test("instructions lines: a removal takes exactly its lines and nothing else", function()
	local text = "# A\n- one\n- two\n  wrapped\n- three\n\nPara one\npara two\n"
	local doc = Lines.parse(text)
	Lines.remove(doc, item(doc, "two wrapped").key)
	Lines.remove(doc, item(doc, "Para one para two").key)
	expect(Lines.serialize(doc)).to_be("# A\n- one\n- three\n\n")
	local before = lines_of(text)
	local after = lines_of(Lines.serialize(doc))
	for _, l in after do
		expect(table.find(before, l) ~= nil).to_be(true)
	end
end)

test("instructions lines: an added line goes after the last line that isn't blank", function()
	local doc = Lines.parse("# A\n- one\n\n\n")
	local added = Lines.add(doc, "two")
	expect(Lines.serialize(doc)).to_be("# A\n- one\n- two\n\n\n")
	expect(added and added.key ~= doc.items[1].key).to_be(true)
	local bare = Lines.parse("- one")
	Lines.add(bare, "two")
	expect(Lines.serialize(bare)).to_be("- one\n- two")
	local crlf = Lines.parse("- one\r\n")
	Lines.add(crlf, "two")
	expect(Lines.serialize(crlf)).to_be("- one\r\n- two\r\n")
	local empty = Lines.parse("")
	Lines.add(empty, "first")
	expect(Lines.serialize(empty)).to_be("- first\n")
	expect(Lines.add(empty, "  \n ")).to_be_nil()
	local open = Lines.parse("- a\n  ```sh\nunclosed\n")
	Lines.add(open, "c")
	local closed = Lines.serialize(open)
	expect(closed).to_be("- a\n  ```sh\nunclosed\n  ```\n- c\n")
	expect(kinds(Lines.parse(closed))).to_be("bullet,locked,bullet")
	local unclosed = Lines.parse("```\nno end")
	Lines.add(unclosed, "c")
	expect(Lines.serialize(unclosed)).to_be("```\nno end\n```\n- c")
	local wrapped = Lines.parse("- Run the tests with\n  ```make test``` before commit.\n- next\n")
	expect(kinds(wrapped)).to_be("bullet,bullet")
	Lines.add(wrapped, "new line")
	expect(Lines.serialize(wrapped)).to_be("- Run the tests with\n  ```make test``` before commit.\n- next\n- new line\n")
	local inline = Lines.parse("```npm test``` runs the suite.\n\n- keep\n")
	expect(kinds(inline)).to_be("para,blank,bullet")
	Lines.add(inline, "new line")
	expect(Lines.serialize(inline)).to_be("```npm test``` runs the suite.\n\n- keep\n- new line\n")
	local tilde = Lines.parse("~~~ `odd` info\ncode\n")
	Lines.add(tilde, "new line")
	expect(Lines.serialize(tilde)).to_be("~~~ `odd` info\ncode\n~~~\n- new line\n")
end)

test("instructions lines: keys stay with their items through edits, removals and additions", function()
	local doc = Lines.parse("- a\n- b\n- c\n")
	local keys = { doc.items[1].key, doc.items[2].key, doc.items[3].key }
	Lines.remove(doc, keys[2])
	local added = Lines.add(doc, "d")
	Lines.set_text(doc, keys[3], "C")
	expect(doc.items[1].key).to_be(keys[1])
	expect(doc.items[2].key).to_be(keys[3])
	expect(added and table.find(keys, added.key) == nil).to_be(true)
end)

test("instructions lines: a new file is bullets, after an AGENTS.md import line when it has one", function()
	expect(Lines.compose({ "Run make test.", " ", "Two\nlines" })).to_be("- Run make test.\n- Two lines\n")
	expect(Lines.compose({ "Only what AGENTS.md lacks." }, "AGENTS.md")).to_be("@AGENTS.md\n\n- Only what AGENTS.md lacks.\n")
	expect(Lines.empty("  \n")).to_be(true)
	expect(Lines.empty("x")).to_be(false)
end)
