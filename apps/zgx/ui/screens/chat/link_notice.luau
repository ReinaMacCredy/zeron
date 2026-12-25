-- What the composer says of the chat's connection, as Zeron's does (crates/ui composer.rs `link_notice`): this device's own link first (offline, reconnecting), th

local M = {}

local function say(key: string, english: string, args: { [string]: any }?): string
	if (ui :: any) == nil then
		return english
	end
	return ui.t(`chat.link_notice.{key}`, args):get()
end

export type Link = {
	connection: string?,
	host_unreachable: boolean?,
	host: string?,
	intent: boolean?,
	cloud: { line: Notice? }?,
}

export type Notice = { text: string, tone: string?, spinner: boolean?, action: string?, alert: boolean? }

function M.host_of(now: any, s: any): (boolean, string?)
	if s and s.device and s.device ~= now.here then
		for _, d in now.devices or {} do
			if d.id == s.device then
				return d.online == false, d.name
			end
		end
	end
	return false, nil
end

function M.working_says(sending: boolean, now: any, s: any): string?
	if not sending then
		return if s and s.ask then "waiting" elseif s and s.consulting then "consulting" else nil
	end
	local unreachable = M.host_of(now, s)
	if unreachable or now.connection == "offline" or now.connection == "reconnecting" then
		return "queued"
	end
	if s and s.device ~= now.here and table.find(now.stalled or {}, s.id) then
		return "queued"
	end
	return if s then s.machine else nil
end

function M.of(link: Link): Notice?
	local intent = link.intent == true
	local c = link.connection
	if c == "offline" then
		return {
			text = if intent
				then say("offline_intent", "Offline — messages will send when you're back online.")
				else say("offline", "Offline"),
			tone = "warning",
		}
	end
	if c == "reconnecting" then
		return {
			text = if intent
				then say("reconnecting_intent", "Reconnecting — messages will send once the connection recovers.")
				else say("reconnecting", "Reconnecting…"),
			spinner = true,
		}
	end
	if link.cloud then
		local line = link.cloud.line
		if not line then
			return nil
		end
		local said: any = table.clone(line)
		said.alert = true
		return said
	end
	if link.host_unreachable and intent then
		local host = link.host or say("the_host", "the host")
		return { text = say("unreachable", `Can't reach {host} — messages will send when it's reachable.`, { host = host }) }
	end
	return nil
end

return M
