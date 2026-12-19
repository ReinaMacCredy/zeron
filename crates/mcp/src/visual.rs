//! `show_visual`: an agent's Luau visual, checked and stored by the engine
//! and rendered natively in the calling chat (upstream #900).

use std::collections::{BTreeMap, HashSet};

use serde_json::{Map, Value, json};
use tokio::io::AsyncReadExt as _;
use zeron_proto::{
    VISUAL_MAX_ASSET_BYTES as MAX_ASSET_BYTES, VISUAL_MAX_ASSETS as MAX_ASSETS,
    VISUAL_MAX_TOTAL_ASSET_BYTES as MAX_TOTAL_ASSET_BYTES, valid_visual_asset_name as valid_name,
};

pub const TOOL: &str = "show_visual";

pub const DESCRIPTION: &str = "Show an interactive native visual in place in your reply, by default \
and without being asked, when the reply explains how something works, compares versions or options, or \
reports numbers: a chart for numbers to compare, a diagram for a flow, a lifecycle or how parts \
connect, two versions drawn side by side, a tree for what sits where; also a dashboard, simulation, 3D \
scene or shader. It replaces the markdown table of numbers, the comparison table or the ASCII drawing \
you would have written; a short answer, code and a lookup of a few rows stay text. Write the paragraph \
that leads to it, call this, then go on writing. A reply may hold several; its text adds only what a \
visual doesn't say. Zeron draws the frame, the title and the caption around it. An image file goes to \
show_image instead. The script is sandboxed Luau that returns a view function of ui.* nodes; Zeron \
runs it first and returns the first error with its line. Read the ui API and style rules once with the \
docs tool (action read, id show_visual).";

pub const REFERENCE: &str = "\
# show_visual

