--!strict

local zeron = require("./zeron")("github")
local Badge = require("./badge")
local CardRow = require("./card_row")
local pulls = require("./pulls")(zeron)
local watch = require("./watch")(zeron, pulls)
local Viewer = require("./viewer")(zeron, pulls)
local Board = require("./board")(zeron, pulls, Viewer)
require("./notices")(zeron, watch)

zeron.place {
	at = ".session-badges",
	after = function(): Node
		local id = zeron.need("session").id
		local show_pr = zeron.live("sidebar_show_pr")
		local pr = watch.pr(id)
		local panel = zeron.context("panel")
		return ui.show(function(): boolean
			return show_pr() ~= false and pr() ~= nil
		end, Badge {
			words = zeron,
			pr = pr,
			on_open = function()
				local now = pr()
				if now and panel then
					zeron.open({ session = id })
					panel.open_tab {
						kind = "github-pr",
						title = if now.title and now.title ~= "" then now.title else `#{now.number}`,
						icon = "pull-request",
						data = { url = now.url, number = now.number, session = id },
					}
				end
			end,
		})
	end,
}

zeron.place {
	at = ".composer-footer-status",
	after = function(): Node
		local session = zeron.context("session")
		local id = if type(session) == "table" then session.id else session
		if not id then
			return ui.div {}
		end
		local pr = watch.pr(id)
		local panel = zeron.context("panel")
		return ui.show(function(): boolean
			return pr() ~= nil
		end, Badge {
			words = zeron,
			pr = pr,
			footer = true,
			on_open = function()
				local now = pr()
				if now and panel then
					panel.open_tab {
						kind = "github-pr",
						title = if now.title and now.title ~= "" then now.title else `#{now.number}`,
						icon = "pull-request",
						data = { url = now.url, number = now.number, session = id },
					}
				end
			end,
		})
	end,
}

-- The same pull request in the session's hover card, a row under its
-- branch (Zeron's card), where the badge's state and title are said: the
-- badge has no tooltip of its own.
zeron.place {
	at = ".session-card-end",
	after = function(): Node
		local pr = watch.pr(zeron.need("session").id)
		return ui.show(function(): boolean
			return pr() ~= nil
		end, CardRow(pr))
	end,
}

local GitSlot = require("./git_slot")(zeron, watch)
zeron.place {
	at = "slot:git.branch",
	after = GitSlot.build,
}

local commits = require("./git_history")(zeron, pulls)

local GitPage = require("./git_page")(zeron, pulls, Viewer, commits)
zeron.place {
	at = "slot:git.page.pulls",
	fill = true,
	after = GitPage.section,
}
zeron.place {
	at = "slot:git.page.pull",
	fill = true,
	after = GitPage.pull,
}

zeron.place {
	at = "slot:zeron.panel.details",
	after = require("./panel_row")(zeron, watch),
}

zeron.tab("github-pr", function(tab: any): Node
	return Viewer { tab = tab }
end)

zeron.page {
	id = "pulls",
	title = zeron.t("page.pulls"),
	icon = "pull-request",
	build = function(page: any): Node
		return Board { page = page, panel = zeron.context("panel") }
	end,
}
