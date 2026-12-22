use std::sync::OnceLock;

use zeron_doc::parts::MessagePart;

#[derive(serde::Deserialize)]
pub(crate) struct Local {
    pub id: String,
    pub title: String,
    pub path: String,
}

pub(crate) fn local() -> &'static [Local] {
    static LOCAL: OnceLock<Vec<Local>> = OnceLock::new();
    LOCAL.get_or_init(|| {
        let Ok(list) = std::env::var("ZERON_DEMO_VISUALS") else {
            return Vec::new();
        };
        std::fs::read(&list)
            .ok()
            .and_then(|bytes| serde_json::from_slice(&bytes).ok())
            .unwrap_or_default()
    })
}

fn local_file(path: &str) -> Option<Vec<u8>> {
    local().iter().find_map(|visual| {
        let stem = visual.path.strip_suffix("-visual.luau");
        let beside = path == visual.path
            || stem.is_some_and(|stem| {
                path == format!("{stem}-assets.json")
                    || path
                        .strip_prefix(&format!("{stem}-asset-"))
                        .is_some_and(|name| !name.contains('/'))
            });
        beside.then(|| std::fs::read(path).ok()).flatten()
    })
}

pub(crate) const DEMO_VISUALS: &[(&str, &str, &str)] = &[
    ("v_demo_dash", "Latency dashboard", DASHBOARD),
    ("v_demo_canvas", "Orbiting particles", CANVAS),
    ("v_demo_scene", "Materials", SCENE),
    ("v_demo_shader", "Light", SHADER),
    ("v_demo_quiz", "Quick check", QUIZ),
    ("v_demo_controls", "Trip planner", CONTROLS),
    ("v_demo_layout", "Release numbers", LAYOUT),
    ("v_demo_diagram", "Sign-in", DIAGRAM),
];

/// Two that fail, which no engine check would pass: one draws nothing, one stops at a press.
pub(crate) const FAULTY: &[(&str, &str, &str)] = &[
    ("v_demo_broken", "Churn by plan", BROKEN),
    ("v_demo_stops", "Uptime", STOPS),
];

pub(crate) fn path(id: &str) -> String {
    format!("/Users/dev/.zeron/uploads/{id}-visual.luau")
}

pub(crate) fn read(path: &str) -> Option<Vec<u8>> {
    DEMO_VISUALS
        .iter()
        .chain(FAULTY)
        .find(|(id, ..)| self::path(id) == path)
        .map(|(_, _, script)| script.as_bytes().to_vec())
        .or_else(|| local_file(path))
}

pub(crate) fn part(index: usize) -> MessagePart {
    captioned(DEMO_VISUALS[index], None)
}

pub(crate) fn faulty(index: usize) -> MessagePart {
    captioned(FAULTY[index], None)
}

pub(crate) fn captioned((id, title, _): (&str, &str, &str), caption: Option<&str>) -> MessagePart {
    MessagePart::Visual {
        id: id.to_owned(),
        path: path(id),
        title: title.to_owned(),
        caption: caption.map(str::to_owned),
    }
}

const DASHBOARD: &str = r#"
local s = ui.state { range = "7d", table = false, window = 3 }
local days = { "Mon", "Tue", "Wed", "Thu", "Fri", "Sat", "Sun" }
local p95 = { ["7d"] = { 182, 175, 190, 168, 160, 171, 158 }, ["30d"] = { 210, 198, 190, 181, 176, 170, 162 } }
local p50 = { ["7d"] = { 92, 88, 95, 84, 80, 86, 79 }, ["30d"] = { 104, 99, 95, 91, 88, 85, 81 } }
return function()
  local rows = {}
  for i, day in ipairs(days) do
    rows[i] = { day, p95[s.range][i], p50[s.range][i] }
  end
  return ui.column { gap = 14,
    ui.row { gap = 16,
      ui.stat { value = "158 ms", label = "p95 latency", delta = "−8%", tone = "success" },
      ui.stat { value = "99.95%", label = "uptime" },
      ui.stat { value = "4.2k", label = "req / min" },
    },
    ui.tabs { options = { "7d", "30d" }, value = s.range, on_change = function(v) s.range = v end },
    ui.chart { type = "area", height = 160, x = days, unit = "ms",
      series = { { name = "p95", values = p95[s.range] }, { name = "p50", values = p50[s.range] } } },
    ui.slider { label = "Smoothing window", value = s.window, min = 1, max = 7, step = 1,
      on_change = function(v) s.window = v end },
    ui.row { gap = 12, align = "center",
      ui.toggle { label = "Show table", value = s.table, on_change = function(v) s.table = v end },
      ui.button { label = "Reset", on_click = function() s.window = 3 end },
    },
    s.table and ui.table { columns = { "Day", { label = "p95", align = "end" }, { label = "p50", align = "end" } }, rows = rows }
      or ui.space(0),
  }