A visual is a Luau script (Lua 5.1 plus `+=`, `continue`, and `if` expressions). Zeron runs it in a \
sandbox (no I/O or network; math.random is seeded, so data is the same on every render) and renders \
what it returns with Zeron's own native interface. Build data and state at the top level, then return \
a view function. Zeron calls the view again after every handler, so handlers just assign to state:\n\
\n\
local s = ui.state { metric = \"p95\" }\n\
local data = { { region = \"us-east\", p95 = 182, p99 = 240 }, { region = \"eu-west\", p95 = 140, p99 = 210 } }\n\
return function()\n\
  return ui.column { gap = 16,\n\
    ui.tabs { options = { \"p95\", \"p99\" }, value = s.metric, on_change = function(v) s.metric = v end },\n\
    ui.chart { type = \"bar\", height = 220, unit = \"ms\",\n\
      x = ui.map(data, function(d) return d.region end),\n\
      series = { { name = s.metric, values = ui.map(data, function(d) return d[s.metric] end) } } },\n\
  }\n\
end\n\
\n\
Zeron runs the script before showing it (setup, render, every draw, and each tab, toggle, slider, \
button, select option, and disclosure once, and text typed into, cleared from, and entered in each \
input) and returns the first error with its line; fix it and call again.\n\
\n\
Nodes are props tables: children are the array part, strings are plain text, nil and false children \
are skipped, and lists of nodes flatten (so ui.map results can be children). Unknown props are errors.\n\
- ui.column { gap = 8, align = \"start|center|end\", ... }, ui.row { gap = 12, align, justify = \
\"start|center|end|between\", wrap = true, ... }, ui.grid { columns = 3, gap = 16, ... }. Any node \
takes width = px or grow = true inside a row (sliders, charts, tables, canvases, and scenes fill a \
row's spare width by default), and key = \"name\" to keep its hover or camera when the tree changes \
shape. A row or column with on_click = function() end is clickable; hover = true gives \
it the hover wash.\n\
- ui.text { \"plain \", ui.span { \"bold\", weight = 600, color = \"accent\", mono = true }, size = \
\"xs|sm|body|lg|xl|2xl\", weight = 400-700, color, mono, italic, align, truncate }, or ui.text \"string\".\n\
- ui.stat { value = \"182 ms\", label = \"p95 latency\", delta = \"-12%\", tone = \"success\" }: a headline \
figure over a muted label; tone colors the delta.\n\
- ui.table { columns = { \"Region\", { label = \"p95\", align = \"end\" } }, rows = { { \"us-east\", 182 }, \
... } }: laid out like a markdown table (bold header, hairline row rules), numbers right-aligned; cells \
are strings, numbers, or nodes.\n\
- ui.chart { type = \"bar|line|area|scatter\", height = 220, x = { labels }, series = { { name, values = \
{ ... }, color } }, stacked, horizontal (bar), min, max, unit = \"ms\", prefix = \"$\", decimals, legend }. \
Scatter series take points = { { x, y }, ... } (x_unit, x_decimals). Axes, gridlines, the legend, and a \
hover readout are built in.\n\
- ui.diagram { nodes = { { id = \"check\", label = \"Check token\", note = \"small print\", color = \
\"accent\" }, { id = \"deny\", label = \"401\", color = \"danger\" } }, edges = { { \"check\", \"load\" }, \
{ \"check\", \"deny\", \"expired\" }, { from = \"load\", to = \"check\", label = \"retry\", dashed = true } } \
}: a box-and-arrow diagram (a flow with branches, a lifecycle, a pipeline, how parts connect). Zeron \
lays the boxes out top to bottom and draws the arrows, loops included, so it takes no height, \
positions or direction. An edge is { \"from id\", \"to id\", \"label\" }; a box that only appears in an \
edge shows its id, so a short flow needs no nodes list. Labels wrap; keep them short. It holds about \
a dozen steps top to bottom; a longer one loses its last rows to a \"+N more\" line, so split a long \
flow into two diagrams. Reach for ui.canvas only for a drawing this can't make.\n\
- ui.rule {} is a hairline divider; ui.space { size = 16 }; ui.link { label, url = \"https://...\" } \
opens like a chat link.\n\
- Controls: ui.tabs { options = { ... }, value, on_change = function(option) end }, ui.toggle { label, \
value = bool, on_change = function(on) end }, ui.slider { label, value, min, max, step, unit, on_change \
= function(n) end }, ui.button { label, on_click = function() end, primary = bool }.\n\
- ui.input { value, placeholder, label, on_change = function(text) end, on_submit = function(text) \
end, send }: a one-line text field (on_submit on Enter). ui.select { options = { \"a\", { label = \
\"Bee\", value = \"b\" } }, value, label, on_change = function(value) end }: a dropdown, for options \
too many or too long for tabs. ui.disclosure { label, open = bool, on_toggle = function(open) end, \
... }: a row that shows its children while open (without on_toggle, Zeron opens and closes it).\n\
- Sending to you: ui.button { label, send = \"Explain the second chart.\" } and ui.input { send = true \
} send you that text, or what was typed, as the person's own message, and only when the person presses \
the button or Enter in the field (on_click and on_submit still run). Nothing a script does can send. \
An input's send = \"a question\" goes on a line before the typed words, so you know what they answer. \
The message says it was sent from the visual. It can't start with '/' or carry zeron-chat: or \
zeron-invoke: links, and is at most 2000 characters. Offer it for a next step the person picks, not \
for something you could just say.\n\
- ui.keep(\"name\", { ... }) is ui.state that outlives the app restarting (the person's picks, a \
filter, progress): numbers, strings, booleans, and tables of them, 16 KB a visual in all. The \
frame's Reset clears it.\n\
- ui.quiz { questions = { { kind = \"single|multi|truefalse\", question, hint, options = { { text, \
correct = true, why = \"shown once answered\" }, ... } }, ... }, open = { question, placeholder } }: a \
practice quiz Zeron draws and grades in place, with no turn of yours: progress, hints, Check, \
feedback per option, a score, Try again, and a button that asks you to explain the questions the \
person got wrong (or for 5 harder ones). 1-20 questions of 2-8 options; truefalse takes exactly 2; \
single and truefalse exactly one correct, multi at least one (graded as the exact set). The answers \
are in the visual, so it is practice, not an exam: use it when the person wants to check what they \
understood. open adds one written answer the person sends you to grade. Zeron keeps what was \
submitted across a restart.\n\
- ui.canvas { height = 240, draw = function(g, w, h, t) ... end, animate = bool, on_click = \
function(x, y) end }: 2D drawing in pixels, origin top-left, w = the reply column's width. \
g:line(x1, y1, x2, y2, { color, width, dash = 4 (one number of px, never a table) }), \
g:polyline(pts, { color, width }), g:polygon(pts, \
{ fill, stroke, width }), g:rect(x, y, w, h, { fill, stroke, radius }), g:circle(x, y, r, { fill, \
stroke }), g:arc(x, y, r, a0, a1, { color } or { fill, inner = radius } for pie and donut sectors; \
radians clockwise from 3 o'clock), g:text(x, y, str, { size = \"xs|sm|body|lg|xl|2xl\" (ui.text's \
sizes, never px), color, weight, align = \
\"start|center|end\", baseline = \"top|middle|bottom\", mono }). pts are { x1, y1, x2, y2, ... } or \
{ { x, y }, ... }. g.pointer is { x, y, down } while the pointer is over the canvas (draw hover \
effects with it); t is seconds, and animate = true redraws every frame while visible.\n\
- ui.scene { height = 320, draw = function(s, t) ... end, orbit = true, spin = 0.3 (turntable \
radians per second), camera = { yaw = 0.6, pitch = 0.45, zoom = 1 }, animate = bool }: real 3D, y up, \
rendered on the GPU with depth, soft shadows from a key light, and bloom. Zeron frames the camera on \
your geometry and the reader drags to orbit. Solids (box, sphere, cylinder, surface, mesh) take \
material props: roughness (0 mirror to 1 matte), metal (0-1), glow (emits its color and blooms; \
use for lamps, beams, highlights), glass = true (refracts what's behind it; ior = 1.5, dispersion \
= 0-1 splits it into a rainbow, as a prism does). Build real forms from several primitives (legs, \
tops, rims), not single boxes, and give materials so surfaces read as wood, metal, or glass. s:box { at = { x, y, z }, size = { w, h, d } or n, color }, s:sphere { at, radius, color }, \
s:cylinder { at (base center), radius, height, color }, s:surface { x = { min, max }, z = { min, max }, \
f = function(x, z) return y end or values = { { ... } }, detail = 32, colors = { \"chart1\", \"chart3\" } \
(a ramp by height), wire = bool }, s:mesh { vertices = { { x, y, z }, ... }, faces = { { 1, 2, 3 }, ... }, \
color }, s:line(a, b, { color, width }), s:path(points, { color, width }), s:point(at, { radius, \
color, hint = \"shown on hover\" }), s:label(at, text, { color, size }), s:grid { size = 10, step = 1 }, \
s:axes { size = 1, labels = { \"x\", \"y\", \"z\" } }. Physical colors may be \"#rrggbb\" in scenes \
(a material's own color: gold, glass, wood), and only there.\n\
- Assets: pass real files in show_visual's assets (name -> path, relative to your working directory; \
a .gltf must embed everything) and scripts use them by name. \
s:model { asset = \"prism.glb\", at, rotate = { x, y, z } degrees, scale, fit = 2 (center it and size \
its longest side), color and material props override the model's own } draws a glTF model with its \
materials and textures. Solids take texture = \"wood.jpg\" (multiplied by color; mesh takes uvs = { { u, v \
}, ... } per vertex). s:environment { asset = \"studio.hdr\", intensity = 1, background = false } lights \
the scene from an equirectangular image (an HDR is best) that metal and glass reflect and glass bends; \
background = true also draws it behind the scene. s:sprite { at, size = 48 (pixels), color, glow = 1, \
asset = \"flare.png\" } adds a camera-facing light (a flare or glint; a soft round glow without an \
asset) that blooms. ui.shader takes textures = { \"rock.jpg\", ... } as iTexture0-iTexture3 \
(repeating, mipmapped). Find or make assets with your own tools (download, convert KTX2 or EXR to PNG \
or HDR) before calling.\n\
- ui.shader { height = 360, code = [[ GLSL ]], buffers = { [[ GLSL ]], ... }, inputs = { speed = \
s.speed }, blend = \"alpha|light|opaque\", bloom = 0-3, orbit = bool, spin, camera = { yaw, pitch, \
zoom }, animate = true }: GPU shaders for what geometry can't express: raymarched SDFs and \
fractals, light and optics (beams, refraction, dispersion), volumes, fluids, particles, generative \
art. Write each pass as on Shadertoy: void mainImage(out vec4 fragColor, in vec2 fragCoord), with \
iResolution (vec3: width and height in pixels, then the display's pixel density), iTime, \
iTimeDelta, iFrame, iMouse (pixels from the bottom-left; xy where the pointer is, zw where it went \
down while it's held, negative otherwise), iCamera (vec4 yaw, pitch, zoom, 0; orbit = true lets the reader drag \
it), every inputs name as a float (bind them to state so sliders and toggles drive the shader), \
iNoise (a tiling 256x256 random RGBA texture), and iChannel0-iChannel3 with iChannelResolution: \
buffers run first, in order, each into a float texture that every pass reads as iChannel<i> (an \
earlier buffer's current frame; a buffer's own previous frame), for multi-pass work like blur, \
trails, accumulation, and simulation. The shader sits on the chat, never in a box: don't paint a \
background, vignette, or floor color. By default (blend = \"light\") the output is emitted light: \
brightness is opacity and black is clear, right for beams, glows, sparks, and light through glass. \
For solid shaded objects (fractals, SDF bodies) set blend = \"alpha\" and write alpha 0 where the ray \
misses. bloom = 0.6-1.5 adds a soft glow around bright light. \
The width varies with the reader (a phone is about 350px wide, often narrower than the shader is \
tall): scale the scene by min(iResolution.x, iResolution.y), not one axis, and keep the subject \
centered with room on both sides, so it fits and stays centered at any aspect. \
GLSL errors come back with the pass and line number.\n\
- Helpers: ui.scale(d0, d1, r0, r1) returns a mapping function; ui.ticks(lo, hi, n); ui.fmt(n, { unit, \
prefix, decimals }) groups digits; ui.map(list, function(v, i) end); ui.range(a, b, step); ui.clamp; \
ui.lerp; ui.series(i) is \"chart<i>\"; ui.color(token, alpha); ui.mix(a, b, t). print(...) output comes \
back to you.\n\
\n\
Colors are theme tokens, never hex or color names (except scene materials): text; muted (labels, axes, captions); faint \
(tertiary notes); accent (the one thing to notice); on-accent (text on an accent mark); success, \
warning, danger (status only); border (hairlines, gridlines); chart1, chart2, chart3, chart4, \
chart5, chart6 (series, in order; \
chart1 is the accent). They follow the reader's theme, light or dark, on frosted glass or an opaque \
surface, so never assume a background color.\n\
\n\
Hover must not move the page. A visual sits in a transcript, so anything you show only while the \
pointer is on something (a custom readout, a detail line, a hint, a row's or canvas's hover state) must \
not change the visual's height, or everything under it jumps as the pointer crosses it. Reserve its \
space at rest (a placeholder or an empty line of the same height, e.g. ui.text { s.picked or \" \" }), \
or draw it where it takes no layout space (inside a ui.canvas with g.pointer, or a scene point's hint). \
Don't add or remove nodes, or lengthen text onto another line, on hover. ui.chart's hover readout \
never changes the chart's height.\n\
\n\
Style, enforced: layout nodes have no fill, border, shadow, padding, or font props. Zeron draws a \
hairline frame, the title and the caption around every visual, so a script draws no frame of its own \
and does not repeat the title: lay content directly inside with type, spacing, and alignment, with no \
cards, tiles, boxed panels, banners, or canvas backgrounds. Stats are a row of plain ui.stat figures; \
a chart among several takes a plain heading; separate sections with gap or one ui.rule. Text renders \
in Zeron's interface font at the reader's text size: body for most text, sm and xs for labels and \
notes, lg and xl for headings, 2xl for a headline figure. The width is the reply column (about 720px, \
as narrow as 360px), so lay out fluidly with grow, wrap, and grid, and give charts, canvases, and \
scenes heights of 160-420px.";

