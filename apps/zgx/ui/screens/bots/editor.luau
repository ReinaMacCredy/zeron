local ds = require("@ds")
local locale = require("@ds/locale")
local look = require("@ds/profile_look")
local AgentMark = require("@ds/agent_mark")
local prefs = require("@app/screens/settings/prefs")
local Dock = require("@app/screens/chat/dock")
local sessions = require("@account/sessions")
local store = require("@app/screens/bots/store")
local avatar = require("@app/screens/bots/avatar")

local M = {}

M.NAME_MAX = 80
M.INSTRUCTIONS_MAX = store.INSTRUCTIONS_MAX
local SAVE_MS = 600

function M.Head(props: { left: Node, right: Node?, id: string?, h: number?, pr: number? }): Node
	return ui.row {
		id = props.id or "bot-page-head",
		w_full = true,
		h = props.h or ui.raw(62, "the mockup's page head"),
		shrink = 0,
		pl = ui.raw(20, "the mockup's page head"),
		pr = props.pr or ui.raw(14, "the mockup's page head"),
		gap = "$space.2",
		items = "center",
		border_sides = { 0, 0, 1, 0 },
		border_color = "$zeron.divider.subtle",
		props.left,
		ui.div { grow = 1 },
		props.right,
	}
end

function M.Ident(props: { id: string, bot: () -> store.Bot }): Node
	local bot = props.bot
	return ui.row {
		gap = ui.raw(10, "the mockup's page head"),
		items = "center",
		min_w = 0,
		avatar.Avatar {
			id = props.id .. "-avatar",
			size = 34,
			look = function(): avatar.Look
				return bot().avatar
			end,
		},
		ui.column {
			min_w = 0,
			gap = ui.raw(3, "the mockup's page head"),
			ui.text {
				function(): string
					return bot().name
				end,
				id = props.id .. "-name",
				role = "heading",
				literal = true,
				truncate = true,
				text_size = "$font.size.md",
				weight = "$font.weight.semibold",
				color = "$text.primary",
			},
			ui.row {
				gap = ui.raw(6, "the mockup's page head"),
				items = "center",
				min_w = 0,
				ui.presence(function(): string
					local harness = bot().harness or ""
					return if store.agent_of(harness) then harness else ""
				end, function(harness: string): Node
					local a = store.agent_of(harness)
					if not a then
						return ui.div {}
					end
					return AgentMark.Mark { label = a.label, mark = a.mark, icon = a.icon, seed = harness, size = 12, bare = true }
				end),
				ui.text {
					function(): string
						return store.identity(bot())
					end,
					id = props.id .. "-identity",
					literal = true,
					truncate = true,
					text_size = "$font.size.sm",
					color = "$text.secondary",
				},
			},
		},
	}
end

local function label(words: any): Node
	return ui.text { words, text_size = "$font.size.sm", weight = "$font.weight.medium", color = "$text.secondary" }
end

local function field(words: any, control: Node): Node
	return ui.column { w_full = true, gap = ui.raw(6, "the mockup's field"), label(words), control }
end

local function trimmed(s: string): string
	return string.match(s, "^%s*(.-)%s*$") or ""
end

