local status = require("@self/status")
local locale = require("@self/locale")

-- The line a visual shows while it is made and has nothing to draw yet.
return function(title: string?): Node
	return status.looping({
		class = "visual-pending",
		w_full = true,
		ui.text {
			if title and title ~= ""
				then locale.s("ds.visual.building", { title = title })
				else locale.s("ds.visual.building_untitled"),
			literal = true,
			text_size = "$zeron.visual.text.sm.size",
			line_height = "$zeron.visual.text.sm.line",
			color = "$text.tertiary",
		},
	}, function(el)
		return anime.animate(el, { opacity = { 1, 0.45 }, duration = 600, ease = "inOutSine", loop = true, alternate = true })
	end, 1200)
end