pub fn tool() -> Value {
    json!({
        "name": TOOL,
        "description": DESCRIPTION,
        "inputSchema": {
            "type": "object",
            "properties": {
                "script": { "type": "string", "description": "Setup at the top level, ending with `return function() return ui.column { ... } end`." },
                "title": { "type": "string", "description": "Short name for the visual." },
                "caption": { "type": "string", "description": "One line under the visual: the source, the units, or what is estimated. At most 300 characters." },
                "assets": {
                    "type": "object",
                    "additionalProperties": { "type": "string" },
                    "description": "Name -> file path on this machine: glTF, PNG, JPEG, WebP or .hdr; at most 16 files, 8 MB each, 10 MB together."
                }
            },
            "required": ["script", "title"],
            "additionalProperties": false
        },
        "annotations": { "title": "Show visual", "readOnlyHint": true, "destructiveHint": false, "idempotentHint": false, "openWorldHint": false }
    })
}

pub const IMAGE_TOOL: &str = "show_image";

const IMAGE_DESCRIPTION: &str = "Show an image file (screenshot, rendered chart, photo) in place in \
your reply: write the paragraph that leads to it, call this, then go on writing; once per image in \
display order, and the text doesn't describe the image. PNG, JPEG, WebP or GIF, up to 10 MB and 4096 px \
a side; Zeron keeps a copy.";