end
"#;

const CANVAS: &str = r#"
return ui.column { gap = 6,
  ui.text { "Drag across it", size = "sm", color = "muted" },
  ui.canvas { height = 220, animate = true, draw = function(g, w, h, t)
    local p = g.pointer
    local cx = p and p.x or w / 2 + math.cos(t * 0.7) * w / 4
    local cy = p and p.y or h / 2 + math.sin(t * 0.9) * h / 4
    for i = 1, 36 do
      local a = t * 0.8 + i * (math.pi * 2 / 36)
      local r = 34 + 22 * math.sin(t * 2 + i * 0.7)
      g:circle(cx + math.cos(a) * r, cy + math.sin(a) * r, 3.5, { fill = "chart" .. (i % 6 + 1) })
    end
    g:circle(cx, cy, 6, { fill = "accent" })
  end },
}
"#;

const SCENE: &str = r#"
return ui.scene { height = 260, orbit = true, spin = 0.25, draw = function(s)
  s:box { at = { 0, -0.05, 0 }, size = { 5, 0.1, 3.5 }, color = "muted" }
  s:box { at = { -1.4, 0.5, 0 }, size = 1, color = "chart1", roughness = 0.35 }
  s:sphere { at = { 0, 0.6, 0.4 }, radius = 0.6, color = "chart2", metal = 1, roughness = 0.25 }
  s:box { at = { 1.4, 0.6, 0 }, size = { 0.9, 1.2, 0.9 }, color = "chart3", glass = true, dispersion = 1 }
  s:sphere { at = { 1.4, 1.6, -1 }, radius = 0.2, color = "chart4", glow = 4 }
end }
"#;

const SHADER: &str = r#"
return ui.shader { height = 220, bloom = 1.2, code = [[
void mainImage(out vec4 fragColor, in vec2 fragCoord) {
  vec2 uv = (fragCoord - 0.5 * iResolution.xy) / iResolution.y;
  vec2 m = iMouse.x > 0.0 ? (iMouse.xy - 0.5 * iResolution.xy) / iResolution.y : vec2(0.0);
  vec3 col = vec3(0.0);
  for (int i = 0; i < 6; i++) {
    float fi = float(i);
    vec2 c = m + 0.28 * vec2(cos(iTime * 0.9 + fi), sin(iTime * 1.2 + fi * 2.0));
    float d = length(uv - c);
    col += 0.010 / (d * d + 0.002) * (0.5 + 0.5 * cos(6.2831 * (fi / 6.0 + vec3(0.0, 0.33, 0.67))));
  }
  fragColor = vec4(col, 1.0);
}
]] }
"#;

const QUIZ: &str = r#"
return ui.quiz {
  questions = {
    { kind = "single", question = "Which one rewrites a branch's history?", hint = "One of them replays your commits on a new base.",
      options = {
        { text = "git rebase", correct = true, why = "It writes each commit again on the new base." },
        { text = "git merge", why = "A merge adds a commit and leaves the rest as they were." },
        { text = "git fetch" },
      } },
    { kind = "multi", question = "Which of these can lose work that was never committed?",
      options = {
        { text = "git reset --hard", correct = true, why = "It throws the working tree away." },
        { text = "git checkout -- path/to/a/file", correct = true, why = "It puts the committed file back over yours." },
        { text = "git log" },
        { text = "git stash", why = "A stash keeps it, out of sight." },
      } },
    { kind = "truefalse", question = "A tag moves when you commit.",
      options = { { text = "True" }, { text = "False", correct = true, why = "A branch moves. A tag stays on its commit." } } },
  },
  open = { question = "When would you merge instead of rebasing?", placeholder = "In your own words" },
}
"#;

