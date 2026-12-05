--!strict

local M = {}

export type Kind = "heading" | "bullet" | "para" | "blank" | "locked" | "import"
export type Item = {
	key: string,
	kind: Kind,
	raw: string,
	text: string,
	prefix: string,
	eol: string,
	depth: number,
	edited: boolean,
	close: string?,
}
export type Doc = { items: { Item }, eol: string, next: number, prefix: string }

local function split(text: string): { { body: string, eol: string } }
	local out = {}
	local at = 1
	local n = #text
	while at <= n do
		local nl = string.find(text, "\n", at, true)
		if not nl then
			table.insert(out, { body = string.sub(text, at), eol = "" })
			break
		end
		local body = string.sub(text, at, nl - 1)
		local eol = "\n"
		if string.sub(body, -1) == "\r" then
			body = string.sub(body, 1, -2)
			eol = "\r\n"
		end
		table.insert(out, { body = body, eol = eol })
		at = nl + 1
	end
	return out
end

local function blank(s: string): boolean
	return string.find(s, "^%s*$") ~= nil
end

local function fence(s: string): (string?, number?, string?)
	local indent, mark = string.match(s, "^([ \t]*)(```+)")
	if mark and string.find(string.sub(s, #(indent :: string) + #mark + 1), "`", 1, true) then
		return nil, nil, nil
	end
	if not mark then
		indent, mark = string.match(s, "^([ \t]*)(~~~+)")
	end
	if not mark then
		return nil, nil, nil
	end
	return string.sub(mark, 1, 1), #mark, indent
end

local function bullet(s: string): (string?, string?)
	local prefix, rest = string.match(s, "^([ \t]*[%-%*%+][ \t]+)(.*)$")
	if not prefix then
		prefix, rest = string.match(s, "^([ \t]*%d+[%.%)][ \t]+)(.*)$")
	end
	return prefix, rest
end

local function width(indent: string): number
	local w = 0
	for i = 1, #indent do
		w += if string.sub(indent, i, i) == "\t" then 4 else 1
	end
	return w
end

local function heading(s: string): (string?, string?)
	return string.match(s, "^(#+[ \t]+)(.*)$")
end

local function table_row(s: string): boolean
	return string.find(s, "^ ? ? ?|") ~= nil
end

local function delimiter_row(s: string): boolean
	if not string.find(s, "|", 1, true) then
		return false
	end
	local inner = string.gsub(string.gsub(s, "^[ \t]*|", ""), "|[ \t]*$", "")
	for cell in string.gmatch(inner .. "|", "([^|]*)|") do
		if not string.find(cell, "^[ \t]*:?%-+:?[ \t]*$") then
			return false
		end
	end
	return true
end

local function table_head(s: string, next_line: string?): boolean
	return next_line ~= nil and string.find(s, "|", 1, true) ~= nil and delimiter_row(next_line)
end

local function html(s: string): boolean
	return string.find(s, "^ ? ? ?<") ~= nil
end

local function import(s: string): boolean
	return string.find(s, "^@%S+%s*$") ~= nil
end

local function rule(s: string): boolean
	local c = string.match(s, "^ ? ? ?([%-%*_])")
	if not c then
		return false
	end
	local _, count = string.gsub(s, "%" .. c, "")
	return count >= 3 and string.find(s, "^[ \t%" .. c .. "]*$") ~= nil
end

local function level(hp: string?): number
	return if hp then #(string.match(hp, "^#+") or "") else 0
end

local function starts_block(s: string): boolean
	if blank(s) or fence(s) ~= nil or table_row(s) or html(s) or import(s) or rule(s) then
		return true
	end
	local h = heading(s)
	return (h ~= nil and level(h) <= 6) or bullet(s) ~= nil
end

local function underline(s: string): boolean
	return string.find(s, "^ ? ? ?=+%s*$") ~= nil or string.find(s, "^ ? ? ?%-+%s*$") ~= nil
end

local function trim(s: string): string
	return (string.gsub(string.gsub(s, "^%s+", ""), "%s+$", ""))
end

function M.parse(text: string, prefix: string?): Doc
	local lines = split(text)
	local doc: Doc = { items = {}, eol = "\n", next = 1, prefix = prefix or "l" }
	for _, l in lines do
		if l.eol ~= "" then
			doc.eol = l.eol
			break
		end
	end
	local function add(kind: Kind, from: number, to: number, fields: { text: string?, prefix: string?, depth: number? }?)
		local parts = table.create(to - from + 1)
		for i = from, to do
			table.insert(parts, lines[i].body .. lines[i].eol)
		end
		local f: { text: string?, prefix: string?, depth: number? } = fields or { text = nil, prefix = nil, depth = nil }
		table.insert(doc.items, {
			key = `{doc.prefix}{doc.next}`,
			kind = kind,
			raw = table.concat(parts),
			text = f.text or "",
			prefix = f.prefix or "",
			eol = lines[to].eol,
			depth = f.depth or 0,
			edited = false,
		})
		doc.next += 1
	end
	local i, n = 1, #lines
	if n > 0 and lines[1].body == "---" then
		local j = 2
		while j <= n and lines[j].body ~= "---" and lines[j].body ~= "..." do
			j += 1
		end
		if j <= n then
			add("locked", 1, j)
			i = j + 1
		end
	end
	while i <= n do
		local s = lines[i].body
		local mark, len, opened = fence(s)
		if mark then
			local j = i + 1
			while j <= n do
				local m2, l2, i2 = fence(lines[j].body)
				if m2 == mark and (l2 :: number) >= (len :: number) and width(i2 :: string) <= width(opened :: string) + 3 and blank((string.gsub(lines[j].body, "^%s*[`~]+", ""))) then
					break
				end
				j += 1
			end
			local to = math.min(j, n)
			add("locked", i, to)
			if j > n then
				doc.items[#doc.items].close = (opened :: string) .. string.rep(mark, len :: number)
			end
			i = to + 1
		elseif blank(s) then
			add("blank", i, i)
			i += 1
		elseif import(s) then
			add("import", i, i, { text = trim(string.sub(s, 2)) })
			i += 1
		elseif table_head(s, if i < n then lines[i + 1].body else nil) then
			local j = i + 1
			while j + 1 <= n and not blank(lines[j + 1].body) and string.find(lines[j + 1].body, "|", 1, true) do
				j += 1
			end
			add("locked", i, j)
			i = j + 1
		elseif table_row(s) then
			local j = i
			while j + 1 <= n and table_row(lines[j + 1].body) do
				j += 1
			end
			add("locked", i, j)
			i = j + 1
		elseif rule(s) then
			add("locked", i, i)
			i += 1
		elseif html(s) then
			local j = i
			while j + 1 <= n and not blank(lines[j + 1].body) do
				j += 1
			end
			add("locked", i, j)
			i = j + 1
		else
			local hp, ht = heading(s)
			local bp, bt = bullet(s)
			if hp and level(hp) <= 6 then
				add("heading", i, i, { prefix = hp, text = trim(ht :: string), depth = level(hp) })
				i += 1
			elseif bp then
				local parts = { trim(bt :: string) }
				local j = i
				while j + 1 <= n do
					local next_line = lines[j + 1].body
					if blank(next_line) or not string.find(next_line, "^[ \t]") or starts_block(next_line) then
						break
					end
					table.insert(parts, trim(next_line))
					j += 1
				end
				local indent = string.match(bp, "^[ \t]*") :: string
				add("bullet", i, j, { prefix = bp, text = table.concat(parts, " "), depth = width(indent) // 2 })
				i = j + 1
			elseif width(string.match(s, "^[ \t]*") :: string) >= 4 then
				local j = i
				while j + 1 <= n and not blank(lines[j + 1].body) and width(string.match(lines[j + 1].body, "^[ \t]*") :: string) >= 4 do
					j += 1
				end
				add("locked", i, j)
				i = j + 1
			else
				local parts = { trim(s) }
				local setext = false
				local j = i
				while j + 1 <= n and not blank(lines[j + 1].body) do
					local next_line = lines[j + 1].body
					if underline(next_line) then
						setext = true
					elseif starts_block(next_line) or table_head(next_line, lines[j + 2] and lines[j + 2].body) then
						break
					end
					table.insert(parts, trim(next_line))
					j += 1
				end
				if setext then
					add("locked", i, j)
				else
					add("para", i, j, { prefix = string.match(s, "^[ \t]*") :: string, text = table.concat(parts, " ") })
				end
				i = j + 1
			end
		end
	end
	return doc
end

local function one_line(text: string): string
	return trim((string.gsub(text, "[\r\n]+", " ")))
end

function M.serialize(doc: Doc): string
	local out = table.create(#doc.items)
	for _, it in doc.items do
		table.insert(out, it.raw)
	end
	return table.concat(out)
end

function M.find(doc: Doc, key: string): (Item?, number?)
	for i, it in doc.items do
		if it.key == key then
			return it, i
		end
	end
	return nil, nil
end

function M.editable(it: Item): boolean
	return it.kind == "heading" or it.kind == "bullet" or it.kind == "para"
end

function M.set_text(doc: Doc, key: string, text: string)
	local it = M.find(doc, key)
	if not it or not M.editable(it) then
		return
	end
	local line = one_line(text)
	if line == it.text and not it.edited then
		return
	end
	it.text = line
	it.edited = true
	it.raw = it.prefix .. line .. it.eol
end

function M.remove(doc: Doc, key: string)
	local _, at = M.find(doc, key)
	if at then
		table.remove(doc.items, at)
	end
end

function M.add(doc: Doc, text: string): Item?
	local line = one_line(text)
	if line == "" then
		return nil
	end
	local at = #doc.items
	while at > 0 and doc.items[at].kind == "blank" do
		at -= 1
	end
	local before = doc.items[at]
	local lead = before ~= nil and before.eol == ""
	local it: Item = {
		key = `{doc.prefix}{doc.next}`,
		kind = "bullet",
		raw = "",
		text = line,
		prefix = "- ",
		eol = if lead then "" else doc.eol,
		depth = 0,
		edited = true,
	}
	local closer = if before and before.close then before.close .. doc.eol else ""
	it.raw = (if lead then doc.eol else "") .. closer .. it.prefix .. line .. it.eol
	doc.next += 1
	table.insert(doc.items, at + 1, it)
	return it
end

function M.compose(lines: { string }, imports: string?): string
	local out = {}
	if imports then
		table.insert(out, `@{imports}\n\n`)
	end
	for _, l in lines do
		local line = one_line(l)
		if line ~= "" then
			table.insert(out, `- {line}\n`)
		end
	end
	return table.concat(out)
end

function M.empty(text: string?): boolean
	return text == nil or blank(text)
end

return M
