use std::collections::BTreeSet;

use serde::{Deserialize, Serialize};

use crate::computer::ZERON_COMPUTER_TOOL_NAMES;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ToolGroup {
    Threads,
    Workspace,
    UiDriver,
    Delegation,
    Pages,
    Devices,
    Browser,
    Computer,
    Plugins,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ToolInfo {
    pub name: &'static str,
    pub summary: &'static str,
    pub needs: Option<&'static str>,
}

#[derive(Debug)]
pub struct ToolGroupInfo {
    pub group: ToolGroup,
    pub title: &'static str,
    pub summary: &'static str,
    tools: &'static [ToolInfo],
}

const fn tool(name: &'static str, summary: &'static str) -> ToolInfo {
    ToolInfo {
        name,
        summary,
        needs: None,
    }
}

const fn needs(name: &'static str, summary: &'static str, needs: &'static str) -> ToolInfo {
    ToolInfo {
        name,
        summary,
        needs: Some(needs),
    }
}

pub const TOOL_GROUPS: &[ToolGroupInfo] = &[
    ToolGroupInfo {
        group: ToolGroup::Threads,
        title: "Threads",
        summary: "Read, write and steer the chats in the sidebar.",
        tools: &[
            tool(
                "list_threads",
                "List the chats in the sidebar, every project included, with their live status.",
            ),
            tool("read_thread", "Read the tail of a thread's transcript."),
            needs(
                "thread_status",
                "Find one thread by its title, project, device or harness and say how it is doing.",
                "read_thread",
            ),
            needs(
                "search_threads",
                "Find threads, old and archived ones included, by words in their title or transcript.",
                "read_thread",
            ),
            tool(
                "create_thread",
                "Open a new peer thread and give it a first message.",
            ),
            tool(
                "send_message_to_thread",
                "Send a message to another thread on this device.",
            ),
            tool(
                "wait_threads",
                "Wait until listed threads stop working or an inbox message arrives.",
            ),
            tool(
                "watch_threads",
                "Be woken whenever listed threads block on a question or a tool approval.",
            ),
            tool("set_thread_title", "Rename a thread on this device."),
            tool(
                "set_thread_archived",
                "Archive or unarchive one or several threads.",
            ),
            tool(
                "set_thread_settled",
                "Settle or unsettle threads in the sidebar's Inbox.",
            ),
            tool(
                "set_thread_group",
                "Put threads in a sidebar group, or take them out.",
            ),
            tool(
                "interrupt_thread",
                "Stop another thread's running turn, as its stop button does.",
            ),
            tool(
                "respond_to_input",
                "Answer the question or permission request another thread is blocked on.",
            ),
            tool(
                "takeover",
                "Look after the person's threads as their chief of staff, or hand them back.",
            ),
        ],
    },
    ToolGroupInfo {
        group: ToolGroup::Workspace,
        title: "Questions, terminal, actions and tasks",
        summary: "Reach the person watching, the terminal panel, the project Actions menu, the Tasks list and Zeron's Docs.",
        tools: &[
            tool(
                "ask_user",
                "Ask the person watching this chat one to four questions and wait for answers.",
            ),
            tool(
                "request_secret",
                "Ask the person for a secret in a private card; the agent gets a private file, never the value.",
            ),
            tool(
                "terminal",
                "Use this chat's terminals in the terminal panel, live.",
            ),
            tool(
                "list_devices",
                "See the person's devices and what each has: toolchains, agents, projects.",
            ),
            tool(
                "run_on_device",
                "Run a command on another of the person's devices, in a kept copy of this chat's folder.",
            ),
            tool(
                "fetch_work",
                "Bring back, as a branch, the work of a chat this chat opened on another device.",
            ),
            tool(
                "project_actions",
                "Manage the saved commands in the project's Actions menu.",
            ),
            tool(
                "merge_queue",
                "Hand in a finished branch; one chat tests the waiting ones together and merges them.",
            ),
            tool(
                "tasks",
                "Write, update and assign tasks on the person's Tasks list.",
            ),
            tool(
                "context_settings",
                "Read this chat's context settings and set its auto-compact window.",
            ),
            tool(
                "compact",
                "Compact this chat's own context once its turn ends, then optionally continue.",
            ),
            tool(
                "move_thread",
                "Ask the person to continue this chat on another of their devices, with its branch and uncommitted changes.",
            ),
            tool(
                "docs",
                "Read Zeron's own Docs and release notes to answer how Zeron works.",
            ),
            tool(
                "list_mcp_servers",
                "List the person's MCP servers (Settings → MCP) and the services that can be added.",
            ),
            tool(
                "request_mcp_change",
                "Ask the person to add, remove, or turn on or off one of their MCP servers.",
            ),
        ],
    },
    ToolGroupInfo {
        group: ToolGroup::UiDriver,
        title: "App API",
        summary: "Private: read a running Zeron app's UI and drive a development build.",
        tools: &[
            tool("app_inspect", "Inspect a running Zeron app's UI."),
            needs(
                "app_drive",
                "Click, type and change a Zeron Dev build's UI, never the app serving the chat.",
                "app_inspect",
            ),
        ],
    },
    ToolGroupInfo {
        group: ToolGroup::Delegation,
        title: "Delegation",
        summary: "Run child agents on any installed harness and model.",
        tools: &[
            tool("list_projects", "List the projects on this device."),
            tool(
                "orchestrator_capabilities",
                "Harnesses, their models and availability, from the same catalog as the composer.",
            ),
            tool(
                "preview_launch",
                "Say where a new chat would run, and whether this chat's code would go with it, without starting it.",
            ),
            tool(
                "create_chat",
                "Delegate a task to a child agent of this chat, in the background.",
            ),
            needs(
                "create_chats",
                "Delegate several tasks at once.",
                "create_chat",
            ),
            tool(
                "plan",
                "Write this chat's plan of steps, mark each step and read the plan.",
            ),
            tool(
                "review_changes",
                "Have a fresh reviewer agent review this chat's changes, as the Review button does.",
            ),
            tool(
                "resolve_findings",
                "Report what this chat did about each finding of a review.",
            ),
            tool(
                "agent_profiles",
                "Create, change or remove the agent profiles in the model picker when asked.",
            ),
            needs(
                "task_status",
                "Read the tasks this chat delegated.",
                "create_chat",
            ),
            needs(
                "cancel_task",
                "Take back a task this chat delegated.",
                "create_chat",
            ),
            needs(
                "resume_task",
                "Resume a stopped task this chat delegated, in its own chat.",
                "create_chat",
            ),
            tool(
                "report_progress",
                "As a delegated child, leave the chat that delegated the task a note on how it is going.",
            ),
            tool(
                crate::tandem::HANDOFF_TOOL,
                "In Tandem mode, hand the planner's plan to the model that runs it.",
            ),
            tool(
                crate::tandem::RETURN_TOOL,
                "In Tandem mode, hand the work back to the planner when the plan does not hold.",
            ),
            tool(
                "bot_memory",
                "Read and write a Bot's memory notes, kept between its conversations.",
            ),
            tool(
                "bot_schedule",
                "Keep a Bot's schedules, each opening a new chat of the Bot when due.",
            ),
        ],
    },
    ToolGroupInfo {
        group: ToolGroup::Pages,
        title: "Pages and visuals",
        summary: "Show live HTML pages and native visuals (charts, tables, mockups) inline in the thread.",
        tools: &[
            needs(
                "html_preview",
                "Screenshot a page in Zeron's web engine to check it before showing it.",
                "html_render",
            ),
            tool(
                "html_render",
                "Show a finished HTML page inline in this thread, in place in the reply.",
            ),
            tool(
                "show_visual",
                "Show a native interactive visual (chart, table, 3D view) inline in this thread.",
            ),
            tool(
                "show_image",
                "Show an image file (screenshot, photo) inline in this thread.",
            ),
        ],
    },
    ToolGroupInfo {
        group: ToolGroup::Devices,
        title: "Device hub",
        summary: "iOS Simulators and Android Emulators in the Device panel.",
        tools: &[
            tool(
                "device_list",
                "List simulators and emulators and which are already open.",
            ),
            needs(
                "device_open",
                "Boot a device and show it in the user's Device panel.",
                "device_list",
            ),
            needs(
                "device_screenshot",
                "Capture the screen of an open device as a PNG.",
                "device_list",
            ),
            needs(
                "device_close",
                "Remove a device from this thread's Device panel.",
                "device_list",
            ),
        ],
    },
    ToolGroupInfo {
        group: ToolGroup::Browser,
        title: "Browser",
        summary: "Real web pages in the chat's own browser. A new site asks once.",
        tools: &[tool(BROWSER_TOOL, "")],
    },
    ToolGroupInfo {
        group: ToolGroup::Computer,
        title: "Computer",
        summary: "This Mac's apps, seen and controlled in the background.",
        tools: &[],
    },
    ToolGroupInfo {
        group: ToolGroup::Plugins,
        title: "Plugins, templates and themes",
        summary: "Make and install plugins, rewrite Zeron's interface with templates and change its colours. A plugin's own tools follow this switch.",
        tools: &[
            tool(
                "create_plugin",
                "Create a plugin on this device, signed as the person's, to edit live.",
            ),
            tool(
                "list_plugins",
                "List the plugins on this device with their status and who made them.",
            ),
            tool(
                "plugin_status",
                "See where a plugin's UI landed and why it may not show, with an optional picture.",
            ),
            tool(
                "install_plugin",
                "Install a signed plugin from a file or link; the person still allows it.",
            ),
            tool(
                "update_plugin",
                "Check for a newer version of an installed plugin; the person installs it.",
            ),
            tool(
                "describe_elements",
                "List the named elements of Zeron's window a plugin can place its nodes on.",
            ),
            tool(
                "list_templates",
                "List the templates on this device and which one is in use.",
            ),
            tool(
                "create_template",
                "Make a template: a whole copy of Zeron's interface to rewrite.",
            ),
            tool(
                "use_template",
                "Run Zeron's window with a template, as a preview until the person keeps it.",
            ),
            tool(
                "template_status",
                "See a template's errors, out-of-date files and what it inherits.",
            ),
            tool("delete_template", "Set a template aside."),
            tool(
                "describe_app",
                "Map what Zeron's interface is made of, to find your way in a template.",
            ),
            tool(
                "export_template",
                "Save a template as one signed file in Zeron's exports folder.",
            ),
            tool(
                "import_template",
                "Install a signed template from a file or link; someone else's waits for the person.",
            ),
            tool(
                "list_themes",
                "List every theme Zeron's window can wear and what it wears now.",
            ),
            tool("get_theme", "Read a theme's colours."),
            tool(
                "create_theme",
                "Make a theme from palettes or a VS Code colour theme.",
            ),
            tool("update_theme", "Change one of the person's own themes."),
            tool("delete_theme", "Delete one of the person's own themes."),
            tool("use_theme", "Wear a theme in Zeron's window, at once."),
        ],
    },
];

/// The groups Settings lists: the App API is private, for testing and running Zeron itself.
pub fn listed_tool_groups() -> impl Iterator<Item = &'static ToolGroupInfo> {
    TOOL_GROUPS
        .iter()
        .filter(|info| info.group != ToolGroup::UiDriver)
}

