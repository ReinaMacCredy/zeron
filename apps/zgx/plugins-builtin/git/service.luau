--!strict

local zeron = require("./zeron")("git")

local ENV = { LC_ALL = "C", GIT_TERMINAL_PROMPT = "0", GIT_OPTIONAL_LOCKS = "0" }
local BASE = {
	"-c", "core.quotepath=off", "-c", "color.ui=false", "-c", "core.pager=cat",
	"-c", "core.fsmonitor=false",
}
local MAX_DIFF = 600 * 1024
local MAX_FILES = 5000

local function merged(a: { [string]: string }, b: { [string]: string }?): { [string]: string }
	local out = table.clone(a)
	for k, v in b or {} do
		out[k] = v
	end
	return out
end

type Ran = { status: number, stdout: string, stderr: string }

local function run(cwd: string, args: { string }, opts: { stdin: string?, timeout: number?, env: { [string]: string }? }?): Ran
	local all = table.clone(BASE)
	table.insert(all, 1, cwd)
	table.insert(all, 1, "-C")
	for _, a in args do
		table.insert(all, a)
	end
	local o = opts or {}
	return zeron.run("git", all, { stdin = o.stdin, timeout = o.timeout or 30, env = merged(ENV, o.env) }):await()
end

local function said(r: Ran): string
	local text = if r.stderr ~= "" then r.stderr else r.stdout
	text = string.gsub(text, "^%s+", "")
	text = string.gsub(text, "%s+$", "")
	return if text == "" then `git stopped ({r.status})` else text
end

local function first_line(words: string): string
	for line in string.gmatch(words .. "\n", "([^\n]*)\n") do
		local l = string.gsub(string.gsub(line, "^%s+", ""), "%s+$", "")
		if l ~= "" and not string.match(l, "^hint:") then
			l = string.gsub(l, "^fatal:%s*", "")
			l = string.gsub(l, "^error:%s*", "")
			l = string.gsub(l, "^warning:%s*", "")
			return (string.gsub(l, "^%l", string.upper))
		end
	end
	return words
end

local function classified(words: string): string
	if string.find(words, "not a git repository", 1, true) then
		return "not_a_repo: " .. first_line(words)
	end
	local name = string.match(words, "ambiguous argument '([^']+)'")
		or string.match(words, "bad revision '([^']+)'")
		or string.match(words, "Not a valid object name ([^%s]+)")
		or string.match(words, "invalid reference: ([^%s]+)")
	if name then
		return "no_ref: " .. name
	end
	if string.find(words, "dubious ownership", 1, true) then
		return "unsafe_dir: " .. first_line(words)
	end
	if string.find(words, "index.lock", 1, true) then
		return "locked: " .. first_line(words)
	end
	return "git: " .. first_line(words)
end

local function git(cwd: string, args: { string }, opts: any?): string
	local r = run(cwd, args, opts)
	if r.status == -1 then
		error("timeout: git took too long", 0)
	end
	if r.status ~= 0 then
		error(classified(said(r)), 0)
	end
	return r.stdout
end

local short_refs: (decorated: string) -> ({ string }, { string })

local function trim(s: string): string
	return (string.gsub(string.gsub(s, "^%s+", ""), "%s+$", ""))
end