local function AvatarDialog(props: { open: State<boolean>, look: () -> avatar.Look, set: (avatar.Look) -> () }): Node
	local said = ui.use_state(nil :: string?)
	local function pick(change: { [string]: any })
		local l = table.clone(props.look()) :: any
		for k, v in change do
			l[k] = v
		end
		if change.frame or change.color then
			l.image = nil
		end
		props.set(l)
	end
	local function upload()
		ui.open_files({
			title = locale.s("bots.avatar.upload"),
			filters = { { locale.s("bots.avatar.images"), { "png", "jpg", "jpeg", "gif", "webp" } } },
		}):after(function(files: { any })
			local f = files and files[1]
			if not f then
				return
			end
			said:set(nil)
			store.image(f.path):after(function(url: any)
				if type(url) == "string" then
					pick { image = url }
				end
			end, function(err: any)
				local why = if type(err) == "table" or type(err) == "userdata" then tostring(err.message) else tostring(err)
				said:set(if string.find(why, "too_large", 1, true) then "bots.avatar.too_large" else "bots.avatar.invalid")
			end)
		end)
	end
	local shapes: { [any]: any } = { id = "bot-avatar-shapes", role = "radiogroup", label = ui.t("bots.avatar.shape"), w_full = true, justify = "between" }
	for _, s in avatar.SHAPES do
		local function on(): boolean
			local l = props.look()
			return not l.image and (l.frame or "round") == s
		end
		table.insert(shapes, ui.button {
			id = `bot-avatar-shape-{s}`,
			role = "radio",
			checked = on,
			label = s,
			w = 36,
			h = 36,
			p = 0,
			items = "center",
			justify = "center",
			rounded = "$radius.lg",
			cursor = "pointer",
			bg = function(): string
				return if on() then "$hover" else "#00000000"
			end,
			hover = { bg = "$hover" },
			on_click = function()
				pick { frame = s }
			end,
			avatar.Avatar {
				size = 28,
				look = function(): avatar.Look
					return { frame = s, color = props.look().color }
				end,
			},
		})
	end
	local colors: { [any]: any } = { id = "bot-avatar-colors", role = "radiogroup", label = ui.t("bots.avatar.color"), gap = "$space.2", items = "center" }
	for _, c in avatar.COLORS do
		local function on(): boolean
			return (props.look().color or "violet") == c
		end
		table.insert(colors, ui.button {
			id = `bot-avatar-color-{c}`,
			role = "radio",
			checked = on,
			label = c,
			w = 26,
			h = 26,
			p = 0,
			items = "center",
			justify = "center",
			rounded = "$radius.full",
			cursor = "pointer",
			bg = "#00000000",
			hover = { bg = "#00000000" },
			border = 2,
			border_color = function(): string
				return if on() then "$text.primary" else "#00000000"
			end,
			on_click = function()
				pick { color = c }
			end,
			ui.div { w = 18, h = 18, rounded = "$radius.full", bg = ui.raw(avatar.hex(c), "a Bot colour") },
		})
	end
	return ds.Dialog {
		open = props.open,
		title = ui.t("bots.avatar.title") :: any,
		size = "sm",
		cancel = false,
		confirm = { label = ui.t("bots.avatar.done") :: any },
		ui.column {
			w_full = true,
			gap = "$space.4",
			items = "center",
			avatar.Avatar { id = "bot-avatar-preview", size = 64, look = props.look },
			ui.row(shapes),
			ui.row(colors),
			ui.row {
				gap = "$space.2",
				ds.Button {
					ui.t("bots.avatar.shuffle"),
					id = "bot-avatar-shuffle",
					tone = "secondary",
					size = "sm",
					on_click = function()
						pick(avatar.random() :: any)
					end,
				},
				ds.Button {
					ui.t("bots.avatar.upload"),
					id = "bot-avatar-upload",
					tone = "secondary",
					size = "sm",
					on_click = upload,
				},
			},
			ui.show(function(): boolean
				return said:get() ~= nil
			end, ui.text {
				function(): string
					return locale.s(said:get() or "bots.avatar.invalid")
				end,
				id = "bot-avatar-said",
				role = "alert",
				text_size = "$font.size.xs",
				color = "$danger",
			}),
		},
	}
end

local function Switch(id: string, icon: string, words: any, on: State<boolean>, flip: (boolean) -> ()): Node
	return ui.row {
		id = id,
		grow = 1,
		basis = 0,
		min_w = 0,
		h = ui.raw(38, "the mockup's switch box"),
		px = ui.raw(11, "the mockup's switch box"),
		gap = "$space.2",
		items = "center",
		rounded = "$zeron.corner.9",
		border = 1,
		border_color = "$border.subtle",
		bg = "$zeron.secondary.bg",
		color = "$text.secondary",
		ds.Icon { name = icon :: any, size = 15 },
		ui.text { words, grow = 1, min_w = 0, text_size = "$font.size.md", color = "$text.primary" },
		ds.Switch { value = on, label = words, on_change = flip },
	}
