export type Name =
	"plus"
	| "arrow-right"
	| "arrow-up-right"
	| "check"
	| "clipboard"
	| "close"
	| "close-thin"
	| "copy"
	| "more-horizontal"
	| "pen"
	| "refresh"
	| "settings-minimalistic"
	| "settings"
	| "trash-bin-minimalistic"
	| "folder"
	| "alt-arrow-down"
	| "alt-arrow-left"
	| "alt-arrow-right"
	| "alt-arrow-right-bold"
	| "arrow-up"
	| "microphone"
	| "git-branch"
	| "worktree"
	| "shield-check"
	| "pen-new-square"
	| "lock-keyhole-unlocked"
	| "map-arrow-right"
	| "access-supervised"
	| "access-edits"
	| "access-full"
	| "monitor"
	| "screen-capture"
	| "cloud"
	| "wifi-off"
	| "fast-tier"
	| "fast-tier-bold"
	| "star"
	| "star-bold"
	| "status-working"
	| "status-input"
	| "status-approval"
	| "status-failed"
	| "status-done"
	| "status-woke"
	| "archive-minimalistic"
	| "archive-up-minimalistic"
	| "pin"
	| "unpin"
	| "bell"
	| "clock-circle"
	| "pull-request"
	| "pull-request-draft"
	| "search"
	| "arrow-left"
	| "chevron-left"
	| "chevron-right"
	| "arrow-right"
	| "laptop"
	| "list"
	| "bot"
	| "remote-server"
	| "project-default"
	| "calendar"
	| "keyboard"
	| "palette"
	| "palette-search"
	| "split-columns"
	| "volume-loud"
	| "moon"
	| "sun"
	| "speedometer"
	| "terminal"
	| "document"
	| "file-diff"
	| "document-add"
	| "global"
	| "checklist"
	| "tasks"
	| "chat-round-line"
	| "quote"
	| "side-chat"
	| "folder-with-files"
	| "widget"
	| "emoji-funny-circle"
	| "hand-shake"
	| "leaf"
	| "donut-bitten"
	| "bus"
	| "football"
	| "lightbulb-minimalistic"
	| "heart-angle"
	| "flag"
	| "target"
	| "upload-minimalistic"
	| "arrow-down"
	| "download"
	| "alt-arrow-up"
	| "stop"
	| "action-play"
	| "action-test"
	| "action-lint"
	| "action-configure"
	| "action-build"
	| "action-debug"
	| "eye"
	| "eye-closed"
	| "collapse-arrows"
	| "expand-arrows"
	| "sort-vertical"
	| "minus"
	| "wrap-text"
	| "danger-triangle"
	| "grip"
	| "grip-horizontal"
	| "file-code"
	| "info-circle"
	| "info-square"
	| "git-merge"
	| "git-commit"
	| "pull-request-closed"
	| "close-circle"
	| "check-circle"
	| "tag"
	| "inbox"
	| "chat-add"
	| "user-rounded"
	| "users-group-rounded"
	| "tuning"
	| "plug-circle"
	| "wallet"
	| "smartphone"
	| "gallery"
	| "rotate"
	| "lucide-box"
	| "lucide-maximize-2"
	| "duo-closed"
	| "duo-book"
	| "duo-open"
	| "duo-laptop"
	| "duo-tent"
	-- The composer's cargo and trays: an element picked on a page (an
	-- annotation), a skill, a command, a queued row's grip, a file attached,
	-- and trying again.
	| "cursor"
	| "computer-cursor"
	| "magic-stick"
	| "command"
	| "drag-handle"
	| "paperclip"
	| "restart"
	| "scissors"
	| "lucide-circle-help"
	| "lucide-list-filter"
	| "lucide-list-tree"
	| "lucide-folder-plus"
	| "lucide-corner-down-right"
	| "lucide-square-pen"
	| "lucide-circle-dashed"
	| "lucide-circle-x"
	| "lucide-git-commit-horizontal"
	| "lucide-git-pull-request"
	| "lucide-undo-2"
	| "lucide-message-circle-question"
	| "lucide-circle-alert"
	| "lucide-circle-check"
	| "lucide-check"
	| "lucide-download"
	| "lucide-download-arrow"
	| "lucide-download-tray"
	| "lucide-rotate-cw"
	| "lucide-x"
	| "lucide-archive"
	| "lucide-monitor"
	| "lucide-shield"
	| "lucide-bot"
	| "lucide-chevron-down"
	| "usage-chart"
	| "home"
	| "hard-drive"
	| "return"
	| "lucide-clock"
	| "lucide-eye"
	| "lucide-eye-off"
	| "branch-chat"
	| "zeron-logo"

export type Props = {
	name: Name | () -> Name,
	size: number?,
	glyph_stroke: boolean?,
	absolute: boolean?,
	left: number?,
	top: number?,
	color: any?,
	on_visible: ((visible: boolean, el: Element) -> ())?,
}

local SAME: { [string]: string } = { magnifer = "search" }
local SVGS: { [string]: string } = require("@ds/icon_svgs")
local function file(name: string): string
	local key = SAME[name] or name
	local code = SVGS[key]
	return if code then `code:{code}` else `assets/icons/ui/{key}.svg`
end

local function in_glyph_stroke(src: string, size: number): string
	local points = (ui.theme.get("zeron.glyph.stroke") :: number?) or 1.1667
	return (string.gsub(src, 'stroke%-width="[%d%.]+"', `stroke-width="{points * 24 / size}"`))
end

return function(props: Props): Node
	local size = props.size or 16
	local name = props.name
	local themed = props.glyph_stroke == true
	return ui.svg {
		src = if type(name) == "function" or themed
			then function()
				local src = file(if type(name) == "function" then name() else name)
				return if themed then in_glyph_stroke(src, size) else src
			end
			else file(name),
		w = size,
		h = size,
		shrink = 0,
		aria_hidden = true,
		color = props.color,
		tint = "currentColor",
		absolute = props.absolute,
		left = props.left,
		top = props.top,
		color = props.color,
		on_visible = props.on_visible,
	}
end
