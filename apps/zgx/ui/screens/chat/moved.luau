local sessions = require("@account/sessions")
local route = require("@app/screens/shell/route")

local M = {}

function M.of(s: any): any
	return if s then s.move else nil
end

function M.closed(s: any): boolean
	local m = M.of(s)
	return m ~= nil and m.closed == true
end

function M.note(s: any): string?
	local m = M.of(s)
	if not (m and m.closed) then
		return nil
	end
	return ui.t(if m.state == "moved" then "chat.move.note_moved" else "chat.move.note_moving", { device = m.device }):get()
end

function M.notice(s: any, now: any): any
	local m = M.of(s)
	if not m then
		return nil
	end
	local to = { device = m.device }
	if m.state == "pending" then
		return { text = ui.t("chat.move.pending", to):get(), action = ui.t("chat.move.keep_here"):get(), move = true }
	elseif m.state == "moving" then
		return { text = ui.t("chat.move.moving", to):get(), spinner = true, move = true }
	elseif m.state == "moved" then
		return {
			text = ui.t("chat.move.moved", to):get(),
			action = if sessions.find(now, m.chat) then ui.t("chat.move.open", to):get() else nil,
			move = true,
		}
	end
	return {
		tone = "danger",
		text = if m.error then ui.t("chat.move.failed_why", { device = m.device, error = m.error }):get() else ui.t("chat.move.failed", to):get(),
		dismissable = true,
		move = true,
	}
end

function M.act(s: any, failed: (why: string?) -> ())
	local m = M.of(s)
	if not m then
		return
	end
	if m.state == "moved" then
		route.open_session(m.chat)
	elseif m.state == "pending" or m.state == "failed" then
		sessions.cancel_move(s.id):after(function() end, function(err: any)
			failed(if type(err) == "string" and err ~= "" then err else nil)
		end)
	end
end

return M