end

M.Editor = ui.component(function(props: { bot: () -> store.Bot }): Node
	local bot = props.bot
	local first = bot()
	local id = first.id
	local name = ui.use_state(first.name)
	local instructions = ui.use_state(first.instructions or "")
	local harness = ui.use_state(first.harness or "")
	local model = ui.use_state(first.model or "")
	local effort = ui.use_state(first.reasoning or "")
	local access = ui.use_state(store.access_of(first))
	local project = ui.use_state(first.project or "")
	local schedules = ui.use_state(first.schedules == true)
	local memory = ui.use_state(first.memory == true)
	local face = ui.use_state(first.avatar :: avatar.Look)
	local avatar_open = ui.use_state(false)
	local delete_open = ui.use_state(false)
	local saving = ui.use_state(false)
	local failed = ui.use_state(nil :: string?)

	local pending: { [string]: any } = {}
	local busy, left = false, false
	local timer = 0
	local flush: () -> ()
	flush = function()
		if busy or next(pending) == nil then
			saving:set(busy)
			return
		end
		local patch = pending
		pending = {}
		busy = true
		ui.batch(function()
			saving:set(true)
			failed:set(nil)
		end)
		local p = store.update(id, patch)
		local function done()
			busy = false
			flush()
		end
		if p then
			p:after(done, function(err: any)
				local newer = next(pending) ~= nil
				for k, v in patch do
					if pending[k] == nil then
						pending[k] = v
					end
				end
				busy = false
				if newer then
					flush()
					return
				end
				ui.batch(function()
					saving:set(false)
					failed:set(sessions.work_words(err))
				end)
				if left then
					ds.toast.show { title = locale.s("bots.editor.save_failed", { reason = sessions.work_words(err) }), tone = "danger" }
				end
			end)
		else
			done()
		end
	end
	local function queue(patch: { [string]: any }, wait: boolean?)
		for k, v in patch do
			pending[k] = v
		end
		saving:set(true)
		timer += 1
		if not wait then
			flush()
			return
		end
		local mine = timer
		ui.after(SAVE_MS, function()
			if timer == mine then
				flush()
			end
		end)
	end
	local function picks(): { [string]: any }
		local h, m = harness:peek(), model:peek()
		return {
			harness = if h ~= "" then h else nil,
			model = if h ~= "" and m ~= "" then `{h}/{m}` else nil,
			effort = if effort:peek() ~= "" then effort:peek() else nil,
			access = access:peek(),
		}
	end
	local seen_name, seen_words = name:peek(), instructions:peek()
	ui.effect(function()
		local n, w = name:get(), instructions:get()
		local patch: { [string]: any } = {}
		if n ~= seen_name then
			seen_name = n
			local t = trimmed(n)
			if t ~= "" then
				patch.name = string.sub(t, 1, M.NAME_MAX)
			end
		end
		if w ~= seen_words then
			seen_words = w
			patch.instructions = string.sub(w, 1, M.INSTRUCTIONS_MAX)
		end
		if next(patch) ~= nil then
			queue(patch, true)
		end
	end)
	ui.on_cleanup(function()
		timer += 1
		left = true
		flush()
	end)

	local function catalog_models(): { any }
		return store.models_of(harness:get())
	end
	local function chosen_model(): any?
		for _, m in catalog_models() do
			if m.value == `{harness:get()}/{model:get()}` then
				return m
			end
		end
		return nil
	end
	local agent_select = ds.Select {
		value = harness,
		name = ui.t("bots.editor.agent"),
		w_full = true,
		options = function(): { any }
			local out = {}
			for _, a in require("@app/screens/chat/store").catalog:get().harnesses do
				table.insert(out, { value = a.id, label = a.label, mark = a.mark })
			end
			return out
		end,
		on_change = function(_h: string)
			ui.batch(function()
				model:set("")
				effort:set("")
			end)
			queue { picks = picks() }
		end,
	}
	local model_select = ds.Select {
		value = model,
		name = ui.t("bots.editor.model"),
		placeholder = ui.t("bots.editor.default"),
		w_full = true,
		options = function(): { any }
			local out = {}
			for _, m in catalog_models() do
				table.insert(out, { value = string.match(m.value, "^[^/]+/(.+)$") or m.value, label = m.label })
			end
			return out
		end,
		on_change = function()
			queue { picks = picks() }
		end,
	}
	local effort_select = ds.Select {
		value = effort,
		name = ui.t("bots.editor.effort"),
		placeholder = ui.t("bots.editor.default"),
		w_full = true,
		options = function(): { any }
			local out = {}
			local m = chosen_model()
			for _, l in (if m then m.efforts else nil) or {} do
				table.insert(out, { value = l.value, label = l.label })
			end
			return out
		end,
		on_change = function()
			queue { picks = picks() }
		end,
	}
	local access_select = ds.Select {
		value = access,
		name = ui.t("bots.editor.access"),
		w_full = true,
		options = function(): { any }
			local out = {}
			for _, m in look.modes(store.agent_of(harness:get())) do
				table.insert(out, { value = m, label = look.access_word(m) or m })
			end
			return out
		end,
		on_change = function()
			queue { picks = picks() }
		end,
	}
	local folder_select = ds.Select {
		value = project,
		name = ui.t("bots.editor.folder"),
		w_full = true,
		options = function(): { any }
			local out = { { value = "", label = locale.s("bots.editor.no_folder"), icon = "folder" } }
			for _, p in sessions.now:get().projects do
				table.insert(out, { value = p.id, label = p.name, icon = "folder" })
			end
			return out
		end,
		on_change = function(v: string)
			queue { project = v }
		end,
	}
	local function can_publish(): boolean
		return trimmed(name:get()) ~= "" and harness:get() ~= ""
	end
	local function publish()
		if not can_publish() then
			return
		end
		timer += 1
		queue { draft = false }
		store.go(bot())
	end
	local function three(a: Node, b: Node, c: Node?): Node
		return ui.row {
			w_full = true,
			gap = ui.raw(12, "the mockup's grid"),
			ui.column { grow = 1, basis = 0, min_w = 0, a },
			ui.column { grow = if c then 1 else 2, basis = 0, min_w = 0, b },
			if c then ui.column { grow = 1, basis = 0, min_w = 0, c } else nil,
		}
	end
	return ui.column {
		id = "bot-editor",
		w_full = true,
		h_full = true,
		M.Head {
			left = ui.text { ui.t("bots.editor.title"), role = "heading", text_size = "$font.size.md", weight = "$font.weight.semibold", color = "$text.primary" },
			right = ui.row {
				id = "bot-editor-saved",
				gap = ui.raw(6, "the mockup's saved mark"),
				pr = ui.raw(6, "the mockup's saved mark"),
				items = "center",
				min_w = 0,
				color = function(): string
					return if saving:get() then "$text.tertiary" elseif failed:get() then "$danger" else "$success"
				end,
				ds.Icon {
					name = (function(): string
						return if failed:get() then "danger-triangle" else "check-circle"
					end) :: any,
					size = 14,
				},
				ui.text {
					function(): string
						local why = failed:get()
						if why and not saving:get() then
							return locale.s("bots.editor.save_failed", { reason = why })
						end
						return locale.s(if saving:get() then "bots.editor.saving" else "bots.editor.saved")
					end,
					literal = true,
					truncate = true,
					min_w = 0,
					text_size = "$font.size.sm",
					color = "$text.secondary",
				},
			},
		},
		ui.scroll {
			w_full = true,
			grow = 1,
			min_h = 0,
			ui.column {
				w_full = true,
				items = "center",
				px = Dock.SIDES,
				ui.column {
					w_full = true,
					max_w = function(): number
						return prefs.conversation_width:get()
					end,
					pt = ui.raw(18, "the mockup's column"),
					pb = "$space.8",
					gap = "$space.4",
					ui.row {
						w_full = true,
						gap = ui.raw(14, "the mockup's name row"),
						items = "end",
						ui.button {
							id = "bot-editor-avatar",
							label = ui.t("bots.avatar.title"),
							relative = true,
							p = 0,
							mb = ui.raw(-2, "the mockup's name row"),
							bg = "#00000000",
							hover = { bg = "#00000000" },
							cursor = "pointer",
							on_click = ui.toggle(avatar_open),
							avatar.Avatar {
								size = 44,
								look = function(): avatar.Look
									return face:get()
								end,
							},
							ui.div {
								absolute = true,
								right = -5,
								bottom = -5,
								w = 18,
								h = 18,
								rounded = "$radius.full",
								items = "center",
								justify = "center",
								bg = "$zeron.faint",
								color = "$text.primary",
								ds.Icon { name = "pen", size = 10 },
							},
						},
						ui.column {
							grow = 1,
							min_w = 0,
							field(ui.t("bots.editor.name"), ds.TextField { value = name, name = ui.t("bots.editor.name"), w_full = true, select_on_focus = true }),
						},
					},
					ui.column {
						w_full = true,
						gap = ui.raw(6, "the mockup's field"),
						ui.row {
							w_full = true,
							label(ui.t("bots.instructions")),
							ui.div { grow = 1 },
							ui.text {
								function(): string
									return locale.s("bots.editor.count", { n = utf8.len(instructions:get()) or #instructions:get(), max = M.INSTRUCTIONS_MAX })
								end,
								id = "bot-editor-count",
								text_size = "$font.size.sm",
								color = function(): string
									return if #instructions:get() > M.INSTRUCTIONS_MAX then "$danger" else "$text.tertiary"
								end,
							},
						},
						ds.TextArea { value = instructions, name = ui.t("bots.instructions"), rows = 4, max_rows = 8, w_full = true },
						ui.text { ui.t("bots.editor.instructions_hint"), text_size = "$font.size.sm", color = "$text.tertiary" },
					},
					three(field(ui.t("bots.editor.agent"), agent_select), field(ui.t("bots.editor.model"), model_select), field(ui.t("bots.editor.effort"), effort_select)),
					three(field(ui.t("bots.editor.access"), access_select), field(ui.t("bots.editor.folder"), folder_select)),
					ui.row {
						w_full = true,
						gap = ui.raw(12, "the mockup's grid"),
						Switch("bot-editor-schedules", "clock-circle", ui.t("bots.schedules"), schedules, function(on: boolean)
							queue { schedules = on }
						end),
						Switch("bot-editor-memory", "document", ui.t("bots.memory"), memory, function(on: boolean)
							queue { memory = on }
						end),
					},
					ui.row {
						w_full = true,
						gap = "$space.2",
						items = "center",
						mt = "$space.1",
						ui.show(function(): boolean
							return bot().draft == true
						end, ds.Button {
							ui.t("bots.editor.publish"),
							id = "bot-editor-publish",
							tone = "primary",
							disabled = function(): boolean
								return not can_publish()
							end,
							on_click = publish,
						}),
						ds.Button {
							function(): string
								return locale.s(if bot().draft then "bots.editor.delete_draft" else "bots.editor.delete")
							end,
							id = "bot-editor-delete",
							tone = "ghost",
							color = "$danger",
							on_click = ui.toggle(delete_open),
						},
					},
				},
			},
		},
		AvatarDialog {
			open = avatar_open,
			look = function(): avatar.Look
				return face:get()
			end,
			set = function(l: avatar.Look)
				face:set(l)
				queue { avatar = l }
			end,
		},
		ds.Dialog {
			open = delete_open,
			tone = "danger",
			title = function(): string
				return locale.s(if bot().draft then "bots.editor.delete_draft_title" else "bots.editor.delete_title", { name = bot().name })
			end,
			body = ui.t("bots.editor.delete_body") :: any,
			confirm = {
				label = ui.t("bots.editor.delete") :: any,
				on_click = function()
					timer += 1
					pending = {}
					store.delete(id)
				end,
			},
		},
	}
end)

return M