local folders: { string } = {}
local function among(cwd: string): boolean
	for _, f in folders do
		local root = if string.sub(f, -1) == "/" then string.sub(f, 1, -2) else f
		if cwd == root or string.sub(cwd, 1, #root + 1) == root .. "/" then
			return true
		end
	end
	return false
end

local function check_cwd(cwd: any): string
	if type(cwd) ~= "string" or cwd == "" or string.sub(cwd, 1, 1) ~= "/" then
		error("no_checkout: This chat has no folder to look in", 0)
	end
	for part in string.gmatch(cwd, "[^/]+") do
		if part == "." or part == ".." then
			error("no_checkout: This chat has no folder to look in", 0)
		end
	end
	cwd = if #cwd > 1 and string.sub(cwd, -1) == "/" then string.sub(cwd, 1, -2) else cwd
	if not among(cwd) then
		folders = zeron.folders():await() or {}
	end
	if not among(cwd) then
		error("not_a_checkout: That folder isn't one of this device's chats or projects", 0)
	end
	return cwd
end

local function check_oid(oid: any, what: string): string
	if type(oid) ~= "string" or not string.match(oid, "^%x+$") or #oid < 4 or #oid > 64 then
		error(`bad_ref: {what} isn't an object id`, 0)
	end
	return oid
end

local function check_rev(rev: any, what: string): string
	if type(rev) ~= "string" or rev == "" or #rev > 255 or string.sub(rev, 1, 1) == "-"
		or string.find(rev, "[%c%s~^:?*%[\\]") or string.find(rev, "..", 1, true)
	then
		error(`bad_ref: {what} isn't a branch's name`, 0)
	end
	return rev
end

local function check_new_name(cwd: string, name: any, args: { string }, kind: string): string
	local wanted = if type(name) == "string" then trim(name) else ""
	if wanted == "" then
		error("bad_name: Give it a name", 0)
	end
	table.insert(args, (if kind == "tag" then "refs/tags/" else "") .. wanted)
	if string.sub(wanted, 1, 1) == "-" or run(cwd, args).status ~= 0 then
		error(`bad_name: "{wanted}" can't be a {kind}'s name`, 0)
	end
	return wanted
end

local held: { [string]: boolean } = {}
local function exclusive<T>(cwd: string, fn: () -> T): T
	while held[cwd] do
		zeron.sleep(0.02):await()
	end
	held[cwd] = true
	local ok, value = pcall(fn)
	held[cwd] = nil
	if not ok then
		error(value, 0)
	end
	return value
end

type Known = { dir: string, empty: string, base: string?, base_at: number?, who: string?, urls: { [string]: string }? }
local known: { [string]: Known } = {}
local function repo(cwd: string): Known
	local k = known[cwd]
	if k then
		return k
	end
	local dir = trim(git(cwd, { "rev-parse", "--absolute-git-dir" }))
	local empty = trim(git(cwd, { "hash-object", "-t", "tree", "--stdin" }, { stdin = "" }))
	k = { dir = dir, empty = empty }
	known[cwd] = k
	return k
end

local function exists(cwd: string, names: { string }): { [string]: string }
	local r = run(cwd, { "cat-file", "--batch-check" }, { stdin = table.concat(names, "\n") .. "\n" })
	local out: { [string]: string } = {}
	local i = 0
	for line in string.gmatch(r.stdout, "[^\n]+") do
		i += 1
		local sha = string.match(line, "^(%x+) ")
		if sha and names[i] then
			out[names[i]] = sha
		end
	end
	return out
end

local function snapshot(cwd: string, head: string?): string
	local r = repo(cwd)
	local index = r.dir .. "/zeron-git.index"
	local own = { GIT_INDEX_FILE = index }
	local seeded = if head
		then run(cwd, { "read-tree", "--index-output=" .. index, "-m", head })
		else { status = 1, stdout = "", stderr = "" }
	if seeded.status ~= 0 then
		git(cwd, if head then { "read-tree", head } else { "read-tree", "--empty" }, { env = own })
	end
	git(cwd, { "add", "-A", "--", ":/" }, { env = own, timeout = 120 })
	return trim(git(cwd, { "write-tree" }, { env = own }))
end

local function base_of(cwd: string): string?
	local r = repo(cwd)
	if r.base_at and os.time() - r.base_at < 60 then
		return r.base
	end
	local base: string? = nil
	local sym = run(cwd, { "symbolic-ref", "-q", "--short", "refs/remotes/origin/HEAD" })
	local candidates = { "origin/main", "origin/master", "main", "master" }
	if sym.status == 0 and trim(sym.stdout) ~= "" then
		table.insert(candidates, 1, trim(sym.stdout))
	end
	local found = exists(cwd, candidates)
	for _, c in candidates do
		if found[c] then
			base = c
			break
		end
	end
	r.base, r.base_at = base, os.time()
	r.who = trim(run(cwd, { "config", "--get", "user.name" }).stdout)
	local urls: { [string]: string } = {}
	for line in string.gmatch(run(cwd, { "remote", "-v" }).stdout, "[^\n]+") do
		local name, url = string.match(line, "^(%S+)%s+(%S+)%s+%(fetch%)")
		if name then
			urls[name] = url
		end
	end
	r.urls = urls
	return base
end

local function checksum(text: string): string
	local h = 5381
	for i = 1, #text do
		h = (h * 33 + string.byte(text, i)) % 4294967291
	end
	return string.format("%08x%d", h, #text)
end

export type File = { path: string, old: string?, status: string, x: string?, y: string?, stage: string?, add: number?, del: number?, rev: string? }

local function read_status(out: string): (any, { File })
	local head: any = { ahead = 0, behind = 0 }
	local files: { File } = {}
	local parts = string.split(out, "\0")
	local i = 1
	while i <= #parts do
		local line = parts[i]
		i += 1
		if line == "" then
			continue
		end
		local kind = string.sub(line, 1, 1)
		if kind == "#" then
			local oid = string.match(line, "^# branch%.oid (.+)$")
			local name = string.match(line, "^# branch%.head (.+)$")
			local up = string.match(line, "^# branch%.upstream (.+)$")
			local a, b = string.match(line, "^# branch%.ab %+(%d+) %-(%d+)$")
			if oid then
				head.oid = if oid == "(initial)" then nil else oid
			elseif name then
				head.branch = if name == "(detached)" then nil else name
			elseif up then
				head.upstream = up
			elseif a then
				head.ahead, head.behind = tonumber(a), tonumber(b)
			end
		elseif kind == "1" then
			local xy, path = string.match(line, "^1 (..) %S+ %S+ %S+ %S+ %S+ %S+ (.+)$")
			if xy and path then
				table.insert(files, { path = path, x = string.sub(xy, 1, 1), y = string.sub(xy, 2, 2), status = "modified" })
			end
		elseif kind == "2" then
			local xy, path = string.match(line, "^2 (..) %S+ %S+ %S+ %S+ %S+ %S+ %S+ (.+)$")
			local old = parts[i]
			i += 1
			if xy and path then
				table.insert(files, { path = path, old = old, x = string.sub(xy, 1, 1), y = string.sub(xy, 2, 2), status = "renamed" })
			end
		elseif kind == "u" then
			local path = string.match(line, "^u .. %S+ %S+ %S+ %S+ %S+ %S+ %S+ %S+ (.+)$")
			if path then
				table.insert(files, { path = path, x = "U", y = "U", status = "conflict" })
			end
		elseif kind == "?" then
			table.insert(files, { path = string.sub(line, 3), x = "?", y = "?", status = "added" })
		end
	end
	for _, f in files do
		if f.status == "conflict" then
			f.stage = "none"
		elseif f.x == "?" then
			f.stage = "none"
		elseif f.x ~= "." and f.y == "." then
			f.stage = "all"
		elseif f.x ~= "." then
			f.stage = "some"
		else
			f.stage = "none"
		end
		if f.status == "modified" then
			local c = if f.x ~= "." then f.x else f.y
			if c == "A" then
				f.status = "added"
			elseif c == "D" then
				f.status = "deleted"
			end
		end
	end
	return head, files
end

local function status_now(cwd: string): any
	local out = git(cwd, { "status", "--porcelain=v2", "--branch", "-z", "--untracked-files=all" }, { timeout = 60 })
	local head, files = read_status(out)
	head.index = checksum(out)
	local states = exists(cwd, { "MERGE_HEAD", "REBASE_HEAD", "CHERRY_PICK_HEAD", "REVERT_HEAD" })
	head.state = if states.REBASE_HEAD
		then "rebase"
		elseif states.MERGE_HEAD then "merge"
		elseif states.CHERRY_PICK_HEAD then "cherry_pick"
		elseif states.REVERT_HEAD then "revert"
		else nil
	local conflicts = 0
	for _, f in files do
		if f.status == "conflict" then
			conflicts += 1
		end
	end
	head.conflicts = conflicts
	head.changes = #files
	return head, files
end

local function status(cwd: string, refs: boolean?): any
	return exclusive(cwd, function(): any
		local head, _files = status_now(cwd)
		head.tree = snapshot(cwd, head.oid)
		head.device = zeron.device.name
		local base = base_of(cwd)
		head.base = base
		head.who = repo(cwd).who
		if base and head.oid then
			local counted = run(cwd, { "rev-list", "--left-right", "--count", `{base}...HEAD` })
			local behind, ahead = string.match(counted.stdout, "^(%d+)%s+(%d+)")
			if ahead then
				head.base_ahead, head.base_behind = tonumber(ahead), tonumber(behind)
			end
		end
		if head.upstream then
			head.pushed = head.ahead == 0
		else
			head.pushed = false
		end
		local remotes = run(cwd, { "remote" })
		head.remote = string.match(remotes.stdout, "^([^\n]+)")
		local remote = (head.upstream and string.match(head.upstream, "^([^/]+)/")) or head.remote
		head.remote_url = remote and (repo(cwd).urls or {})[remote] or nil
		head.remotes = repo(cwd).urls
		if refs then
			head.refs = checksum(git(cwd, { "for-each-ref", "--format=%(objectname) %(refname)" }))
		end
		return head
	end)
end

local STATUS_OF: { [string]: string } = { A = "added", D = "deleted", M = "modified", R = "renamed", C = "added", T = "modified", U = "conflict" }

local function read_diff(out: string): { File }
	local parts = string.split(out, "\0")
	local files: { File } = {}
	local by_path: { [string]: File } = {}
	local i = 1
	while i <= #parts do
		local p = parts[i]
		i += 1
		if string.sub(p, 1, 1) == ":" then
			local src, dst, letter = string.match(p, "^:%S+ %S+ (%x+) (%x+) (%a)")
			local rev = if dst and not string.match(dst, "^0+$") then dst else src
			local f: File
			if letter == "R" or letter == "C" then
				local old, new = parts[i], parts[i + 1]
				i += 2
				f = { path = new, old = if letter == "R" then old else nil, status = STATUS_OF[letter] or "modified", rev = rev }
			else
				local path = parts[i]
				i += 1
				f = { path = path, status = STATUS_OF[letter or "M"] or "modified", rev = rev }
			end
			table.insert(files, f)
			by_path[f.path] = f
		elseif p ~= "" then
			local a, d, path = string.match(p, "^([%d%-]+)\t([%d%-]+)\t(.*)$")
			if a then
				if path == "" then
					i += 1
					path = parts[i]
					i += 1
				end
				local f = by_path[path]
				if f then
					f.add = tonumber(a) or 0
					f.del = tonumber(d) or 0
					if a == "-" then
						f.binary = true :: any
					end
				end
			end
		end
	end
	return files
end

local function diff_files(cwd: string, a: string, b: string): { File }
	local out = git(cwd, { "diff", "--raw", "--numstat", "-z", "-M", "--no-ext-diff", a, b }, { timeout = 60 })
	return read_diff(out)
end

local turns = zeron.store("turns", {})
local used = zeron.store("used", false)
local plain = zeron.store("plain", {})
local running: { [string]: boolean } = {}

local function mark(chat: string, told: boolean)
	local kept = turns:get() or {}
	local was = kept[chat]
	if was and was.told ~= told then
		kept = table.clone(kept)
		kept[chat] = table.clone(was)
		kept[chat].told = told
		turns:set(kept)
	end
end

local function not_plain(cwd: string)
	local kept = plain:get() or {}
	if kept[cwd] then
		kept = table.clone(kept)
		kept[cwd] = nil
		plain:set(kept)
	end
end

local function changes(args: any): any
	local cwd = check_cwd(args.cwd)
	local scope = args.scope or "working"
	return exclusive(cwd, function(): any
		local r = repo(cwd)
		local head: any, files: any, tree: any
		if scope ~= "commit" then
			head, files = status_now(cwd)
			tree = snapshot(cwd, head.oid)
		end
		local out: any = { scope = scope, b = tree, head = head }
		if scope == "working" then
			local from = head.oid or r.empty
			local lines = diff_files(cwd, from, tree)
			local by_path: { [string]: File } = {}
			for _, f in lines do
				by_path[f.path] = f
			end
			for _, f in files do
				local d = by_path[f.path]
				f.add = if d then d.add else 0
				f.del = if d then d.del else 0
				if d and (d :: any).binary then
					(f :: any).binary = true
				end
				f.rev = `{if d then d.rev or "" else ""}{f.x}{f.y}`
				f.x, f.y = nil, nil
			end
			out.a = from
			out.files = files
		elseif scope == "branch" then
			local base = if args.base ~= nil then check_rev(args.base, "The base") else base_of(cwd)
			if not base then
				error("no_base: There's no branch to compare with", 0)
			end
			if not exists(cwd, { base })[base] then
				error(`no_ref: {base}`, 0)
			end
			local mb = run(cwd, { "merge-base", "--end-of-options", base, "HEAD" })
			if mb.status ~= 0 then
				error(`no_base: {base} and this branch share no history`, 0)
			end
			out.a = trim(mb.stdout)
			out.base = base
			out.files = diff_files(cwd, out.a, tree)
		elseif scope == "turn" then
			local turn = (turns:get() or {})[args.chat or ""]
			if not turn or turn.cwd ~= cwd then
				error("no_turn: No turn has started here since Zeron was set up", 0)
			end
			out.a = turn.tree
			out.at = turn.at
			out.files = diff_files(cwd, turn.tree, tree)
		elseif scope == "commit" then
			local sha = check_oid(args.sha, "The commit")
			local parents = string.split(trim(git(cwd, { "rev-list", "--parents", "-n", "1", "--end-of-options", sha })), " ")
			out.a = if args.base ~= nil then check_oid(args.base, "The base") elseif parents[2] then parents[2] else r.empty
			out.b = parents[1]
			if args.fork then
				local mb = run(cwd, { "merge-base", "--end-of-options", out.a, out.b })
				if mb.status == 0 then
					out.a = trim(mb.stdout)
				end
			end
			out.files = diff_files(cwd, out.a, out.b)
		else
			error(`bad_scope: {scope}`, 0)
		end
		if #out.files > MAX_FILES then
			out.total = #out.files
			local kept = {}
			for i = 1, MAX_FILES do
				kept[i] = out.files[i]
			end
			out.files = kept
		end
		return out
	end)
end

local function diff(args: any): any
	local cwd = check_cwd(args.cwd)
	local a, b = check_oid(args.a, "a"), check_oid(args.b, "b")
	assert(type(args.path) == "string" and args.path ~= "", "diff needs a, b and path")
	local paths = { args.path }
	if type(args.old) == "string" and args.old ~= "" and args.old ~= args.path then
		table.insert(paths, 1, args.old)
	end
	local cmd = { "diff", "--no-ext-diff", "-M", "--end-of-options", a, b, "--" }
	for _, p in paths do
		table.insert(cmd, ":(top,literal)" .. p)
	end
	local text = git(cwd, cmd, { timeout = 60 })
	local cut = #text > MAX_DIFF
	if cut then
		text = string.sub(text, 1, MAX_DIFF)
		text = string.match(text, "^(.*)\n") or text
	end
	return { text = text, cut = cut }
end

local SEP, END = "\x1f", "\x1e"

local function history(args: any): any
	local cwd = check_cwd(args.cwd)
	local limit = math.clamp(tonumber(args.limit) or 200, 1, 1000)
	local skip = math.max(0, tonumber(args.skip) or 0)
	local head = run(cwd, { "rev-parse", "-q", "--verify", "HEAD" })
	if head.status ~= 0 then
		return { commits = {}, more = false }
	end
	local refs = { "HEAD" }
	local tips: { string } = {}
	if type(args.tips) == "table" and #args.tips > 0 then
		local names: { string } = {}
		for i, name in args.tips do
			names[i] = "refs/heads/" .. check_rev(name, "The branch")
		end
		local found = exists(cwd, names)
		for _, name in names do
			if found[name] then
				table.insert(tips, name)
			end
		end
	end
	if #tips > 0 then
		refs = tips
	elseif args.all then
		refs = if args.remotes == false then { "HEAD", "--branches", "--tags" } else { "HEAD", "--branches", "--remotes", "--tags" }
	else
		local up = run(cwd, { "rev-parse", "-q", "--abbrev-ref", "--symbolic-full-name", "@{upstream}" })
		if up.status == 0 and trim(up.stdout) ~= "" then
			table.insert(refs, trim(up.stdout))
		end
		local base = base_of(cwd)
		if base and base ~= refs[2] then
			table.insert(refs, base)
		end
	end
	local cmd = {
		"log",
		"--topo-order",
		"--decorate=full",
		`--format=%H{SEP}%P{SEP}%an{SEP}%ae{SEP}%at{SEP}%D{SEP}%s{END}`,
		"-n",
		tostring(limit + 1),
		"--skip",
		tostring(skip),
	}
	if args.remotes == false then
		table.insert(cmd, "--decorate-refs-exclude=refs/remotes")
	end
	local query = if type(args.query) == "string" then trim(args.query) else ""
	local named = if #query >= 7 and #query <= 64 and string.match(query, "^%x+$")
		then run(cwd, { "rev-parse", "-q", "--verify", query .. "^{commit}" })
		else nil
	if named and named.status == 0 then
		table.insert(cmd, "--no-walk")
		refs = { trim(named.stdout) }
	elseif query ~= "" then
		table.insert(cmd, "-i")
		table.insert(cmd, "--fixed-strings")
		table.insert(cmd, `--grep={query}`)
	end
	for _, r in refs do
		table.insert(cmd, r)
	end
	table.insert(cmd, "--")
	local out = git(cwd, cmd, { timeout = 60 })
	local commits = {}
	for rec in string.gmatch(out, "([^\x1e]+)\x1e") do
		rec = string.gsub(rec, "^\n", "")
		local f = string.split(rec, SEP)
		if #f >= 7 then
			local refs_of, remotes = short_refs(f[6])
			table.insert(commits, {
				sha = f[1],
				parents = if f[2] == "" then {} else string.split(f[2], " "),
				author = f[3],
				email = f[4],
				at = tonumber(f[5]) or 0,
				refs = refs_of,
				remotes = remotes,
				subject = f[7],
			})
		end
	end
	local more = #commits > limit
	if more then
		table.remove(commits)
	end
	local unpushed: { string }? = nil
	if args.unpushed and trim(run(cwd, { "remote" }).stdout) ~= "" then
		unpushed = {}
		for sha in string.gmatch(run(cwd, { "rev-list", "-n", "1000", "HEAD", "--not", "--remotes" }).stdout, "%x+") do
			table.insert(unpushed, sha)
		end
	end
	return { commits = commits, more = more, refs = refs, unpushed = unpushed }
end

local function branches(args: any): any
	local cwd = check_cwd(args.cwd)
	local out = git(cwd, {
		"for-each-ref",
		"--sort=-committerdate",
		`--format=%(refname){SEP}%(refname:short){SEP}%(committerdate:unix){SEP}%(upstream:short){SEP}%(upstream:track){SEP}%(HEAD){SEP}%(contents:subject)`,
		"refs/heads",
		"refs/remotes",
	})
	local list = {}
	local locals: { [string]: boolean } = {}
	for line in string.gmatch(out, "[^\n]+") do
		local f = string.split(line, SEP)
		local full, short = f[1], f[2]
		if string.match(full, "/HEAD$") then
			continue
		end
		local remote = string.sub(full, 1, 13) == "refs/remotes/"
		local ahead = tonumber(string.match(f[5] or "", "ahead (%d+)") or "0")
		local behind = tonumber(string.match(f[5] or "", "behind (%d+)") or "0")
		if not remote then
			locals[short] = true
		end
		table.insert(list, {
			name = short,
			remote = remote,
			at = tonumber(f[3]) or 0,
			upstream = if f[4] ~= "" then f[4] else nil,
			ahead = ahead,
			behind = behind,
			current = f[6] == "*",
			subject = f[7],
		})
	end
	local out_list = {}
	for _, b in list do
		if b.remote then
			local local_name = string.match(b.name, "^[^/]+/(.+)$")
			if local_name and locals[local_name] then
				continue
			end
			b.local_name = local_name
		end
		table.insert(out_list, b)
	end
	return { branches = out_list }
end

short_refs = function(decorated: string): ({ string }, { string })
	local refs, remotes = {}, {}
	for name in string.gmatch(decorated, "[^,]+") do
		name = trim(name)
		if name ~= "" then
			local head = string.match(name, "^HEAD %-> (.+)$")
			local full = head or name
			local short = full
			local remote = false
			if string.sub(full, 1, 11) == "refs/heads/" then
				short = string.sub(full, 12)
			elseif string.sub(full, 1, 13) == "refs/remotes/" then
				short = string.sub(full, 14)
				remote = true
			elseif string.sub(full, 1, 15) == "tag: refs/tags/" then
				short = "tag: " .. string.sub(full, 16)
			end
			table.insert(refs, if head then `HEAD -> {short}` else short)
			if remote then
				table.insert(remotes, short)
			end
		end
	end
	return refs, remotes
end

local function commit_of(args: any): any
	local cwd = check_cwd(args.cwd)
	local sha = check_oid(args.sha, "The commit")
	local out = git(cwd, { "show", "-s", `--format=%H{SEP}%P{SEP}%an{SEP}%ae{SEP}%at{SEP}%cn{SEP}%ce{SEP}%ct{SEP}%D{SEP}%s{SEP}%b`, "--end-of-options", sha })
	local f = string.split(out, SEP)
	local stat = run(cwd, { "diff-tree", "--root", "--no-commit-id", "-r", "--numstat", "-M", "--end-of-options", sha })
	local adds, dels, files = 0, 0, 0
	for a, d in string.gmatch(stat.stdout, "([%d%-]+)\t([%d%-]+)\t[^\n]*") do
		files += 1
		adds += tonumber(a) or 0
		dels += tonumber(d) or 0
	end
	return {
		sha = f[1],
		parents = if (f[2] or "") == "" then {} else string.split(f[2], " "),
		author = f[3],
		email = f[4],
		at = tonumber(f[5]) or 0,
		committer = f[6],
		committer_email = f[7],
		committed = tonumber(f[8]) or 0,
		refs = f[9],
		subject = f[10],
		body = trim(f[11] or ""),
		files = files,
		adds = adds,
		dels = dels,
	}
end

local function paths_of(args: any): { string }
	local list = args.paths
	assert(type(list) == "table" and #list > 0, "say which files")
	for _, p in list do
		assert(type(p) == "string" and p ~= "", "each file is a path")
	end
	return list
end

local function with_paths(cmd: { string }, paths: { string }): { string }
	local out = table.clone(cmd)
	table.insert(out, "--")
	for _, p in paths do
		table.insert(out, ":(top,literal)" .. p)
	end
	return out
end

local function stage(args: any): any
	local cwd = check_cwd(args.cwd)
	return exclusive(cwd, function(): any
		if args.all then
			git(cwd, { "add", "-A", "--", ":/" })
		else
			git(cwd, with_paths({ "add", "-A" }, paths_of(args)))
		end
		return true
	end)
end

local function unstage(args: any): any
	local cwd = check_cwd(args.cwd)
	return exclusive(cwd, function(): any
		local has_head = run(cwd, { "rev-parse", "-q", "--verify", "HEAD" }).status == 0
		if args.all then
			if has_head then
				git(cwd, { "reset", "-q" })
			else
				git(cwd, { "rm", "-r", "-q", "--cached", "--", ":/" })
			end
		elseif has_head then
			local paths = table.clone(paths_of(args))
			local _, files = status_now(cwd)
			for _, f in files do
				if f.x == "R" and f.old and table.find(args.paths, f.path) then
					table.insert(paths, f.old)
				end
			end
			git(cwd, with_paths({ "restore", "--staged" }, paths))
		else
			git(cwd, with_paths({ "rm", "-r", "-q", "--cached" }, paths_of(args)))
		end
		return true
	end)
end

local function discard(args: any): any
	local cwd = check_cwd(args.cwd)
	local wanted: { [string]: boolean } = {}
	for _, p in paths_of(args) do
		wanted[p] = true
	end
	return exclusive(cwd, function(): any
		local head, files = status_now(cwd)
		local restore, remove, clean = {}, {}, {}
		for _, f in files do
			if not wanted[f.path] then
				continue
			end
			if f.x == "?" then
				table.insert(clean, f.path)
			elseif f.status == "renamed" and f.old then
				table.insert(restore, f.old)
				table.insert(remove, f.path)
			elseif f.x == "A" or not head.oid then
				table.insert(remove, f.path)
			else
				table.insert(restore, f.path)
			end
		end
		if #restore > 0 then
			git(cwd, with_paths({ "restore", "--source=HEAD", "--staged", "--worktree" }, restore))
		end
		if #remove > 0 then
			git(cwd, with_paths({ "rm", "-f", "-q", "-r" }, remove))
		end
		if #clean > 0 then
			git(cwd, with_paths({ "clean", "-f", "-q" }, clean))
		end
		return { restored = #restore, removed = #remove + #clean }
	end)
end

local function commit(args: any): any
	local cwd = check_cwd(args.cwd)
	local message = args.message
	if type(message) ~= "string" or trim(message) == "" then
		error("no_message: A commit needs a message", 0)
	end
	return exclusive(cwd, function(): any
		local cmd = { "commit", "-q", "--cleanup=strip", "-F", "-" }
		if args.amend then
			table.insert(cmd, "--amend")
		end
		local r = run(cwd, cmd, { stdin = message, timeout = 180 })
		if r.status ~= 0 then
			local words = said(r)
			if string.find(words, "nothing to commit", 1, true) or string.find(words, "nothing added to commit", 1, true) or string.find(words, "no changes added", 1, true) then
				error("nothing_staged: Nothing is staged to commit", 0)
			end
			if string.find(words, "Please tell me who you are", 1, true) or string.find(words, "user.email", 1, true) then
				error("no_identity: git doesn't know who you are on " .. zeron.device.name, 0)
			end
			error(classified(words), 0)
		end
		local sha = trim(git(cwd, { "rev-parse", "HEAD" }))
		return { sha = sha }
	end)
end

local function push(args: any): any
	local cwd = check_cwd(args.cwd)
	return exclusive(cwd, function(): any
		local branch = trim(run(cwd, { "symbolic-ref", "-q", "--short", "HEAD" }).stdout)
		if branch == "" then
			error("detached: There's no branch to push: HEAD is a commit of its own", 0)
		end
		local up = run(cwd, { "rev-parse", "-q", "--abbrev-ref", "--symbolic-full-name", "@{upstream}" })
		local cmd: { string }
		if up.status == 0 and trim(up.stdout) ~= "" then
			cmd = { "push", "--porcelain" }
		else
			local remote = string.match(run(cwd, { "remote" }).stdout, "^([^\n]+)")
			if not remote then
				error("no_remote: This repository has nowhere to push to", 0)
			end
			cmd = { "push", "--porcelain", "-u", remote, "HEAD" }
		end
		local r = run(cwd, cmd, { timeout = 240 })
		if r.status == -1 then
			error("timeout: The push took too long", 0)
		end
		if r.status ~= 0 then
			local words = said(r)
			local all = r.stdout .. "\n" .. r.stderr
			if string.find(all, "[rejected]", 1, true) or string.find(all, "non-fast-forward", 1, true) or string.find(all, "fetch first", 1, true) or string.find(all, "Updates were rejected", 1, true) then
				error("rejected: " .. words, 0)
			end
			if string.find(words, "Authentication failed", 1, true) or string.find(words, "Permission denied", 1, true) or string.find(words, "could not read Username", 1, true) then
				error("auth: " .. words, 0)
			end
			if string.find(words, "Could not resolve host", 1, true) or string.find(words, "unable to access", 1, true) then
				error("network: " .. words, 0)
			end
			error(classified(words), 0)
		end
		return { branch = branch }
	end)
end

local function check_settled(cwd: string)
	local waiting = exists(cwd, { "MERGE_HEAD", "REBASE_HEAD", "CHERRY_PICK_HEAD", "REVERT_HEAD" })
	if next(waiting) ~= nil or run(cwd, { "diff", "--name-only", "--diff-filter=U" }).stdout ~= "" then
		error("unfinished: Another merge or rebase is waiting here", 0)
	end
end

local function pull(args: any): any
	local cwd = check_cwd(args.cwd)
	return exclusive(cwd, function(): any
		check_settled(cwd)
		local r = run(cwd, { "pull", "--rebase", "--autostash", "--no-edit" }, { timeout = 240 })
		if r.status ~= 0 then
			local words = said(r)
			local states = exists(cwd, { "REBASE_HEAD" })
			if states.REBASE_HEAD or string.find(words, "CONFLICT", 1, true) then
				run(cwd, { "rebase", "--abort" })
				error("pull_conflicts: " .. words, 0)
			end
			if string.find(words, "no tracking information", 1, true) then
				error("no_upstream: This branch isn't on a remote yet", 0)
			end
			error(classified(words), 0)
		end
		return true
	end)
end

local function fetch(args: any): any
	local cwd = check_cwd(args.cwd)
	local r = run(cwd, { "fetch", "--prune", "--quiet" }, { timeout = 240 })
	if r.status ~= 0 then
		error(classified(said(r)), 0)
	end
	local k = known[cwd]
	if k then
		k.base_at = nil
	end
	return true
end

local function switch(args: any): any
	local cwd = check_cwd(args.cwd)
	local detach = if args.detach ~= nil then check_oid(args.detach, "The commit") else nil
	local name = if detach then detach else check_new_name(cwd, args.branch, { "check-ref-format", "--branch" }, "branch")
	local start = if type(args.start) == "string" and string.match(args.start, "^%x+$") then args.start else nil
	return exclusive(cwd, function(): any
		local cmd = if detach then { "switch", "--detach", detach } elseif args.create then { "switch", "-c", name } else { "switch", name }
		if args.create and start then
			table.insert(cmd, start)
		end
		local r = run(cwd, cmd, { timeout = 60 })
		if r.status ~= 0 then
			local words = said(r)
			if string.find(words, "would be overwritten", 1, true) then
				error("dirty: " .. words, 0)
			end
			if string.find(words, "already exists", 1, true) then
				error(`exists: There's a branch {name} already`, 0)
			end
			error(classified(words), 0)
		end
		local k = known[cwd]
		if k then
			k.base_at = nil
		end
		return { branch = name }
	end)
end

-- What each joins the checkout with, and the file git leaves while it waits on a conflict.
local JOINS: { [string]: { head: string, abort: { string } } } = {
	merge = { head = "MERGE_HEAD", abort = { "merge", "--abort" } },
	rebase = { head = "REBASE_HEAD", abort = { "rebase", "--abort" } },
	cherry_pick = { head = "CHERRY_PICK_HEAD", abort = { "cherry-pick", "--abort" } },
	revert = { head = "REVERT_HEAD", abort = { "revert", "--abort" } },
}

-- Runs one of JOINS. On a conflict it is undone, and the answer names the files.
local function join(cwd: string, kind: string, cmd: { string }): any
	check_settled(cwd)
	local r = run(cwd, cmd, { timeout = 240 })
	if r.status == 0 then
		return { oid = trim(git(cwd, { "rev-parse", "HEAD" })), already = string.find(r.stdout, "up to date", 1, true) ~= nil, stashed = string.find(r.stderr, "safe in the stash", 1, true) ~= nil }
	end
	local words = r.stdout .. "\n" .. r.stderr
	if string.find(words, "already a rebase", 1, true) then
		error("unfinished: Another merge or rebase is waiting here", 0)
	end
	local how = JOINS[kind]
	local files: { string } = {}
	for path in string.gmatch(run(cwd, { "diff", "--name-only", "--diff-filter=U", "-z" }).stdout, "[^%z]+") do
		table.insert(files, path)
	end
	if #files > 0 or exists(cwd, { how.head })[how.head] then
		git(cwd, how.abort)
	end
	if #files > 0 then
		return { conflicts = files }
	end
	if string.find(words, "would be overwritten", 1, true) or string.find(words, "Please commit", 1, true) or string.find(words, "please commit", 1, true) then
		error("dirty: " .. said(r), 0)
	end
	if string.find(words, "empty", 1, true) or string.find(words, "nothing to commit", 1, true) then
		error("nothing_new: This branch has those changes already", 0)
	end
	if string.find(words, "Please tell me who you are", 1, true) or string.find(words, "user.email", 1, true) then
		error("no_identity: git doesn't know who you are on " .. zeron.device.name, 0)
	end
	error(classified(said(r)), 0)
end

local function merge(args: any): any
	local cwd = check_cwd(args.cwd)
	local from = check_rev(args.from, "The branch")
	return exclusive(cwd, function(): any
		if run(cwd, { "symbolic-ref", "-q", "HEAD" }).status ~= 0 then
			error("detached: There's no branch to merge into: HEAD is a commit of its own", 0)
		end
		return join(cwd, "merge", { "merge", "--no-ff", "--no-edit", from })
	end)
end

local function rebase(args: any): any
	local cwd = check_cwd(args.cwd)
	local onto = check_oid(args.onto, "The commit")
	return exclusive(cwd, function(): any
		return join(cwd, "rebase", { "rebase", "--autostash", onto })
	end)
end

local function pick(kind: string, verb: string): (args: any) -> any
	return function(args: any): any
		local cwd = check_cwd(args.cwd)
		local sha = check_oid(args.sha, "The commit")
		return exclusive(cwd, function(): any
			local cmd = { verb }
			if kind == "revert" then
				table.insert(cmd, "--no-edit")
			end
			local parents = string.split(trim(git(cwd, { "rev-list", "--parents", "-n", "1", "--end-of-options", sha })), " ")
			if #parents > 2 then
				table.insert(cmd, "-m")
				table.insert(cmd, "1")
			end
			table.insert(cmd, sha)
			return join(cwd, kind, cmd)
		end)
	end
end

local function reset(args: any): any
	local cwd = check_cwd(args.cwd)
	local to = check_oid(args.to, "The commit")
	return exclusive(cwd, function(): any
		check_settled(cwd)
		-- (--keep: uncommitted changes stay as they are, and git refuses where they'd be lost.)
		local r = run(cwd, { "reset", "--keep", to }, { timeout = 60 })
		if r.status ~= 0 then
			local words = said(r)
			if string.find(words, "not uptodate", 1, true) or string.find(words, "would be overwritten", 1, true) then
				error("dirty: " .. words, 0)
			end
			error(classified(words), 0)
		end
		return true
	end)
end

local function tag(args: any): any
	local cwd = check_cwd(args.cwd)
	local sha = check_oid(args.sha, "The commit")
	local name = check_new_name(cwd, args.name, { "check-ref-format" }, "tag")
	return exclusive(cwd, function(): any
		local r = run(cwd, { "tag", "--no-sign", name, sha })
		if r.status ~= 0 then
			if string.find(said(r), "already exists", 1, true) then
				error(`tag_exists: There's a tag {name} already`, 0)
			end
			error(classified(said(r)), 0)
		end
		return { name = name }
	end)
end

local function delete_branch(args: any): any
	local cwd = check_cwd(args.cwd)
	local name = check_rev(args.branch, "The branch")
	return exclusive(cwd, function(): any
		local r = run(cwd, { "branch", "-D", name })
		if r.status ~= 0 then
			local words = said(r)
			if string.find(words, "checked out at", 1, true) or string.find(words, "used by worktree", 1, true) then
				error("branch_in_use: " .. words, 0)
			end
			error(classified(words), 0)
		end
		return true
	end)
end

-- What a risky action is about to touch, for the words that ask first.
local function reach(args: any): any
	local cwd = check_cwd(args.cwd)
	local function count(cmd: { string }): number
		return tonumber(trim(git(cwd, cmd))) or 0
	end
	if args.branch ~= nil then
		local name = check_rev(args.branch, "The branch")
		return { alone = count({ "rev-list", "--count", "refs/heads/" .. name, "--not", "HEAD", `--exclude={name}`, "--branches", "--remotes", "--tags" }) }
	end
	local sha = check_oid(args.sha, "The commit")
	local commits = count({ "rev-list", "--count", "--end-of-options", `{sha}..HEAD` })
	local own = count({ "rev-list", "--count", `{sha}..HEAD`, "--not", "--remotes" })
	return { commits = commits, pushed = commits - own }
end

-- A record's `told`: true while a turn the engine told of runs, false once it's over, nil when a window took it.
local function turn_start(args: any, told: boolean?, continues: boolean?): any
	local cwd = check_cwd(args.cwd)
	local chat = args.chat
	assert(type(chat) == "string" and chat ~= "", "turn_start needs the chat")
	if told and (plain:get() or {})[cwd] then
		return nil
	end
	local now = os.time()
	local was: any = nil
	local tree = exclusive(cwd, function(): string?
		was = (turns:get() or {})[chat]
		if was and was.cwd == cwd then
			local young = now - (was.at or 0) < 15
			if (told and (continues or was.told == nil and young)) or (not told and (was.told or young)) then
				return nil
			end
		end
		local head = run(cwd, { "rev-parse", "-q", "--verify", "HEAD" })
		if head.status ~= 0 and string.find(head.stderr, "not a git repository", 1, true) then
			local kept = table.clone(plain:get() or {})
			kept[cwd] = true
			plain:set(kept)
			error(classified(said(head)), 0)
		end
		return snapshot(cwd, if head.status == 0 then trim(head.stdout) else nil)
	end)
	if not tree then
		if told and running[chat] then
			mark(chat, true)
		end
		return was
	end
	not_plain(cwd)
	local kept = table.clone(turns:get() or {})
	local last = kept[chat]
	kept[chat] = { cwd = cwd, tree = tree, at = now, told = if told then running[chat] == true else nil }
	local ids = {}
	for id in kept do
		table.insert(ids, id)
	end
	if #ids > 200 then
		table.sort(ids, function(a, b)
			return (kept[a].at or 0) > (kept[b].at or 0)
		end)
		for i = 201, #ids do
			kept[ids[i]] = nil
		end
	end
	turns:set(kept)
	if not last or last.tree ~= tree or last.cwd ~= cwd then
		zeron.emit("turn", { chat = chat })
	end
	return kept[chat]
end

local function branch_totals(args: any): any
	local cwd = check_cwd(args.cwd)
	return exclusive(cwd, function(): any
		local head = run(cwd, { "rev-parse", "-q", "--verify", "HEAD" })
		local oid = if head.status == 0 then trim(head.stdout) else nil
		local base = base_of(cwd)
		if not base or not oid then
			return { base = base }
		end
		local mb = run(cwd, { "merge-base", base, "HEAD" })
		if mb.status ~= 0 then
			return { base = base }
		end
		local tree = snapshot(cwd, oid)
		local out = git(cwd, { "diff", "--numstat", "-z", "-M", "--no-ext-diff", trim(mb.stdout), tree }, { timeout = 60 })
		local adds, dels = 0, 0
		for a, d in string.gmatch(out, "(%d+)\t(%d+)\t") do
			adds += tonumber(a) :: number
			dels += tonumber(d) :: number
		end
		return { base = base, adds = adds, dels = dels }
	end)
end

local LEASE = 180
local QUIET = 250
local MAX_CHECKED = 512

local MOVES = { HEAD = true, index = true, ["packed-refs"] = true, config = true, MERGE_HEAD = true, REBASE_HEAD = true, CHERRY_PICK_HEAD = true, REVERT_HEAD = true }
local SHARED_MOVES = { ["packed-refs"] = true, config = true }

type Watched = {
	root: string,
	dir: string,
	common: string,
	stop: () -> (),
	cwds: { [string]: number },
	ignored: { [string]: boolean },
}
local watched: { [string]: Watched } = {}

local function under(path: string, folder: string): string?
	if path == folder then
		return ""
	end
	if string.sub(path, 1, #folder + 1) == folder .. "/" then
		return string.sub(path, #folder + 2)
	end
	return nil
end

local function moved_in(rel: string, shared: boolean): boolean
	if string.sub(rel, -5) == ".lock" then
		return false
	end
	if string.sub(rel, 1, 5) == "refs/" then
		return true
	end
	if shared then
		return SHARED_MOVES[rel] == true
	end
	return MOVES[rel] == true or string.sub(rel, 1, 13) == "rebase-merge/" or string.sub(rel, 1, 13) == "rebase-apply/"
end

local function kept(w: Watched, paths: { string }): boolean
	local asked: { string } = {}
	local seen: { [string]: boolean } = {}
	local candidates: { string } = {}
	for _, path in paths do
		if string.match(path, "^%.git/") or path == ".git" or string.find(path, "/.git/", 1, true) then
			continue
		end
		if string.match(path, "%.gitignore$") then
			table.clear(w.ignored)
			return true
		end
		local skip = false
		local prefix = ""
		local folders: { string } = {}
		for part in string.gmatch(path, "([^/]+)/") do
			prefix ..= part .. "/"
			if w.ignored[prefix] then
				skip = true
				break
			end
			table.insert(folders, prefix)
		end
		if skip then
			continue
		end
		table.insert(candidates, path)
		for _, x in { path, table.unpack(folders) } do
			if not seen[x] then
				seen[x] = true
				table.insert(asked, x)
			end
		end
	end
	if #candidates == 0 then
		return false
	end
	if #asked > MAX_CHECKED then
		return true
	end
	local r = run(w.root, { "check-ignore", "-z", "--stdin" }, { stdin = table.concat(asked, "\0") .. "\0" })
	if r.status > 1 or r.status < 0 then
		return true
	end
	local ignored: { [string]: boolean } = {}
	for name in string.gmatch(r.stdout, "([^%z]+)") do
		ignored[name] = true
		if string.sub(name, -1) == "/" then
			w.ignored[name] = true
		end
	end
	for _, path in candidates do
		if not ignored[path] then
			local inside = false
			local prefix = ""
			for part in string.gmatch(path, "([^/]+)/") do
				prefix ..= part .. "/"
				if ignored[prefix] then
					inside = true
					break
				end
			end
			if not inside then
				return true
			end
		end
	end
	return false
end

local function matters(w: Watched, changed: { [string]: any }): boolean
	local tree: { string } = {}
	for folder, paths in changed do
		if paths == true then
			return true
		end
		for _, rel in paths do
			local path = if rel == "" then folder else folder .. "/" .. rel
			local in_dir = under(path, w.dir)
			if in_dir then
				if moved_in(in_dir, false) then
					return true
				end
				continue
			end
			local in_common = under(path, w.common)
			if in_common then
				if moved_in(in_common, true) then
					return true
				end
				continue
			end
			local in_tree = under(path, w.root)
			if in_tree and in_tree ~= "" then
				table.insert(tree, in_tree)
			end
		end
	end
	return #tree > 0 and kept(w, tree)
end

local function keep_watched(cwd: string)
	local now = os.time()
	for root, w in watched do
		for c, at in w.cwds do
			if now - at > LEASE then
				w.cwds[c] = nil
			end
		end
		if next(w.cwds) == nil then
			w.stop()
			watched[root] = nil
		end
	end
	for _, w in watched do
		if w.cwds[cwd] then
			w.cwds[cwd] = now
			return
		end
	end
	local out = git(cwd, { "rev-parse", "--path-format=absolute", "--show-toplevel", "--git-dir", "--git-common-dir" })
	local lines = string.split(trim(out), "\n")
	local root, dir, common = lines[1], lines[2], lines[3]
	if not root or not dir or not common then
		return
	end
	local w = watched[root]
	if w then
		w.cwds[cwd] = now
		return
	end
	local folders = { root }
	for _, f in { dir, common } do
		local covered = false
		for _, g in folders do
			if under(f, g) then
				covered = true
			end
		end
		if not covered then
			table.insert(folders, f)
		end
	end
	local made: Watched = { root = root, dir = dir, common = common, stop = function() end, cwds = { [cwd] = now }, ignored = {} }
	made.stop = zeron.watch(folders, function(changed: any)
		if watched[root] ~= made then
			return
		end
		local ok, tell = pcall(matters, made, changed)
		if not ok or tell then
			local cwds = {}
			for c in made.cwds do
				table.insert(cwds, c)
			end
			zeron.emit("changed", { root = root, cwds = cwds })
		end
	end, { quiet = QUIET })
	watched[root] = made
end

zeron.serve("status", function(args: any): any
	local cwd = check_cwd(args.cwd)
	local s = status(cwd, args.refs == true)
	not_plain(cwd)
	if args.watch then
		if not used:get() then
			used:set(true)
		end
		local ok, why = pcall(keep_watched, cwd)
		if not ok then
			print(`watching {cwd}: {why}`)
		end
	end
	return s
end, { safe = true })
zeron.serve("changes", changes, { safe = true })
zeron.serve("diff", diff, { safe = true })
zeron.serve("history", history, { safe = true })
zeron.serve("branches", branches, { safe = true })
zeron.serve("commit_info", commit_of, { safe = true })
zeron.serve("branch_totals", branch_totals, { safe = true })
zeron.serve("stage", stage)
zeron.serve("unstage", unstage)
zeron.serve("discard", discard)
zeron.serve("commit", commit)
zeron.serve("push", push)
zeron.serve("pull", pull)
zeron.serve("fetch", fetch)
zeron.serve("switch", switch)
zeron.serve("merge", merge)
zeron.serve("rebase", rebase)
zeron.serve("cherry_pick", pick("cherry_pick", "cherry-pick"))
zeron.serve("revert", pick("revert", "revert"))
zeron.serve("reset", reset)
zeron.serve("tag", tag)
zeron.serve("delete_branch", delete_branch)
zeron.serve("reach", reach, { safe = true })
zeron.serve("turn_start", function(args: any): any
	return turn_start(args)
end)
zeron.on("turn.started", function(e: any)
	running[e.chat] = true
	-- A sub-chat no window lists has no record: the panel never shows it.
	if type(e.cwd) ~= "string" or not used:get() or (e.parent and not (turns:get() or {})[e.chat]) then
		return
	end
	zeron.task(function()
		local ok, why = pcall(turn_start, { cwd = e.cwd, chat = e.chat }, true, e.continues)
		if not ok then
			print(`turn_start for {e.chat}: {why}`)
		end
	end)
end)
zeron.on("turn.finished", function(e: any)
	running[e.chat] = nil
	mark(e.chat, false)
end)