impl ToolGroupInfo {
    pub fn tools(&self) -> Vec<ToolInfo> {
        match self.group {
            ToolGroup::Computer => ZERON_COMPUTER_TOOL_NAMES
                .iter()
                .filter(|name| **name != BROWSER_TOOL)
                .map(|name| tool(name, ""))
                .collect(),
            _ => self.tools.to_vec(),
        }
    }
}

pub fn tool_group(group: ToolGroup) -> &'static ToolGroupInfo {
    TOOL_GROUPS
        .iter()
        .find(|info| info.group == group)
        .expect("every ToolGroup has an entry")
}

/// Computer and Devices keep their own switches (`computerControlEnabled`,
/// Device hub agent access) and reach `disabled` through `also_off`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct ToolSettings {
    #[serde(deserialize_with = "current_names")]
    pub disabled_tools: Vec<String>,
    pub disabled_groups: Vec<ToolGroup>,
    /// Lab: runs started after this is on get the full IPC token.
    pub agents_use_full_token: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct ToolSettingsState {
    pub settings: ToolSettings,
    pub disabled: Vec<String>,
}

impl ToolSettings {
    pub fn tool_on(&self, name: &str) -> bool {
        !self.disabled_tools.iter().any(|tool| tool == name)
    }

    pub fn group_on(&self, group: ToolGroup) -> bool {
        match group {
            ToolGroup::Browser => self.tool_on(BROWSER_TOOL),
            _ => !self.disabled_groups.contains(&group),
        }
    }

