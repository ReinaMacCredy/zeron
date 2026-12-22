pub mod assets;
mod draw;
pub mod image;
mod model;
mod node;
mod partial;
mod raster;
mod scene;
pub mod shader;
mod style;

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::{Duration, Instant};

use mlua::{Function, Lua, LuaOptions, StdLib, Table, Value, VmState};

pub use assets::Assets;
pub use draw::{DrawCmd, DrawText, Pointer};
pub use node::{
    Axis, Canvas, Chart, ChartKind, Column, HandlerId, Input, MAX_QUIZ_QUESTIONS, MAX_SEND_CHARS,
    Node, NodeKind, NumberFormat, Quiz, QuizKind, QuizOpen, QuizOption, QuizQuestion, SceneNode,
    SelectOption, Series, ShaderNode, Span, Stack, Table_ as TableNode, Text,
};
pub use raster::{Quality, Raster, RasterLabel};
pub use scene::{
    Camera, CameraFrame, Environment, FaceView, Material, Prim, Projection, Scene, Sprite,
    TextureData, TextureSource, V3,
};
pub use style::{Align, CHART_SERIES, Color, Justify, TOKEN_NAMES, TextSize, Token, Weight};

pub const MAX_SCRIPT_BYTES: usize = 256 * 1024;
const MEMORY_LIMIT: usize = 64 * 1024 * 1024;
const CALL_BUDGET: Duration = Duration::from_millis(250);
const DRAW_BUDGET: Duration = Duration::from_millis(60);
pub const MAX_KEPT_BYTES: usize = 16 * 1024;
const MAX_KEPT_DEPTH: usize = 32;

#[derive(Debug, Clone, PartialEq)]
pub enum Kept {
    Bool(bool),
    Number(f64),
    Text(String),
    List(Vec<Kept>),
    Map(Vec<(String, Kept)>),
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("{message}")]
pub struct VisualError {
    pub message: String,
}

impl VisualError {
    pub fn script(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
        }
    }
}

impl From<mlua::Error> for VisualError {
    fn from(error: mlua::Error) -> Self {
        Self::script(describe(&error))
    }
}