pub fn image_tool() -> Value {
    json!({
        "name": IMAGE_TOOL,
        "description": IMAGE_DESCRIPTION,
        "inputSchema": {
            "type": "object",
            "properties": {
                "path": {
                    "type": "string",
                    "description": "Absolute, or relative to your working directory."
                }
            },
            "required": ["path"],
            "additionalProperties": false
        },
        "annotations": { "title": "Show image", "readOnlyHint": true, "destructiveHint": false, "idempotentHint": false, "openWorldHint": false }
    })
}

/// `show_image`'s file (a path relative to the agent's working directory),
/// base64-encoded, bounded however the file changes (or lies about its size).
pub async fn read_image(path: &str) -> Result<String, String> {
    use base64::Engine as _;
    use zeron_proto::IMAGE_MAX_BYTES;
    let too_large = || format!("{path} is over {} MB", IMAGE_MAX_BYTES / (1024 * 1024));
    let unreadable = |e: std::io::Error| format!("can't read {path}: {e}");
    let metadata = tokio::fs::metadata(path).await.map_err(unreadable)?;
    if !metadata.is_file() {
        return Err(format!("{path} is not a file"));
    }
    if metadata.len() > IMAGE_MAX_BYTES as u64 {
        return Err(too_large());
    }
    let mut bytes = Vec::new();
    tokio::fs::File::open(path)
        .await
        .map_err(unreadable)?
        .take(IMAGE_MAX_BYTES as u64 + 1)
        .read_to_end(&mut bytes)
        .await
        .map_err(unreadable)?;
    if bytes.len() > IMAGE_MAX_BYTES {
        return Err(too_large());
    }
    Ok(base64::engine::general_purpose::STANDARD.encode(bytes))
}

