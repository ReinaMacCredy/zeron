local reachable = require("./settings_panel").reachable

local PAGE = "#settings-page"
local DETAILS = `{PAGE} >> role:button "What Zeron sends on its own"`
local USAGE = `{PAGE} >> role:switch "Check agent usage automatically"`

local function shows(app: any, scope: string, text: string): boolean
	return app:tree(scope):find(text, 1, true) ~= nil
end

local function asked(app: any, entry: string): boolean
	for _, c in (app:state("settings_stub_calls") :: any) or {} do
		if c == entry then
			return true
		end
	end
	return false
end

local function open(): any
	local app = reachable(mount("shell_fixture.luau"))
	app:resize(1200, 900)
	app:frames(30)
	app:command("settings_stub.sign_in")
	app:command("shell.settings")
	app:frames(20)
	return app
end

test("what Zeron sends is all on, each switch behind the details row", function()
	local app = open()
	expect(asked(app, "settings.engine:GetPrivacySettings")).to_be(true)
	expect(shows(app, PAGE, "5 of 5 on")).to_be(true)
	expect(shows(app, PAGE, "Check agent usage automatically")).to_be(false)
	app:click(DETAILS)
	app:frames(10)
	for _, label in {
		"Check agent usage automatically",
		"Check for agent and plugin updates",
		"Download model lists and prices",
		"Let agents send their own telemetry",
		"Send crash and error reports",
	} do
		expect(app:tree(`{PAGE} >> role:switch "{label}"`)).never.to_contain("unchecked")
	end
	app:click(USAGE)
	app:frames(10)
	expect(asked(app, "settings.engine:SetPrivacySettings")).to_be(true)
	expect(app:tree(USAGE)).to_contain("unchecked")
	expect(shows(app, PAGE, "4 of 5 on")).to_be(true)
end)
