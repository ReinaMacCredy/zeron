local asked, switching = pcall(ui.call_sync, "window.switching", nil)
if asked and switching == true then
	return ui.column {}
end

ui.theme.strict("warn")
local ds = require("@ds")
ds.setup()
require("@app/screens/language")

if ui.shared("window", "onboarding"):peek() == "main" then
	require("@app/screens/plugins")
	require("@app/screens/panel/browser_control")
	require("@ds/control_card").use_stage(require("@app/screens/panel/stage"))
	local shell = require("@app/screens/shell")
	return ui.div { w_full = true, h_full = true, relative = true, shell(), require("@app/screens/panel/stage").Root() }
end

local onboarding = require("@app/screens/onboarding")
local state = require("@app/screens/onboarding/state")
local actions = require("@app/screens/onboarding/actions")

actions.appearance(state.appearance:peek())

return onboarding()