    pub fn set_tool(&mut self, name: &str, on: bool) {
        self.disabled_tools.retain(|tool| tool != name);
        if !on {
            self.disabled_tools.push(name.to_owned());
        }
    }

    pub fn set_group(&mut self, group: ToolGroup, on: bool) {
        // An older phone or Mac fails to read settings that name a group it does not know.
        if group == ToolGroup::Browser {
            return self.set_tool(BROWSER_TOOL, on);
        }
        self.disabled_groups.retain(|g| *g != group);
        if !on {
            self.disabled_groups.push(group);
        }
    }

    /// One tool on, its group's others as they were: a group that was off as a whole stays off but for it.
    pub fn turn_on(&mut self, name: &str) {
        if let Some(info) = TOOL_GROUPS
            .iter()
            .find(|info| info.tools().iter().any(|tool| tool.name == name))
            && !self.group_on(info.group)
        {
            self.set_group(info.group, true);
            for tool in info.tools() {
                self.set_tool(tool.name, false);
            }
        }
        self.set_tool(name, true);
    }

    pub fn disabled(&self, also_off: &[ToolGroup]) -> BTreeSet<&'static str> {
        let mut off = BTreeSet::new();
        let mut dependents = Vec::new();
        for info in TOOL_GROUPS {
            let group_off = !self.group_on(info.group) || also_off.contains(&info.group);
            for tool in info.tools() {
                if group_off || !self.tool_on(tool.name) {
                    off.insert(tool.name);
                } else if let Some(need) = tool.needs {
                    dependents.push((tool.name, need));
                }
            }
        }
        for (name, need) in dependents {
            if off.contains(need) {
                off.insert(name);
            }
        }
        off
    }

    pub fn state(&self, also_off: &[ToolGroup]) -> ToolSettingsState {
        ToolSettingsState {
            settings: self.clone(),
            disabled: self
                .disabled(also_off)
                .into_iter()
                .map(str::to_owned)
                .collect(),
        }
    }

    pub fn for_chat(&self, chat_disabled: &[String]) -> ToolSettings {
        let mut settings = self.clone();
        for name in chat_disabled
            .iter()
            .filter_map(|name| name.strip_prefix(ZERON_TOOL_PREFIX))
        {
            for label in action_labels(name).unwrap_or(&[]).iter().chain([&name]) {
                settings.set_tool(label, false);
            }
        }
        settings
    }

    pub fn chat_tool_off(&self, chat_disabled: &[String], tool: &str) -> bool {
        self.for_chat(chat_disabled).disabled(&[]).contains(tool)
    }
}