fn describe(error: &mlua::Error) -> String {
    match error {
        mlua::Error::CallbackError { cause, traceback } => {
            let message = describe(cause);
            match traceback
                .lines()
                .find_map(|line| line.trim().strip_prefix("visual:"))
                .and_then(|rest| rest.split(':').next())
                .filter(|_| !message.starts_with("visual:"))
            {
                Some(line) => format!("visual:{line}: {message}"),
                None => message,
            }
        }
        mlua::Error::RuntimeError(message) => message.clone(),
        mlua::Error::SyntaxError { message, .. } => message.clone(),
        mlua::Error::MemoryError(_) => {
            format!("the script used more than {} MB", MEMORY_LIMIT >> 20)
        }
        mlua::Error::WithContext { context, cause } => format!("{context}: {}", describe(cause)),
        other => node::short_error(other),
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum HandlerArg {
    None,
    Text(String),
    Bool(bool),
    Number(f64),
    Point(f32, f32),
}

#[derive(Debug, Clone, PartialEq)]
pub struct CanvasDrawing {
    pub commands: Vec<DrawCmd>,
    pub reads_pointer: bool,
}

pub struct Visual {
    lua: Lua,
    view: Function,
    handlers: Vec<Function>,
    randomseed: Function,
    seed: i64,
    deadline: Rc<Cell<Option<Instant>>>,
    logs: Rc<RefCell<Vec<String>>>,
    assets: Assets,
    kept: Table,
    text_scale: Rc<Cell<Option<f32>>>,
    /// Lays out again the diagrams already made; there once the script has made one on a phone.
    rescale: Rc<RefCell<Option<Function>>>,
}

const MAX_LOG_LINES: usize = 200;

impl Visual {
    pub fn load(source: &str, seed: u64) -> Result<Self, VisualError> {
        Self::load_keeping(source, seed, &[])
    }

    pub fn load_keeping(
        source: &str,
        seed: u64,
        kept: &[(String, Kept)],
    ) -> Result<Self, VisualError> {
        Self::load_for(source, seed, kept, None)
    }

    /// For a phone, whose text is `text_scale` times its design size: `ui.diagram` sizes its boxes
    /// by it, and keeps its arrows' labels off each other.
    pub fn load_at(
        source: &str,
        seed: u64,
        kept: &[(String, Kept)],
        text_scale: f32,
    ) -> Result<Self, VisualError> {
        Self::load_for(source, seed, kept, Some(text_scale))
    }

    fn load_for(
        source: &str,
        seed: u64,
        kept: &[(String, Kept)],
        text_scale: Option<f32>,
    ) -> Result<Self, VisualError> {
        if source.len() > MAX_SCRIPT_BYTES {
            return Err(VisualError::script(format!(
                "the script is over {} KB",
                MAX_SCRIPT_BYTES / 1024
            )));
        }
        let lua = Lua::new_with(
            StdLib::TABLE | StdLib::STRING | StdLib::MATH | StdLib::UTF8 | StdLib::BIT,
            LuaOptions::default(),
        )?;
        lua.set_memory_limit(MEMORY_LIMIT)?;

        let deadline: Rc<Cell<Option<Instant>>> = Rc::default();
        let ticks = Cell::new(0u32);
        let watched = deadline.clone();
        lua.set_interrupt(move |_| {
            let tick = ticks.get().wrapping_add(1);
            ticks.set(tick);
            if tick.is_multiple_of(256)
                && let Some(deadline) = watched.get()
                && Instant::now() > deadline
            {
                return Err(mlua::Error::RuntimeError(
                    "the script ran past its time budget (an endless loop, or too much work \
                     per render; precompute data at the top level)"
                        .into(),
                ));
            }
            Ok(VmState::Continue)
        });

        let globals = lua.globals();
        let logs: Rc<RefCell<Vec<String>>> = Rc::default();
        let sink = logs.clone();
        globals.set(
            "print",
            lua.create_function(move |_, args: mlua::Variadic<Value>| {
                let mut logs = sink.borrow_mut();
                if logs.len() < MAX_LOG_LINES {
                    let line: Vec<String> = args.iter().map(node::value_text).collect();
                    logs.push(line.join("\t"));
                }
                Ok(())
            })?,
        )?;
        let text_scale = Rc::new(Cell::new(text_scale));
        let rescale: Rc<RefCell<Option<Function>>> = Rc::default();
        let (scale_now, rescaled) = (text_scale.clone(), rescale.clone());
        let load_diagram = lua.create_function(move |lua, ui: Table| {
            let (diagram, rescale): (Function, Option<Function>) = lua
                .load(include_str!("diagram.luau"))
                .set_name("=ui.diagram")
                .set_mode(mlua::chunk::ChunkMode::Text)
                .call((ui, scale_now.get()))?;
            *rescaled.borrow_mut() = rescale;
            Ok(diagram)
        })?;
        let (ui, kept_tables, stored): (Table, Table, Table) = lua
            .load(include_str!("prelude.luau"))
            .set_name("=ui")
            .set_mode(mlua::chunk::ChunkMode::Text)
            .call(load_diagram)?;
        for (name, value) in kept {
            stored.raw_set(name.as_str(), kept_value(&lua, value)?)?;
        }
        ui.set(
            "fmt",
            lua.create_function(|_, (value, options): (f64, Option<Table>)| {
                let mut format = NumberFormat::default();
                if let Some(o) = options {
                    format.prefix = o.get::<Option<String>>("prefix")?.unwrap_or_default();
                    format.unit = o.get::<Option<String>>("unit")?.unwrap_or_default();
                    format.decimals = o
                        .get::<Option<f64>>("decimals")?
                        .map(|d| d.clamp(0.0, 6.0) as u8);
                }
                Ok(format.format(value))
            })?,
        )?;
        ui.set(
            "ticks",
            lua.create_function(|_, (lo, hi, count): (f64, f64, Option<usize>)| {
                Ok(nice_ticks(lo, hi, count.unwrap_or(5)))
            })?,
        )?;
        globals.set("ui", ui)?;
        let math: Table = globals.get("math")?;
        let randomseed: Function = math.get("randomseed")?;
        lua.sandbox(true)?;

        let seed = (seed & 0x7fff_ffff) as i64;
        let visual_deadline = deadline.clone();
        let call = |f: &dyn Fn() -> mlua::Result<Value>| {
            visual_deadline.set(Some(Instant::now() + CALL_BUDGET));
            let result = f();
            visual_deadline.set(None);
            result
        };
        randomseed.call::<()>(seed)?;
        let returned = call(&|| lua.load(source).set_name("=visual").set_mode(mlua::chunk::ChunkMode::Text).eval::<Value>())?;
        let view = match returned {
            Value::Function(view) => view,
            Value::Table(tree) => lua.create_function(move |_, ()| Ok(tree.clone()))?,
            Value::Nil => {
                return Err(VisualError::script(
                    "the script must end with `return function() return ui.column { ... } end` \
                     (or return a node)",
                ));
            }
            other => {
                return Err(VisualError::script(format!(
                    "the script returned a {}; return a view function or a ui node",
                    other.type_name()
                )));
            }
        };
        Ok(Self {
            lua,
            view,
            handlers: Vec::new(),
            randomseed,
            seed,
            deadline,
            logs,
            assets: Assets::default(),
            kept: kept_tables,
            text_scale,
            rescale,
        })
    }

    /// The host's text changed size: diagrams are drawn for it from the next render, the script's
    /// state as it was.
    pub fn set_text_scale(&mut self, text_scale: f32) -> Result<(), VisualError> {
        self.text_scale.set(Some(text_scale));
        let rescale = self.rescale.borrow().clone();
        match rescale {
            Some(rescale) => self.budgeted(CALL_BUDGET, || rescale.call::<()>(text_scale)),
            None => Ok(()),
        }
    }

    pub fn with_assets(mut self, assets: Assets) -> Self {
        self.assets = assets;
        self
    }

    pub fn assets(&self) -> &Assets {
        &self.assets
    }

    fn budgeted<R>(
        &self,
        budget: Duration,
        f: impl FnOnce() -> mlua::Result<R>,
    ) -> Result<R, VisualError> {
        self.randomseed.call::<()>(self.seed)?;
        self.deadline.set(Some(Instant::now() + budget));
        let result = f();
        self.deadline.set(None);
        Ok(result?)
    }

    pub fn render(&mut self) -> Result<Node, VisualError> {
        let value = self.budgeted(CALL_BUDGET, || self.view.call::<Value>(()))?;
        let mut parser = node::Parser::new();
        let deadline = Instant::now() + CALL_BUDGET;
        self.deadline.set(Some(deadline));
        let tree = parser.root(value);
        self.deadline.set(None);
        let tree = tree?;
        self.handlers = parser.handlers;
        Ok(tree)
    }

    fn handler(&self, id: HandlerId) -> Result<&Function, VisualError> {
        self.handlers
            .get(id.0 as usize)
            .ok_or_else(|| VisualError::script("stale handler"))
    }

    pub fn call(&mut self, id: HandlerId, arg: HandlerArg) -> Result<(), VisualError> {
        let handler = self.handler(id)?.clone();
        self.budgeted(CALL_BUDGET, || match arg {
            HandlerArg::None => handler.call::<()>(()),
            HandlerArg::Text(text) => handler.call::<()>(text),
            HandlerArg::Bool(b) => handler.call::<()>(b),
            HandlerArg::Number(n) => handler.call::<()>(n),
            HandlerArg::Point(x, y) => handler.call::<()>((x, y)),
        })
    }

    pub fn draw_canvas(
        &mut self,
        id: HandlerId,
        width: f32,
        height: f32,
        time: f64,
        pointer: Option<Pointer>,
    ) -> Result<Vec<DrawCmd>, VisualError> {
        Ok(self
            .draw_canvas_traced(id, width, height, time, pointer)?
            .commands)
    }

    pub fn draw_canvas_traced(
        &mut self,
        id: HandlerId,
        width: f32,
        height: f32,
        time: f64,
        pointer: Option<Pointer>,
    ) -> Result<CanvasDrawing, VisualError> {
        let draw = self.handler(id)?.clone();
        let graphics = self
            .lua
            .create_userdata(draw::Graphics::new(width, height, time, pointer))?;
        self.budgeted(DRAW_BUDGET, || {
            draw.call::<()>((&graphics, width, height, time))
        })?;
        let graphics = graphics.take::<draw::Graphics>()?;
        Ok(CanvasDrawing {
            reads_pointer: graphics.read_pointer.get(),
            commands: graphics.commands,
        })
    }

    pub fn draw_scene(&mut self, id: HandlerId, time: f64) -> Result<Scene, VisualError> {
        let draw = self.handler(id)?.clone();
        let scene = self
            .lua
            .create_userdata(Scene::with_assets(time, self.assets.clone()))?;
        self.budgeted(DRAW_BUDGET, || draw.call::<()>((&scene, time)))?;
        Ok(scene.take::<Scene>()?)
    }

    pub fn logs(&self) -> Vec<String> {
        self.logs.borrow().clone()
    }

    /// Keys sorted, so the same state is the same text.
    pub fn kept_json(&self) -> Result<Option<String>, VisualError> {
        let mut names = Vec::new();
        for pair in self.kept.pairs::<String, Value>() {
            names.push(pair?);
        }
        if names.is_empty() {
            return Ok(None);
        }
        names.sort_by(|a, b| a.0.cmp(&b.0));
        let mut out = String::from("{");
        for (ix, (name, value)) in names.iter().enumerate() {
            if ix > 0 {
                out.push(',');
            }
            json_string(name, &mut out);
            out.push(':');
            json_value(value, 0, &mut out)
                .map_err(|why| VisualError::script(format!("ui.keep(\"{name}\") {why}")))?;
        }
        out.push('}');
        Ok(Some(out))
    }
}

fn kept_value(lua: &Lua, value: &Kept) -> mlua::Result<Value> {
    Ok(match value {
        Kept::Bool(b) => Value::Boolean(*b),
        Kept::Number(n) => Value::Number(*n),
        Kept::Text(t) => Value::String(lua.create_string(t)?),
        Kept::List(items) => {
            let table = lua.create_table()?;
            for (ix, item) in items.iter().enumerate() {
                table.raw_set(ix + 1, kept_value(lua, item)?)?;
            }
            Value::Table(table)
        }
        Kept::Map(fields) => {
            let table = lua.create_table()?;
            for (key, item) in fields {
                table.raw_set(key.as_str(), kept_value(lua, item)?)?;
            }
            Value::Table(table)
        }
    })
}

fn json_string(text: &str, out: &mut String) {
    out.push('"');
    for ch in text.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out.push('"');
}

/// Read raw and stopped at the caps, so a cycle or a huge table can't outrun the time budget.
fn json_value(value: &Value, depth: usize, out: &mut String) -> Result<(), String> {
    let too_much = || {
        format!(
            "holds over {} KB: keep choices and indexes, not copies of the data",
            MAX_KEPT_BYTES / 1024
        )
    };
    if out.len() > MAX_KEPT_BYTES {
        return Err(too_much());
    }
    match value {
        Value::Boolean(b) => out.push_str(if *b { "true" } else { "false" }),
        Value::Integer(n) => out.push_str(&n.to_string()),
        Value::Number(n) if n.is_finite() => out.push_str(&format!("{n}")),
        Value::Number(_) => return Err("holds a number JSON can't (nan or inf)".into()),
        Value::String(s) => json_string(&s.to_string_lossy(), out),
        Value::Table(table) => {
            if depth >= MAX_KEPT_DEPTH {
                return Err("nests too deeply (or holds itself)".into());
            }
            let mut pairs = Vec::new();
            for pair in table.pairs::<Value, Value>() {
                pairs.push(pair.map_err(|e| node::short_error(&e))?);
                if out.len() + pairs.len() > MAX_KEPT_BYTES {
                    return Err(too_much());
                }
            }
            let len = table.raw_len();
            let index = |k: &Value| match k {
                Value::Integer(i) => usize::try_from(*i).ok(),
                Value::Number(n) if n.fract() == 0.0 && *n >= 1.0 => Some(*n as usize),
                _ => None,
            };
            let list = pairs.len() == len
                && pairs
                    .iter()
                    .all(|(k, _)| index(k).is_some_and(|i| (1..=len).contains(&i)));
            if list && len > 0 {
                let mut items: Vec<(usize, &Value)> = pairs
                    .iter()
                    .map(|(k, v)| (index(k).unwrap_or(0), v))
                    .collect();
                items.sort_by_key(|(i, _)| *i);
                out.push('[');
                for (ix, (_, item)) in items.iter().enumerate() {
                    if ix > 0 {
                        out.push(',');
                    }
                    json_value(item, depth + 1, out)?;
                }
                out.push(']');
            } else {
                let mut fields = Vec::new();
                for (key, item) in &pairs {
                    let Value::String(key) = key else {
                        return Err("holds a table with keys that aren't names (keep lists \
                                    1..n, or tables keyed by strings)"
                            .into());
                    };
                    fields.push((key.to_string_lossy(), item));
                }
                fields.sort_by(|a, b| a.0.cmp(&b.0));
                out.push('{');
                for (ix, (key, item)) in fields.iter().enumerate() {
                    if ix > 0 {
                        out.push(',');
                    }
                    json_string(key, out);
                    out.push(':');
                    json_value(item, depth + 1, out)?;
                }
                out.push('}');
            }
        }
        other => {
            return Err(format!(
                "holds a {}: keep numbers, strings, booleans, and tables of them",
                other.type_name()
            ));
        }
    }
    if out.len() > MAX_KEPT_BYTES {
        return Err(too_much());
    }
    Ok(())
}

pub fn nice_ticks(lo: f64, hi: f64, count: usize) -> Vec<f64> {
    let (lo, hi) = if hi < lo { (hi, lo) } else { (lo, hi) };
    if !lo.is_finite() || !hi.is_finite() {
        return Vec::new();
    }
    if (hi - lo).abs() < f64::EPSILON {
        return vec![lo];
    }
    let raw = (hi - lo) / count.max(1) as f64;
    let magnitude = 10f64.powf(raw.log10().floor());
    let normalized = raw / magnitude;
    let step = magnitude
        * if normalized < 1.5 {
            1.0
        } else if normalized < 3.0 {
            2.0
        } else if normalized < 7.0 {
            5.0
        } else {
            10.0
        };
    let mut out = Vec::new();
    let mut v = (lo / step).ceil() * step;
    let digits = 10f64.powi((-step.log10().floor()).max(0.0) as i32);
    while v <= hi + step * 1e-9 && out.len() < 100 {
        out.push(((v / step).round() * step * digits).round() / digits);
        v += step;
    }
    out
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Report {
    pub nodes: usize,
    pub interactions: usize,
    pub logs: Vec<String>,
}

pub fn check(source: &str, seed: u64) -> Result<Report, VisualError> {
    check_with_assets(source, seed, Assets::default())
}

pub fn check_with_assets(source: &str, seed: u64, assets: Assets) -> Result<Report, VisualError> {
    let mut visual = Visual::load(source, seed)?.with_assets(assets);
    let tree = visual.render()?;
    let mut report = Report::default();
    exercise_draws(&mut visual, &tree, &mut report)?;
    visual.kept_json()?;

    let mut interactions = Vec::new();
    collect_interactions(&tree, &mut interactions);
    for (describe, path, slot, arg) in interactions.into_iter().take(24) {
        // Ids are per render; find the control again in the current tree.
        let current = visual.render()?;
        let Some(id) = handler_at(&current, &path, slot) else {
            continue;
        };
        visual
            .call(id, arg)
            .and_then(|()| {
                let tree = visual.render()?;
                exercise_draws(&mut visual, &tree, &mut Report::default())?;
                visual.kept_json().map(|_| ())
            })
            .map_err(|e| VisualError::script(format!("after {describe}: {}", e.message)))?;
        report.interactions += 1;
    }
    report.logs = visual.logs();
    Ok(report)
}

fn exercise_draws(
    visual: &mut Visual,
    node: &Node,
    report: &mut Report,
) -> Result<(), VisualError> {
    report.nodes += 1;
    match &node.kind {
        NodeKind::Canvas(canvas) => {
            let frames: &[f64] = if canvas.animate { &[0.0, 1.5] } else { &[0.0] };
            for time in frames {
                visual
                    .draw_canvas(
                        canvas.draw,
                        640.0,
                        canvas.height,
                        *time,
                        Some(Pointer {
                            x: 320.0,
                            y: canvas.height / 2.0,
                            down: false,
                        }),
                    )
                    .map_err(|e| VisualError::script(format!("in a canvas draw: {}", e.message)))?;
            }
        }
        NodeKind::Scene(scene) => {
            let drawn = visual
                .draw_scene(scene.draw, 0.0)
                .map_err(|e| VisualError::script(format!("in a scene draw: {}", e.message)))?;
            if drawn
                .project(
                    Camera {
                        yaw: scene.yaw,
                        pitch: scene.pitch,
                        zoom: scene.zoom,
                    },
                    640.0,
                    scene.height,
                )
                .prims
                .is_empty()
                && drawn.sprites().is_empty()
            {
                return Err(VisualError::script(
                    "a scene draw added no geometry (use s:box, s:sphere, s:surface, s:mesh, \
                     s:line, s:point, s:model, s:sprite)",
                ));
            }
            for texture in drawn.textures() {
                if let TextureData::Encoded(bytes) = &texture.data {
                    crate::image::dimensions(bytes).map_err(|e| {
                        VisualError::script(format!(
                            "in a scene draw: {}: {e}",
                            texture.key.trim_start_matches("asset:")
                        ))
                    })?;
                }
            }
        }
        NodeKind::Shader(shader) => {
            let names: Vec<String> = shader.inputs.iter().map(|(n, _)| n.clone()).collect();
            for (i, buffer) in shader.buffers.iter().enumerate() {
                crate::shader::validate(buffer, &names)
                    .map_err(|e| VisualError::script(format!("in shader buffer {}: {e}", i + 1)))?;
            }
            crate::shader::validate(&shader.code, &names).map_err(VisualError::script)?;
            for name in &shader.textures {
                visual
                    .assets
                    .require(name)
                    .and_then(|bytes| {
                        crate::image::dimensions(&bytes).map_err(|e| format!("'{name}': {e}"))
                    })
                    .map_err(|e| VisualError::script(format!("shader textures: {e}")))?;
            }
        }
        _ => {}
    }
    for child in children(node) {
        exercise_draws(visual, child, report)?;
    }
    Ok(())
}

pub fn children(node: &Node) -> Box<dyn Iterator<Item = &Node> + '_> {
    match &node.kind {
        NodeKind::Stack(stack) => Box::new(stack.children.iter()),
        NodeKind::Grid { children, .. } | NodeKind::Disclosure { children, .. } => {
            Box::new(children.iter())
        }
        NodeKind::Table(table) => Box::new(table.rows.iter().flatten()),
        _ => Box::new(std::iter::empty()),
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Slot {
    Main,
    Submit,
}

type Interaction = (String, Vec<usize>, Slot, HandlerArg);

fn collect_interactions(node: &Node, out: &mut Vec<Interaction>) {
    fn walk(node: &Node, path: &mut Vec<usize>, out: &mut Vec<Interaction>) {
        match &node.kind {
            NodeKind::Tabs { options, value, .. } => {
                for option in options.iter().filter(|o| *o != value) {
                    out.push((
                        format!("selecting tab '{option}'"),
                        path.clone(),
                        Slot::Main,
                        HandlerArg::Text(option.clone()),
                    ));
                }
                out.push((
                    format!("selecting tab '{value}'"),
                    path.clone(),
                    Slot::Main,
                    HandlerArg::Text(value.clone()),
                ));
            }
            NodeKind::Select { options, value, .. } => {
                for option in options.iter().filter(|o| o.value != *value) {
                    out.push((
                        format!("choosing '{}'", option.label),
                        path.clone(),
                        Slot::Main,
                        HandlerArg::Text(option.value.clone()),
                    ));
                }
                out.push((
                    format!("choosing '{value}'"),
                    path.clone(),
                    Slot::Main,
                    HandlerArg::Text(value.clone()),
                ));
            }
            NodeKind::Input(input) => {
                let name = input.label.as_deref().map_or("an input".into(), |l| format!("'{l}'"));
                if input.on_change.is_some() {
                    // Typing, then clearing it: a handler must take both.
                    for typed in ["12", ""] {
                        out.push((
                            format!("typing \"{typed}\" in {name}"),
                            path.clone(),
                            Slot::Main,
                            HandlerArg::Text(typed.into()),
                        ));
                    }
                }
                if input.on_submit.is_some() {
                    out.push((
                        format!("pressing Enter in {name}"),
                        path.clone(),
                        Slot::Submit,
                        HandlerArg::Text(if input.value.is_empty() {
                            "12".into()
                        } else {
                            input.value.clone()
                        }),
                    ));
                }
            }
            NodeKind::Disclosure { label, open, on_toggle: Some(_), .. } => {
                out.push((
                    format!("{} '{label}'", if *open { "closing" } else { "opening" }),
                    path.clone(),
                    Slot::Main,
                    HandlerArg::Bool(!open),
                ));
            }
            NodeKind::Toggle { label, value, .. } => {
                out.push((
                    format!("switching '{label}'"),
                    path.clone(),
                    Slot::Main,
                    HandlerArg::Bool(!value),
                ));
            }
            NodeKind::Slider {
                label, min, max, ..
            } => {
                let name = label.as_deref().unwrap_or("a slider");
                out.push((
                    format!("moving {name} to its maximum"),
                    path.clone(),
                    Slot::Main,
                    HandlerArg::Number(*max),
                ));
                out.push((
                    format!("moving {name} to its minimum"),
                    path.clone(),
                    Slot::Main,
                    HandlerArg::Number(*min),
                ));
            }
            NodeKind::Button { label, on_click: Some(_), .. } => {
                out.push((
                    format!("pressing '{label}'"),
                    path.clone(),
                    Slot::Main,
                    HandlerArg::None,
                ));
            }
            NodeKind::Stack(Stack {
                on_click: Some(_), ..
            }) => {
                out.push(("clicking a row".into(), path.clone(), Slot::Main, HandlerArg::None));
            }
            _ => {}
        }
        for (ix, child) in children(node).enumerate() {
            path.push(ix);
            walk(child, path, out);
            path.pop();
        }
    }
    walk(node, &mut Vec::new(), out);
}

fn handler_at(node: &Node, path: &[usize], slot: Slot) -> Option<HandlerId> {
    let mut node = node;
    for ix in path {
        node = children(node).nth(*ix)?;
    }
    match (&node.kind, slot) {
        (NodeKind::Input(input), Slot::Submit) => input.on_submit,
        (_, Slot::Submit) => None,
        (
            NodeKind::Tabs { on_change, .. }
            | NodeKind::Toggle { on_change, .. }
            | NodeKind::Slider { on_change, .. }
            | NodeKind::Select { on_change, .. },
            _,
        ) => Some(*on_change),
        (NodeKind::Input(input), _) => input.on_change,
        (NodeKind::Button { on_click, .. } | NodeKind::Stack(Stack { on_click, .. }), _) => {
            *on_click
        }
        (NodeKind::Disclosure { on_toggle, .. }, _) => *on_toggle,
        _ => None,
    }
}

pub fn seed_for(id: &str) -> u64 {
    id.bytes().fold(0xcbf2_9ce4_8422_2325u64, |hash, byte| {
        (hash ^ u64::from(byte)).wrapping_mul(0x0000_0100_0000_01b3)
    })
}

#[cfg(test)]
mod tests;