/// Read the asset files (paths relative to the agent's working directory),
/// base64-encoded by name for the engine.
pub async fn read_assets(assets: &BTreeMap<String, String>) -> Result<Map<String, Value>, String> {
    use base64::Engine as _;
    if assets.len() > MAX_ASSETS {
        return Err(format!("a visual takes at most {MAX_ASSETS} assets"));
    }
    let too_big = || format!("is over {} MB", MAX_ASSET_BYTES / (1024 * 1024));
    let mut out = Map::new();
    let mut total = 0;
    let mut seen = HashSet::new();
    for (name, path) in assets {
        if !valid_name(name) {
            return Err(format!(
                "asset name '{name}' must be a plain file name (letters, digits, '.', '-', '_')"
            ));
        }
        // Stored as files, and file systems often ignore case.
        if !seen.insert(name.to_ascii_lowercase()) {
            return Err(format!(
                "asset names must differ by more than case ('{name}')"
            ));
        }
        let unreadable = |e: std::io::Error| format!("asset '{name}': can't read {path}: {e}");
        let metadata = tokio::fs::metadata(path).await.map_err(unreadable)?;
        if !metadata.is_file() {
            return Err(format!("asset '{name}': {path} is not a file"));
        }
        if metadata.len() > MAX_ASSET_BYTES as u64 {
            return Err(format!("asset '{name}' {}", too_big()));
        }
        // Bounded however the file changes (or lies about its size).
        let mut bytes = Vec::new();
        tokio::fs::File::open(path)
            .await
            .map_err(unreadable)?
            .take(MAX_ASSET_BYTES as u64 + 1)
            .read_to_end(&mut bytes)
            .await
            .map_err(unreadable)?;
        if bytes.len() > MAX_ASSET_BYTES {
            return Err(format!("asset '{name}' {}", too_big()));
        }
        total += bytes.len();
        if total > MAX_TOTAL_ASSET_BYTES {
            return Err(format!(
                "a visual's assets total at most {} MB",
                MAX_TOTAL_ASSET_BYTES / (1024 * 1024)
            ));
        }
        out.insert(
            name.clone(),
            Value::String(base64::engine::general_purpose::STANDARD.encode(bytes)),
        );
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_example_passes_its_own_check() {
        let start = REFERENCE.find("local s = ui.state").unwrap();
        let end = start
            + REFERENCE[start..]
                .find("\n\nZeron runs the script")
                .unwrap();
        let report = zeron_visual::check(&REFERENCE[start..end], 1).unwrap();
        assert_eq!(report.interactions, 2, "both tabs");
    }

    #[test]
    fn the_guidance_names_every_color_the_runtime_accepts() {
        for name in zeron_visual::TOKEN_NAMES {
            assert!(REFERENCE.contains(name), "{name}");
        }
    }
}