pub const ZERON_TOOL_PREFIX: &str = "mcp__zeron__";

/// The tool that drives this chat's browser tabs.
pub const BROWSER_TOOL: &str = "browser";

/// A tool's name today: settings, transcripts and running sessions keep the one they were written with.
pub fn renamed(name: &str) -> &str {
    match name {
        "delegate_task" => "create_chat",
        "task_cancel" => "cancel_task",
        "computer_zeron_browser" => BROWSER_TOOL,
        other => other,
    }
}

/// The tool a harness means when it names one of Zeron's: each spells the MCP server its own way.
pub fn own_tool(name: &str) -> Option<&str> {
    let name = name.trim();
    if matches!(name, "zeron_call" | "zeron_discover") {
        return None;
    }
    [ZERON_TOOL_PREFIX, "zeron__", "zeron.", "zeron/", "zeron_"]
        .iter()
        .find_map(|prefix| name.strip_prefix(prefix))
        .filter(|tool| !tool.is_empty())
}

pub(crate) fn current_names<'de, D: serde::Deserializer<'de>>(
    deserializer: D,
) -> Result<Vec<String>, D::Error> {
    let mut names = Vec::new();
    for name in Vec::<String>::deserialize(deserializer)? {
        let name = match name.strip_prefix(ZERON_TOOL_PREFIX) {
            Some(tool) => zeron_rule(renamed(tool)),
            None => renamed(&name).to_owned(),
        };
        if !names.contains(&name) {
            names.push(name);
        }
    }
    Ok(names)
}

