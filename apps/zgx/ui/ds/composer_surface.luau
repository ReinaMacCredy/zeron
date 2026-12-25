local M = {
	element = nil :: any,
	moved = ui.state("composer_surface_moved", 0),
	-- (A new chat's pill: how far it's raised for the Home widgets, 0 to 1, and its foot in window points.)
	lift = ui.state("composer_surface_lift", 0),
	foot = ui.state("composer_surface_foot", 0),
	-- (What it says under its chips, a new chat's where note: its height, which the Home panel keeps clear of.)
	under = ui.state("composer_surface_under", 0),
	-- (Arriving on a new chat or on a session, how much of that page's own shows yet, 0 to 1.)
	hero = ui.state("composer_surface_hero", 1),
	thread = ui.state("composer_surface_thread", 1),
	-- (A send's page takes two long frames to come in; started under them, the composer's spring makes its second step three frames' worth.)
	TAKEOFF = 34,
	secrets = 0,
	-- (Whether nothing is written or attached there.)
	empty = nil :: (() -> boolean)?,
}

-- For a card that takes a password, as it is built: while it shows, a key no field holds may be part of one, so the composer takes none.
function M.keep_keys()
	M.secrets += 1
	ui.on_cleanup(function()
		M.secrets -= 1
	end)
end

return M