const CONTROLS: &str = r#"
local s = ui.keep("plan", { from = "HAN", nights = "3", saved = 0, notes = false })
local cities = {
  { label = "Hà Nội", value = "HAN" }, { label = "Đà Nẵng", value = "DAD" }, { label = "Hồ Chí Minh City", value = "SGN" },
}
local view = ui.state { month = "January" }
return function()
  local nights = tonumber(s.nights) or 0
  return ui.column { gap = 14,
    ui.select { label = "Leaving from", options = cities, value = s.from, on_change = function(v) s.from = v end },
    ui.input { label = "Nights", placeholder = "How many", value = s.nights, on_change = function(v) s.nights = v end },
    ui.stat { value = ui.fmt(nights * 85, { prefix = "$" }), label = "for " .. nights .. " nights from " .. s.from },
    ui.tabs { options = { "January", "February", "March", "April", "May", "June" }, value = view.month,
      on_change = function(v) view.month = v end },
    ui.disclosure { label = "What the price covers", open = s.notes, on_toggle = function(v) s.notes = v end,
      ui.text { "The room and breakfast in " .. view.month .. ". Flights are apart.", color = "muted" },
      ui.toggle { label = "Count it as saved", value = s.saved > 0, on_change = function(v) s.saved = v and 1 or 0 end },
    },
    ui.input { label = "Ask for a change", placeholder = "Somewhere quieter", send = "Change the trip:" },
    ui.row { gap = 8, wrap = true,
      ui.button { label = "Book this trip", primary = true, send = "Book the trip as planned.", on_click = function() s.saved = s.saved + 1 end },
      ui.button { label = "Add a night", on_click = function() s.nights = tostring(nights + 1) end },
    },
  }
end
"#;

const LAYOUT: &str = r#"
return ui.column { gap = 16,
  ui.grid { columns = 3, gap = 12,
    ui.stat { value = "1,284,092", label = "downloads since the last release", delta = "+12.4%", tone = "success" },
    ui.stat { value = "99.982%", label = "crash-free sessions" },
    ui.stat { value = "4 h 12 min", label = "median time to a fix", delta = "+38 min", tone = "danger" },
  },
  ui.chart { type = "area", stacked = true, height = 150, x = { "Mon", "Tue", "Wed", "Thu", "Fri", "Sat", "Sun" },
    series = {
      { name = "iOS", values = { 12, 14, 13, 17, 19, 24, 22 } },
      { name = "Android", values = { 8, 9, 11, 10, 13, 15, 16 } },
      { name = "Desktop", values = { 20, 22, 21, 23, 20, 9, 8 } },
    } },
  ui.row { gap = 12, align = "center",
    ui.text { "A name column wider than the phone", width = 420, weight = "semibold" },
    ui.text { "ships Friday", color = "muted" },
  },
  ui.table { columns = { { label = "Crate", width = 260 }, { label = "Owner", width = 200 }, { label = "Lines", align = "end" }, { label = "Tests", align = "end" } },
    rows = { { "zeron-mobile", "Transcript", 48210, 1290 }, { "zeron-visual", "Agent visuals", 6104, 88 } } },
}
"#;

const DIAGRAM: &str = r#"
return ui.diagram {
  nodes = {
    { id = "open", label = "Open the app" },
    { id = "check", label = "Check the token", note = "in the keychain", color = "accent" },
    { id = "home", label = "Home", color = "success" },
    { id = "refresh", label = "Refresh it" },
    { id = "sign", label = "Sign-in page", color = "warning" },
  },
  edges = { { "open", "check" }, { "check", "home", "valid" }, { "check", "refresh", "expired" }, { "check", "sign", "missing" },
    { "refresh", "home", "renewed" }, { "refresh", "sign", "refused" } },
}
"#;

pub(crate) const DRAWING: &str = "Drawing the sign-in path as a chart of its steps.";

pub(crate) const FENCE: &str = r#"A visual written in the reply itself:

```visual
local s = ui.state { plan = "Team" }
local price = { Solo = 12, Team = 29, Studio = 64 }
return function()
  return ui.column { gap = 12,
    ui.tabs { options = { "Solo", "Team", "Studio" }, value = s.plan, on_change = function(v) s.plan = v end },
    ui.stat { value = "$" .. price[s.plan], label = "a month, billed yearly" },
  }
end
```"#;

const BROKEN: &str = r#"
return function()
  local plans = nil
  return ui.text { plans.name }
end
"#;

const STOPS: &str = r#"
return function()
  return ui.column { gap = 10,
    ui.stat { value = "99.95%", label = "last 30 days" },
    ui.button { label = "Load the last year", on_click = function() error("the last year holds no data") end },
  }
end
"#;

#[cfg(test)]
mod tests {
    #[test]
    fn demo_visuals_pass_the_engine_check() {
        for (id, _, script) in super::DEMO_VISUALS {
            zeron_visual::check(script, zeron_visual::seed_for(id))
                .unwrap_or_else(|e| panic!("{id}: {e}"));
        }
    }
}