/// Tools that fold several former tools into actions keep a switch per action, under the former names.
pub const ACTION_TOOLS: [(&str, &[&str]); 2] = [
    (
        "device",
        &[
            "device_list",
            "device_open",
            "device_screenshot",
            "device_close",
        ],
    ),
    (
        "set_thread",
        &[
            "set_thread_title",
            "set_thread_archived",
            "set_thread_settled",
            "set_thread_group",
        ],
    ),
];

pub fn action_labels(tool: &str) -> Option<&'static [&'static str]> {
    ACTION_TOOLS
        .iter()
        .find(|(name, _)| *name == tool)
        .map(|(_, labels)| *labels)
}

pub fn folding_tool(label: &str) -> Option<&'static str> {
    ACTION_TOOLS
        .iter()
        .find(|(_, labels)| labels.contains(&label))
        .map(|(name, _)| *name)
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ReceivedCount {
    pub tools: usize,
    pub live_tools: usize,
    pub actions: usize,
    pub live_actions: usize,
}

impl ReceivedCount {
    pub fn all_live(&self) -> bool {
        self.live_tools == self.tools && self.live_actions == self.actions
    }
}

impl ToolGroupInfo {
    pub fn received(&self, disabled: &BTreeSet<&str>) -> ReceivedCount {
        let tools = match self.group {
            ToolGroup::Computer if cfg!(target_os = "macos") => vec![tool("computer", "")],
            _ => self.tools(),
        };
        let mut count = ReceivedCount::default();
        let mut folds: Vec<(&str, bool)> = Vec::new();
        for tool in tools {
            let live = !disabled.contains(tool.name);
            match folding_tool(tool.name) {
                Some(name) => {
                    count.actions += 1;
                    count.live_actions += usize::from(live);
                    match folds.iter_mut().find(|(folded, _)| *folded == name) {
                        Some((_, any)) => *any |= live,
                        None => folds.push((name, live)),
                    }
                }
                None => {
                    count.tools += 1;
                    count.live_tools += usize::from(live);
                }
            }
        }
        count.tools += folds.len();
        count.live_tools += folds.iter().filter(|(_, live)| *live).count();
        count
    }
}

pub fn action_label(tool: &str, args: &serde_json::Value) -> Option<&'static str> {
    let wanted = match tool {
        "device" => format!("device_{}", args["action"].as_str()?),
        "set_thread" => format!(
            "set_thread_{}",
            ["title", "archived", "settled", "group"]
                .into_iter()
                .find(|field| !args[*field].is_null())?
        ),
        _ => return None,
    };
    action_labels(tool)?
        .iter()
        .copied()
        .find(|label| *label == wanted)
}

pub fn mcp_server_rule(server: &str) -> String {
    let name: String = server
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '_' || c == '-' {
                c
            } else {
                '_'
            }
        })
        .collect();
    format!("mcp__{name}")
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct BuiltinToolGroup {
    pub id: String,
    pub title: String,
    pub summary: String,
    pub tools: Vec<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct McpServerEntry {
    pub name: String,
    pub rule: String,
    pub status: String,
    pub source: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct HarnessToolInventory {
    pub builtin: Vec<BuiltinToolGroup>,
    pub mcp_servers: Vec<McpServerEntry>,
}

pub fn group_live(group: ToolGroup, disabled: &BTreeSet<&str>) -> bool {
    tool_group(group)
        .tools()
        .iter()
        .any(|tool| !disabled.contains(tool.name))
}

pub fn zeron_rule(tool: &str) -> String {
    format!("{ZERON_TOOL_PREFIX}{tool}")
}

pub fn set_rules(disabled: &mut Vec<String>, rules: &[String], on: bool) {
    disabled.retain(|rule| !rules.contains(rule));
    if !on {
        disabled.extend(rules.iter().cloned());
    }
}

pub fn rules_on(disabled: &[String], rules: &[String]) -> usize {
    rules.iter().filter(|rule| !disabled.contains(rule)).count()
}

pub fn zeron_unlocked(info: &ToolGroupInfo, ceiling: &[String]) -> Vec<String> {
    info.tools()
        .iter()
        .filter(|tool| !ceiling.iter().any(|off| off == tool.name))
        .map(|tool| zeron_rule(tool.name))
        .collect()
}

pub fn set_zeron_group(
    disabled: &mut Vec<String>,
    info: &ToolGroupInfo,
    ceiling: &[String],
    on: bool,
) {
    if on {
        let all: Vec<String> = info.tools().iter().map(|t| zeron_rule(t.name)).collect();
        set_rules(disabled, &all, true);
    } else {
        set_rules(disabled, &zeron_unlocked(info, ceiling), false);
    }
}

pub fn unlisted_rules(disabled: &[String], inventory: &HarnessToolInventory) -> Vec<String> {
    disabled
        .iter()
        .filter(|rule| match rule.strip_prefix(ZERON_TOOL_PREFIX) {
            Some(name) => {
                action_labels(name).is_none()
                    && !TOOL_GROUPS
                        .iter()
                        .any(|info| info.tools().iter().any(|tool| tool.name == name))
            }
            None => {
                !inventory.builtin.iter().any(|g| g.tools.contains(rule))
                    && !inventory.mcp_servers.iter().any(|s| &s.rule == *rule)
            }
        })
        .cloned()
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rules(names: &[&str]) -> Vec<String> {
        names.iter().map(|name| name.to_string()).collect()
    }

    #[test]
    fn a_zeron_group_switch_writes_only_unlocked_tools() {
        let pages = tool_group(ToolGroup::Pages);
        let ceiling = rules(&["html_preview"]);
        let mut disabled = rules(&["WebFetch"]);
        set_zeron_group(&mut disabled, pages, &ceiling, false);
        assert_eq!(
            disabled,
            rules(&[
                "WebFetch",
                "mcp__zeron__html_render",
                "mcp__zeron__show_visual",
                "mcp__zeron__show_image"
            ])
        );
        assert_eq!(rules_on(&disabled, &zeron_unlocked(pages, &ceiling)), 0);

        disabled.push("mcp__zeron__html_preview".into());
        set_zeron_group(&mut disabled, pages, &ceiling, true);
        assert_eq!(disabled, rules(&["WebFetch"]));

        set_rules(&mut disabled, &[zeron_rule("html_render")], false);
        set_rules(&mut disabled, &[zeron_rule("html_render")], false);
        assert_eq!(disabled, rules(&["WebFetch", "mcp__zeron__html_render"]));
    }

    #[test]
    fn built_in_groups_and_servers_write_their_rules() {
        let web = BuiltinToolGroup {
            id: "web".into(),
            title: "Web".into(),
            summary: String::new(),
            tools: rules(&["WebSearch", "WebFetch"]),
        };
        let xcode = McpServerEntry {
            name: "xcode".into(),
            rule: mcp_server_rule("xcode"),
            status: "connected".into(),
            source: "user".into(),
        };
        let mut disabled = Vec::new();
        set_rules(&mut disabled, &web.tools, false);
        set_rules(&mut disabled, std::slice::from_ref(&xcode.rule), false);
        assert_eq!(disabled, rules(&["WebSearch", "WebFetch", "mcp__xcode"]));
        assert_eq!(rules_on(&disabled, &web.tools), 0);

        disabled.push("mcp__gone".into());
        disabled.push("mcp__zeron__retired_tool".into());
        disabled.push("mcp__zeron__terminal".into());
        disabled.push("mcp__zeron__device".into());
        let inventory = HarnessToolInventory {
            builtin: vec![web.clone()],
            mcp_servers: vec![xcode],
        };
        assert_eq!(
            unlisted_rules(&disabled, &inventory),
            rules(&["mcp__gone", "mcp__zeron__retired_tool"])
        );

        set_rules(&mut disabled, &web.tools, true);
        assert_eq!(
            disabled,
            rules(&[
                "mcp__xcode",
                "mcp__gone",
                "mcp__zeron__retired_tool",
                "mcp__zeron__terminal",
                "mcp__zeron__device"
            ])
        );
    }

    #[test]
    fn everything_is_on_by_default() {
        assert!(ToolSettings::default().disabled(&[]).is_empty());
    }

    #[test]
    fn a_group_off_keeps_the_tool_choices() {
        let mut settings = ToolSettings::default();
        settings.set_tool("interrupt_thread", false);
        settings.set_group(ToolGroup::Threads, false);
        assert_eq!(settings.disabled(&[]).len(), 15);
        settings.set_group(ToolGroup::Threads, true);
        assert_eq!(settings.disabled(&[]), BTreeSet::from(["interrupt_thread"]));
    }

    #[test]
    fn a_dependent_tool_follows_its_need() {
        let mut settings = ToolSettings::default();
        settings.set_tool("create_chat", false);
        let delegation = BTreeSet::from([
            "cancel_task",
            "create_chat",
            "create_chats",
            "resume_task",
            "task_status",
        ]);
        assert_eq!(settings.disabled(&[]), delegation);
        let mut saved: ToolSettings =
            serde_json::from_value(serde_json::json!({ "disabledTools": ["delegate_task"] }))
                .unwrap();
        assert_eq!(
            saved.disabled(&[]),
            delegation,
            "a switch saved before the rename"
        );
        saved.set_tool("create_chat", true);
        assert!(
            saved.disabled(&[]).is_empty(),
            "and turned back on by its new name"
        );
        let profile: crate::AgentProfile = serde_json::from_value(serde_json::json!({
            "id": "lean", "name": "Lean", "harness": "codex",
            "disabledTools": ["mcp__zeron__delegate_task", "mcp__zeron__task_cancel", "WebFetch", "mcp__zeron__create_chat"],
        }))
        .unwrap();
        assert_eq!(
            profile.disabled_tools,
            rules(&[
                "mcp__zeron__create_chat",
                "mcp__zeron__cancel_task",
                "WebFetch"
            ])
        );
        let config: crate::ChatConfig = serde_json::from_value(serde_json::json!({
            "harness": "codex", "model": null, "reasoning": null, "sandbox": "workspace-write",
            "disabledTools": ["mcp__zeron__delegate_task"],
        }))
        .unwrap();
        assert_eq!(config.disabled_tools, profile.disabled_tools[..1]);
        assert!(group_live(ToolGroup::Delegation, &settings.disabled(&[])));
    }

    #[test]
    fn a_chat_turns_off_its_zeron_entries_only() {
        let chat = vec![
            "mcp__zeron__create_chat".to_owned(),
            "WebFetch".to_owned(),
            "mcp__xcode".to_owned(),
        ];
        assert_eq!(
            ToolSettings::default().for_chat(&chat).disabled(&[]),
            BTreeSet::from([
                "cancel_task",
                "create_chat",
                "create_chats",
                "resume_task",
                "task_status"
            ])
        );
    }

    #[test]
    fn server_rules_match_the_cli_spelling() {
        assert_eq!(mcp_server_rule("codex-cu"), "mcp__codex-cu");
        assert_eq!(
            mcp_server_rule("claude.ai Claude Docs"),
            "mcp__claude_ai_Claude_Docs"
        );
    }

    #[test]
    fn also_off_covers_groups_switched_elsewhere() {
        let disabled = ToolSettings::default().disabled(&[ToolGroup::Devices, ToolGroup::Computer]);
        assert!(!group_live(ToolGroup::Devices, &disabled));
        assert!(!group_live(ToolGroup::Computer, &disabled));
        assert!(group_live(ToolGroup::Threads, &disabled));
        assert!(
            group_live(ToolGroup::Browser, &disabled),
            "the browser has a switch of its own"
        );
        assert_eq!(disabled.len(), 4 + ZERON_COMPUTER_TOOL_NAMES.len() - 1);
    }

    #[test]
    fn received_counts_fold_actions_into_their_tool() {
        let count = |group, disabled: &BTreeSet<&str>| tool_group(group).received(disabled);
        let none = BTreeSet::new();
        let threads = count(ToolGroup::Threads, &none);
        assert_eq!((threads.tools, threads.actions), (12, 4));
        let devices = count(ToolGroup::Devices, &none);
        assert_eq!((devices.tools, devices.actions), (1, 4));
        let computer = count(ToolGroup::Computer, &none).tools;
        if cfg!(target_os = "macos") {
            assert_eq!(computer, 1);
        } else {
            assert_eq!(computer, ZERON_COMPUTER_TOOL_NAMES.len() - 1);
        }

        let mut settings = ToolSettings::default();
        settings.set_tool("device_close", false);
        let devices = count(ToolGroup::Devices, &settings.disabled(&[]));
        assert_eq!((devices.live_tools, devices.live_actions), (1, 3));
        assert!(!devices.all_live());
        settings.set_tool("device_list", false);
        assert_eq!(
            count(ToolGroup::Devices, &settings.disabled(&[])).live_tools,
            0
        );
    }

    #[test]
    fn an_action_tool_answers_to_its_actions_switches() {
        let call = |tool: &str, args: serde_json::Value| action_label(tool, &args);
        assert_eq!(
            call("device", serde_json::json!({ "action": "close" })),
            Some("device_close")
        );
        assert_eq!(
            call("device", serde_json::json!({ "action": "boot" })),
            None
        );
        assert_eq!(
            call(
                "set_thread",
                serde_json::json!({ "threadIds": ["a"], "settled": true })
            ),
            Some("set_thread_settled")
        );
        assert_eq!(
            call("terminal", serde_json::json!({ "action": "list" })),
            None
        );
        for (_, labels) in ACTION_TOOLS {
            for label in labels {
                assert!(
                    TOOL_GROUPS
                        .iter()
                        .any(|group| group.tools().iter().any(|tool| tool.name == *label)),
                    "{label} keeps its Settings > Tools switch"
                );
            }
        }
    }

    #[test]
    fn unknown_names_are_ignored() {
        let mut settings = ToolSettings::default();
        settings.set_tool("retired_tool", false);
        assert!(settings.disabled(&[]).is_empty());
    }

    #[test]
    fn wire_shape() {
        let mut settings = ToolSettings::default();
        settings.set_tool("terminal", false);
        settings.set_group(ToolGroup::Delegation, false);
        settings.set_group(ToolGroup::Browser, false);
        assert!(!settings.group_on(ToolGroup::Browser));
        assert_eq!(
            serde_json::to_value(&settings).unwrap(),
            serde_json::json!({ "disabledTools": ["terminal", "browser"], "disabledGroups": ["delegation"], "agentsUseFullToken": false })
        );
        assert_eq!(
            serde_json::from_value::<ToolSettings>(serde_json::json!({})).unwrap(),
            ToolSettings::default()
        );
    }
}
