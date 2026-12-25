mod chart;
mod glyph;
mod held;
pub(crate) mod label;
mod layout;
mod paint;
pub(crate) mod palette;
mod quiz;
mod sheet;
mod store;

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use zeron_text::WidthCache;
use zeron_visual::{DrawCmd, HandlerArg, HandlerId, Node, Visual};

use crate::layout::style::Typography;
use crate::layout::{StyleDesc, TextSystem};
use held::{Held, Sent};
use layout::{Action, ActionArg, Body, Field, Laid, Sheet, SurfaceNode, SurfaceSpec};
use paint::{Face, Paint, TextCtx};
use palette::Palette;
use store::Stored;

#[derive(Debug, Clone, Copy, PartialEq, Default, uniffi::Record)]
pub struct Rgba {
    pub r: f32,
    pub g: f32,
    pub b: f32,
    pub a: f32,
}

#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct VisualRun {
    pub start: u32,
    pub len: u32,
    pub x: f32,
    pub baseline: f32,
    pub width: f32,
    pub style: u16,
    pub color: Rgba,
}

#[derive(Debug, Clone, PartialEq, uniffi::Enum)]
pub enum VisualShape {
    Rect {
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        radius: f32,
        color: Rgba,
    },
    Path {
        points: Vec<f32>,
        closed: bool,
        fill: Option<Rgba>,
        stroke: Option<Rgba>,
        line_width: f32,
        dash: Option<f32>,
    },
}

#[derive(Debug, Clone, PartialEq, Default, uniffi::Record)]
pub struct VisualPaint {
    pub text: String,
    pub runs: Vec<VisualRun>,
    pub shapes: Vec<VisualShape>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum SurfaceGesture {
    None,
    Tap,
    Drag,
    HorizontalDrag,
}

#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct VisualSurface {
    pub id: u64,
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
    pub gesture: SurfaceGesture,
}

#[derive(Debug, Clone, PartialEq, uniffi::Enum)]
pub enum ControlKind {
    Button {
        primary: bool,
    },
    Tab {
        selected: bool,
    },
    Toggle {
        on: bool,
    },
    Slider {
        value: f64,
        min: f64,
        max: f64,
        step: f64,
        fraction: f32,
        track_x: f32,
        track_w: f32,
        shown: String,
    },
    Link {
        url: String,
    },
    Tap,
    /// A quiz's option.
    Choice {
        chosen: bool,
    },
    Fold {
        open: bool,
    },
    /// A text field in the box drawn for it. Its `value` stands in for what is typed only when
    /// `revision` moves: the script's own change.
    Input {
        value: String,
        placeholder: String,
        text_size: f32,
        revision: u32,
    },
    Select {
        options: Vec<String>,
        selected: Option<u32>,
        shown: String,
    },
    /// Why a visual can't be shown: `message` is to copy, `reason` to read.
    Problem {
        message: String,
        reason: Option<String>,
    },
}

#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct VisualControl {
    pub id: u64,
    pub kind: ControlKind,
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
    pub label: String,
    pub enabled: bool,
}

/// A message the person's press sends: `VisualSession::sent` answers it.
#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct VisualMessage {
    pub id: u64,
    pub text: String,
}

/// What VoiceOver goes through: the painted texts, and the controls among them.
#[derive(Debug, Clone, PartialEq, uniffi::Enum)]
pub enum VisualReading {
    Text {
        text: String,
        x: f32,
        y: f32,
        w: f32,
        h: f32,
    },
    Control {
        id: u64,
    },
}

#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct VisualDisplay {
    pub revision: u64,
    pub width: f32,
    pub height: f32,
    pub dark: bool,
    pub paint: VisualPaint,
    pub surfaces: Vec<VisualSurface>,
    pub controls: Vec<VisualControl>,
    pub reading: Vec<VisualReading>,
    pub styles: Vec<StyleDesc>,
    /// The line shown while it is made: it breathes.
    pub building: bool,
    /// The field a send with nothing typed goes back to.
    pub focus: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct FrameImage {
    pub width: u32,
    pub height: u32,
    pub bgra: Vec<u8>,
}

#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct SurfaceFrame {
    pub surface: u64,
    pub image: Option<FrameImage>,
    pub paint: VisualPaint,
    pub styles: Vec<StyleDesc>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum PointerPhase {
    Down,
    Move,
    Up,
    Cancel,
}

#[uniffi::export(with_foreign)]
pub trait VisualListener: Send + Sync {
    fn display(&self, display: VisualDisplay);
    fn frame(&self, frame: SurfaceFrame);
    fn send(&self, message: VisualMessage);
}

/// The script of a reply's `visual` fence, as far as it is written.
#[derive(Clone)]
struct Written {
    source: Arc<str>,
    closed: bool,
    loads: bool,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    Sent,
    Fence,
    /// A `show_visual` call still running: its line, no script.
    Building,
}

pub(crate) struct VisualSlot {
    pub id: String,
    path: String,
    title: String,
    caption: Option<String>,
    kind: Kind,
    written: Mutex<Option<Written>>,
    measured: Mutex<Measured>,
    epoch: AtomicU64,
}

/// A chat visited again shows its visuals in the slots of the visit before, whose sessions may still be reading.
#[derive(Default)]
struct Measured {
    /// The session whose measure counts.
    writer: u64,
    size: Option<(f32, f32)>,
}

impl VisualSlot {
    pub fn new(id: &str, path: &str, title: &str, caption: Option<&str>) -> Arc<Self> {
        let title = if title.trim().is_empty() {
            "Visual"
        } else {
            title
        };
        Self::make(id, path, title, caption, Kind::Sent)
    }

    pub fn fence(id: &str) -> Arc<Self> {
        Self::make(id, "", "Visual", None, Kind::Fence)
    }

    pub fn building(id: &str, title: &str) -> Arc<Self> {
        let title = if title.trim().is_empty() {
            "visual"
        } else {
            title
        };
        Self::make(id, "", title, None, Kind::Building)
    }

    fn make(id: &str, path: &str, title: &str, caption: Option<&str>, kind: Kind) -> Arc<Self> {
        Arc::new(Self {
            id: id.to_owned(),
            path: path.to_owned(),
            title: title.to_owned(),
            caption: caption.map(str::to_owned),
            kind,
            written: Mutex::new(None),
            measured: Mutex::default(),
            epoch: AtomicU64::new(0),
        })
    }

    /// The script of a reply's `visual` fence so far. False when the fence has
    /// closed on a script that does not load: it stays code.
    pub fn write(&self, source: &str, closed: bool) -> bool {
        let mut written = self.written.lock().unwrap();
        if let Some(was) = written.as_ref()
            && *was.source == *source
            && was.closed == closed
        {
            return was.loads;
        }
        let loads = !closed || Visual::load(source, zeron_visual::seed_for(&self.id)).is_ok();
        *written = Some(Written {
            source: Arc::from(source),
            closed,
            loads,
        });
        loads
    }

    fn written(&self) -> Option<Written> {
        self.written.lock().unwrap().clone()
    }

    pub fn height(&self) -> Option<f32> {
        self.snapshot().1
    }

    pub fn snapshot(&self) -> (u64, Option<f32>) {
        let measured = self.measured.lock().unwrap();
        (
            self.epoch.load(Ordering::Relaxed),
            measured.size.map(|(_, h)| h),
        )
    }

    fn measured_at(&self, width: f32) -> bool {
        let measured = self.measured.lock().unwrap();
        measured.size.is_some_and(|(w, _)| w == width)
    }

    /// From here on only who holds this number may set the height.
    fn hand_over(&self) -> u64 {
        let mut measured = self.measured.lock().unwrap();
        measured.writer += 1;
        measured.writer
    }

    fn retire(&self, writer: u64) {
        let mut measured = self.measured.lock().unwrap();
        if measured.writer == writer {
            measured.writer += 1;
        }
    }

    fn set(&self, writer: u64, width: f32, height: f32) -> bool {
        let mut measured = self.measured.lock().unwrap();
        let same = |(w, h): (f32, f32)| w == width && (h - height).abs() < 0.01;
        if measured.writer != writer || measured.size.is_some_and(same) {
            return false;
        }
        let changed = measured
            .size
            .is_none_or(|(_, h)| (h - height).abs() >= 0.01);
        measured.size = Some((width, height));
        if changed {
            self.epoch.fetch_add(1, Ordering::Relaxed);
        }
        changed
    }
}

type Fetch = Arc<dyn Fn(&str) -> Option<Vec<u8>> + Send + Sync>;

#[derive(Clone)]
struct Source {
    fetch: Fetch,
    pixel_scale: f32,
    /// Where visuals keep their state; nowhere in a test.
    store: Option<PathBuf>,
}

pub(crate) struct VisualHub {
    text: Arc<TextSystem>,
    closed: std::sync::atomic::AtomicBool,
    source: Mutex<Option<Source>>,
    sessions: Mutex<HashMap<String, Arc<VisualSession>>>,
    changed: Arc<dyn Fn(u64) + Send + Sync>,
    menus: std::sync::atomic::AtomicBool,
}

impl VisualHub {
    pub fn new(text: Arc<TextSystem>, changed: Arc<dyn Fn(u64) + Send + Sync>) -> Self {
        Self {
            text,
            closed: std::sync::atomic::AtomicBool::new(false),
            source: Mutex::new(None),
            sessions: Mutex::new(HashMap::new()),
            changed,
            menus: std::sync::atomic::AtomicBool::new(false),
        }
    }

    pub fn set_menus(&self, menus: bool) {
        self.menus.store(menus, Ordering::Relaxed);
    }

    pub fn set_source(&self, client: zeron_client::Client, device: String, pixel_scale: f32) {
        let store = Some(client.config().data_dir.join("visuals"));
        let fetch: Fetch = Arc::new(move |path: &str| {
            let (client, device, path) = (client.clone(), device.clone(), path.to_owned());
            block_on(zeron_client::runtime::run(async move {
                client.read_attachment(&device, &path).await
            }))
            .ok()
            .map(|bytes| bytes.as_ref().clone())
        });
        *self.source.lock().unwrap() = Some(Source {
            fetch,
            pixel_scale,
            store,
        });
    }

    #[cfg(test)]
    pub(crate) fn set_fetch(&self, fetch: Fetch, pixel_scale: f32) {
        *self.source.lock().unwrap() = Some(Source {
            fetch,
            pixel_scale,
            store: None,
        });
    }

    pub fn ensure(&self, slot: &Arc<VisualSlot>, row_key: u64, width: f32, text_scale: f32) {
        if self.closed.load(Ordering::Acquire) {
            return;
        }
        let Some(source) = self.source.lock().unwrap().clone() else {
            return;
        };
        let session = self
            .sessions
            .lock()
            .unwrap()
            .entry(slot.id.clone())
            .or_insert_with(|| {
                // The next view of a chat knows the height already: without this the row stays as it was drawn before it had a visual.
                slot.epoch.fetch_add(1, Ordering::Relaxed);
                VisualSession::spawn(
                    &self.text,
                    slot.clone(),
                    row_key,
                    source,
                    self.changed.clone(),
                    self.menus.load(Ordering::Relaxed),
                )
            })
            .clone();
        session.send(Cmd::Layout {
            width,
            scale: text_scale,
        });
        if slot.written().is_some() {
            session.send(Cmd::Written);
        }
    }

    pub fn session(&self, id: &str) -> Option<Arc<VisualSession>> {
        self.sessions.lock().unwrap().get(id).cloned()
    }

    pub fn shutdown(&self) {
        self.closed.store(true, Ordering::Release);
        for (_, session) in self.sessions.lock().unwrap().drain() {
            session.slot.retire(session.writer);
            session.send(Cmd::Shutdown);
        }
    }
}

impl Drop for VisualHub {
    fn drop(&mut self) {
        self.shutdown();
    }
}

enum Cmd {
    Layout {
        width: f32,
        scale: f32,
    },
    Attach {
        listener: Arc<dyn VisualListener>,
        dark: bool,
        reduce_motion: bool,
    },
    Detach,
    Appearance {
        dark: bool,
    },
    Written,
    Pointer {
        surface: u64,
        phase: PointerPhase,
        x: f32,
        y: f32,
    },
    Activate {
        control: u64,
    },
    Slide {
        control: u64,
        fraction: f32,
    },
    Choose {
        control: u64,
        index: u32,
    },
    Type {
        control: u64,
        text: String,
    },
    Submit {
        control: u64,
    },
    CanSend(bool),
    Sent {
        message: u64,
        taken: bool,
    },
    Shutdown,
}

#[derive(uniffi::Object)]
pub struct VisualSession {
    tx: Mutex<Sender<Cmd>>,
    slot: Arc<VisualSlot>,
    writer: u64,
}

impl VisualSession {
    fn spawn(
        text: &Arc<TextSystem>,
        slot: Arc<VisualSlot>,
        row_key: u64,
        source: Source,
        changed: Arc<dyn Fn(u64) + Send + Sync>,
        menus: bool,
    ) -> Arc<Self> {
        let (tx, rx) = mpsc::channel();
        let writer = slot.hand_over();
        let (text, shown) = (text.clone(), slot.clone());
        std::thread::Builder::new()
            .name("zeron-visual".into())
            .spawn(move || {
                let mut worker = Worker::new(&text, rx, shown, row_key, source, changed);
                worker.writer = writer;
                worker.held.menus = menus;
                worker.run()
            })
            .expect("spawn visual thread");
        Arc::new(Self {
            tx: Mutex::new(tx),
            slot,
            writer,
        })
    }

    fn send(&self, cmd: Cmd) {
        let _ = self.tx.lock().unwrap().send(cmd);
    }
}

#[uniffi::export]
impl VisualSession {
    pub fn attach(&self, listener: Arc<dyn VisualListener>, dark: bool, reduce_motion: bool) {
        self.send(Cmd::Attach {
            listener,
            dark,
            reduce_motion,
        });
    }

    pub fn detach(&self) {
        self.send(Cmd::Detach);
    }

    pub fn set_appearance(&self, dark: bool) {
        self.send(Cmd::Appearance { dark });
    }

    pub fn pointer(&self, surface: u64, phase: PointerPhase, x: f32, y: f32) {
        self.send(Cmd::Pointer {
            surface,
            phase,
            x,
            y,
        });
    }

    pub fn activate(&self, control: u64) {
        self.send(Cmd::Activate { control });
    }

    pub fn slide(&self, control: u64, fraction: f32) {
        self.send(Cmd::Slide { control, fraction });
    }

    pub fn choose(&self, control: u64, index: u32) {
        self.send(Cmd::Choose { control, index });
    }

    pub fn type_text(&self, control: u64, text: String) {
        self.send(Cmd::Type { control, text });
    }

    pub fn submit(&self, control: u64) {
        self.send(Cmd::Submit { control });
    }

    /// Whether this chat takes a message from it; without it what sends is drawn off.
    pub fn set_can_send(&self, can: bool) {
        self.send(Cmd::CanSend(can));
    }

    /// Whether the chat took the message `VisualListener::send` gave.
    pub fn sent(&self, message: u64, taken: bool) {
        self.send(Cmd::Sent { message, taken });
    }

    pub fn title(&self) -> String {
        self.slot.title.clone()
    }
}

const FRAME: Duration = Duration::from_micros(16_667);
const MAX_GPU_SCALE: f32 = 2.0;

enum Load {
    Loading,
    Ready,
    Failed(String),
}

#[derive(Clone)]
struct Script {
    source: Arc<str>,
    assets: zeron_visual::Assets,
}

struct Orbit {
    yaw: f32,
    pitch: f32,
    spin_epoch: Instant,
    drag: Option<([f32; 2], f32, f32)>,
}

impl Orbit {
    fn yaw(&self, spin: f32) -> f32 {
        match self.drag {
            Some(_) => self.yaw,
            None => self.yaw + spin * self.spin_epoch.elapsed().as_secs_f32(),
        }
    }
}

struct SurfaceState {
    spec: SurfaceSpec,
    dirty: bool,
    pointer: Option<[f32; 2]>,
    down: bool,
    press: Option<[f32; 2]>,
    moved: bool,
    reads_pointer: bool,
    orbit: Option<Orbit>,
    shader: Option<zeron_visual_gpu::ShaderState>,
    scene_gpu: Option<zeron_visual_gpu::SceneState>,
    shader_frame: u32,
    shader_time: f64,
    scene: Option<(u64, zeron_visual::Scene)>,
    hints: Vec<([f32; 2], f32, String)>,
    hint: Option<String>,
    hover: chart::Hover,
}

impl SurfaceState {
    fn new(spec: SurfaceSpec) -> Self {
        let orbit = match &spec.node {
            SurfaceNode::Scene(s) => Some((s.yaw, s.pitch)),
            SurfaceNode::Shader(s) => Some((s.yaw, s.pitch)),
            _ => None,
        }
        .map(|(yaw, pitch)| Orbit {
            yaw,
            pitch,
            spin_epoch: Instant::now(),
            drag: None,
        });
        Self {
            spec,
            dirty: true,
            pointer: None,
            down: false,
            press: None,
            moved: false,
            reads_pointer: false,
            orbit,
            shader: None,
            scene_gpu: None,
            shader_frame: 0,
            shader_time: 0.0,
            scene: None,
            hints: Vec::new(),
            hint: None,
            hover: chart::Hover::default(),
        }
    }
}

struct Worker {
    rx: Receiver<Cmd>,
    slot: Arc<VisualSlot>,
    writer: u64,
    row_key: u64,
    changed: Arc<dyn Fn(u64) + Send + Sync>,
    source: Source,
    typo: Typography,
    cache: WidthCache,
    load: Load,
    visual: Option<Visual>,
    tree: Option<Node>,
    generation: u64,
    error: Option<String>,
    width: f32,
    scale: f32,
    palette: Palette,
    reduce_motion: bool,
    laid: Laid,
    revision: u64,
    display_dirty: bool,
    listener: Option<Arc<dyn VisualListener>>,
    surfaces: HashMap<u64, SurfaceState>,
    started: Instant,
    last_frame: Instant,
    retry: Option<(Instant, u32)>,
    /// The fence script last tried, and whether its fence had closed.
    wrote: Option<(Arc<str>, bool)>,
    script: Option<Script>,
    held: Held,
    stored: Stored,
    sending: Vec<(u64, Sent)>,
    messages: u64,
    focus: Option<u64>,
}

impl Worker {
    fn new(
        text: &TextSystem,
        rx: Receiver<Cmd>,
        slot: Arc<VisualSlot>,
        row_key: u64,
        source: Source,
        changed: Arc<dyn Fn(u64) + Send + Sync>,
    ) -> Self {
        let stored = Stored::read(source.store.as_deref(), &slot.id);
        let mut held = Held::default();
        held.restore(&stored.app);
        Self {
            rx,
            slot,
            writer: 0,
            row_key,
            changed,
            source,
            typo: crate::layout::typography(text),
            cache: WidthCache::new(),
            load: Load::Loading,
            visual: None,
            tree: None,
            generation: 0,
            error: None,
            width: 0.0,
            scale: 1.0,
            palette: Palette::new(false),
            reduce_motion: false,
            laid: Laid::default(),
            revision: 0,
            display_dirty: false,
            listener: None,
            surfaces: HashMap::new(),
            started: Instant::now(),
            last_frame: Instant::now(),
            retry: None,
            wrote: None,
            script: None,
            held,
            stored,
            sending: Vec::new(),
            messages: 0,
            focus: None,
        }
    }

    fn run(mut self) {
        let queued: Vec<Cmd> = self.rx.try_iter().collect();
        if !self.drain(queued) {
            return;
        }
        self.relayout();
        self.load();
        self.relayout();
        loop {
            if self.retry.is_some_and(|(at, _)| Instant::now() >= at) {
                self.load();
                self.relayout();
            }
            self.publish();
            let first = match self.next_frame() {
                Some(wait) => match self.rx.recv_timeout(wait) {
                    Ok(cmd) => Some(cmd),
                    Err(RecvTimeoutError::Timeout) => None,
                    Err(RecvTimeoutError::Disconnected) => return,
                },
                None => match self.rx.recv() {
                    Ok(cmd) => Some(cmd),
                    Err(_) => return,
                },
            };
            let cmds: Vec<Cmd> = first.into_iter().chain(self.rx.try_iter()).collect();
            if !self.drain(cmds) {
                return;
            }
        }
    }

    fn drain(&mut self, cmds: Vec<Cmd>) -> bool {
        let mut relayout = false;
        let mut written = false;
        // A fence still being written draws, and takes no touches: its script starts over as it grows.
        let inert = matches!(self.wrote, Some((_, false)));
        for cmd in cmds {
            match cmd {
                Cmd::Shutdown => return false,
                Cmd::Written => written = true,
                Cmd::Pointer { .. }
                | Cmd::Activate { .. }
                | Cmd::Slide { .. }
                | Cmd::Choose { .. }
                | Cmd::Type { .. }
                | Cmd::Submit { .. }
                    if inert => {}
                Cmd::Layout { width, scale } => {
                    if (width - self.width).abs() > 0.01
                        || (scale - self.scale).abs() > f32::EPSILON
                    {
                        if (scale - self.typo.scale).abs() > f32::EPSILON {
                            self.typo.scale = scale;
                            self.cache = WidthCache::new();
                        }
                        let rescaled = (scale - self.scale).abs() > f32::EPSILON;
                        self.width = width;
                        self.scale = scale;
                        if rescaled && let Some(visual) = self.visual.as_mut() {
                            match visual.set_text_scale(scale) {
                                Ok(()) => self.rerender(),
                                Err(error) => self.error = Some(error.message),
                            }
                        }
                        relayout = true;
                    }
                }
                Cmd::Attach {
                    listener,
                    dark,
                    reduce_motion,
                } => {
                    self.listener = Some(listener);
                    self.reduce_motion = reduce_motion;
                    if self.palette.dark != dark {
                        self.palette = Palette::new(dark);
                        relayout = true;
                    }
                    self.display_dirty = true;
                    for state in self.surfaces.values_mut() {
                        state.dirty = true;
                    }
                }
                Cmd::Detach => {
                    self.listener = None;
                }
                Cmd::Appearance { dark } => {
                    if self.palette.dark != dark {
                        self.palette = Palette::new(dark);
                        relayout = true;
                    }
                }
                Cmd::Pointer {
                    surface,
                    phase,
                    x,
                    y,
                } => {
                    if self.pointer(surface, phase, [x, y]) {
                        self.relayout();
                    }
                }
                Cmd::Activate { control } => {
                    if self.activate(control) {
                        self.relayout();
                    }
                }
                Cmd::Slide { control, fraction } => {
                    if self.slide(control, fraction) {
                        self.relayout();
                    }
                }
                Cmd::Choose { control, index } => {
                    if let Some(Action::Choose(handler, values)) = self.action(control)
                        && let Some(value) = values.get(index as usize)
                    {
                        self.dispatch(handler, HandlerArg::Text(value.clone()));
                        self.relayout();
                    }
                }
                Cmd::Type { control, text } => {
                    if let Some(Action::Field(field)) = self.action(control) {
                        self.held.type_in(&field.key, text.clone());
                        if let Some(handler) = field.on_change {
                            self.dispatch(handler, HandlerArg::Text(text));
                            self.relayout();
                        }
                    }
                }
                Cmd::Submit { control } => {
                    if let Some(Action::Field(field)) = self.action(control) {
                        self.submit(control, field);
                        self.relayout();
                    }
                }
                Cmd::CanSend(can) => {
                    if self.held.can_send != can {
                        self.held.can_send = can;
                        relayout = true;
                    }
                }
                Cmd::Sent { message, taken } => {
                    let at = self.sending.iter().position(|(id, _)| *id == message);
                    if let Some((_, sent)) = at.map(|at| self.sending.remove(at))
                        && taken
                    {
                        self.held.settle(sent);
                        self.save();
                        self.relayout();
                    }
                }
            }
        }
        if written && self.load_written() {
            relayout = true;
        }
        if relayout {
            self.relayout();
        }
        true
    }

    fn fetch(&self, path: String) -> Option<Vec<u8>> {
        (self.source.fetch)(&path)
    }

    fn load_written(&mut self) -> bool {
        let Some(written) = self.slot.written() else {
            return false;
        };
        if self.wrote.as_ref().is_some_and(|(source, closed)| {
            Arc::ptr_eq(source, &written.source) && *closed == written.closed
        }) {
            return false;
        }
        self.wrote = Some((written.source.clone(), written.closed));
        if written.closed {
            self.script = Some(Script {
                source: written.source,
                assets: Default::default(),
            });
            self.start();
            return true;
        }
        let seed = zeron_visual::seed_for(&self.slot.id);
        let Some((visual, _)) = Visual::load_partial_at(&written.source, seed, self.scale) else {
            return false;
        };
        self.visual = Some(visual);
        self.load = Load::Ready;
        self.error = None;
        // Another script: what the last one's scenes and shaders held is not this one's.
        self.surfaces.clear();
        self.rerender();
        true
    }

    /// Runs the script from its top, with what it keeps.
    fn start(&mut self) {
        let Some(script) = self.script.clone() else {
            return;
        };
        self.surfaces.clear();
        self.error = None;
        let seed = zeron_visual::seed_for(&self.slot.id);
        match Visual::load_at(&script.source, seed, &self.stored.keep, self.scale) {
            Ok(visual) => {
                self.visual = Some(visual.with_assets(script.assets));
                self.load = Load::Ready;
                self.rerender();
            }
            Err(error) => {
                self.visual = None;
                self.tree = None;
                self.load = Load::Failed(error.message);
            }
        }
    }

    fn reset(&mut self) {
        self.held.reset();
        self.stored = Stored::default();
        self.stored
            .write(self.source.store.as_deref(), &self.slot.id);
        self.sending.clear();
        self.start();
    }

    fn save(&mut self) {
        let app = self.held.app();
        if app != self.stored.app {
            self.stored.app = app;
            self.stored
                .write(self.source.store.as_deref(), &self.slot.id);
        }
    }

    fn keep(&mut self) {
        let Some(visual) = self.visual.as_ref() else {
            return;
        };
        match visual.kept_json() {
            Ok(json) => {
                if self.stored.keep(json) {
                    self.stored
                        .write(self.source.store.as_deref(), &self.slot.id);
                }
            }
            Err(error) => self.error = Some(error.message),
        }
    }

    fn send_message(&mut self, text: &str, sent: Sent) {
        if !self.held.can_send || self.sending.iter().any(|(_, going)| *going == sent) {
            return;
        }
        let Some(listener) = self.listener.clone() else {
            return;
        };
        self.messages += 1;
        self.sending.push((self.messages, sent));
        listener.send(VisualMessage {
            id: self.messages,
            text: label::labelled(text, &self.slot.title),
        });
    }

    /// The field's Return, or the button beside it.
    fn submit(&mut self, control: u64, field: Field) {
        let typed = self.held.text(&field.key).to_owned();
        if let Some(handler) = field.on_submit {
            self.dispatch(handler, HandlerArg::Text(typed.clone()));
        }
        let Some((before, sent)) = field.send else {
            return;
        };
        let words = typed.trim();
        if words.is_empty() {
            self.focus = Some(control);
        } else {
            self.send_message(&format!("{before}{words}"), sent);
        }
    }

    fn load(&mut self) {
        if self.slot.kind == Kind::Building {
            return;
        }
        if self.slot.written().is_some() {
            self.load_written();
            return;
        }
        let path = self.slot.path.clone();
        let Some(script) = self
            .fetch(path.clone())
            .and_then(|b| String::from_utf8(b).ok())
        else {
            let tries = self.retry.map_or(0, |(_, tries)| tries) + 1;
            let wait = Duration::from_secs([2, 5, 15, 30][(tries as usize - 1).min(3)]);
            self.retry = Some((Instant::now() + wait, tries));
            self.load = Load::Failed("Its file couldn't be read from its computer.".into());
            return;
        };
        self.retry = None;
        let mut files = HashMap::new();
        if let Some(stem) = path.strip_suffix("-visual.luau")
            && let Some(names) = self
                .fetch(format!("{stem}-assets.json"))
                .and_then(|bytes| serde_json::from_slice::<Vec<String>>(&bytes).ok())
        {
            for name in names
                .into_iter()
                .filter(|name| zeron_visual::assets::valid_name(name))
                .take(zeron_visual::assets::MAX_ASSETS)
            {
                if let Some(bytes) = self.fetch(format!("{stem}-asset-{name}")) {
                    files.insert(name, Arc::<[u8]>::from(bytes));
                }
            }
        }
        self.script = Some(Script {
            source: Arc::from(script),
            assets: zeron_visual::Assets::new(files),
        });
        self.start();
    }

    fn rerender(&mut self) {
        let Some(visual) = self.visual.as_mut() else {
            return;
        };
        match visual.render() {
            Ok(tree) => {
                self.tree = Some(tree);
                self.generation += 1;
                self.error = None;
            }
            Err(error) => self.error = Some(error.message),
        }
    }

    fn dispatch(&mut self, handler: HandlerId, arg: HandlerArg) -> bool {
        let Some(visual) = self.visual.as_mut() else {
            return false;
        };
        match visual.call(handler, arg) {
            Ok(()) => {
                self.rerender();
                self.keep();
            }
            Err(error) => self.error = Some(error.message),
        }
        true
    }

    fn building(&self) -> bool {
        self.slot.kind != Kind::Sent && matches!(self.load, Load::Loading)
    }

    fn relayout(&mut self) {
        if self.width <= 0.0 {
            return;
        }
        let building = self.building();
        let mut ctx = TextCtx {
            typo: &mut self.typo,
            cache: &mut self.cache,
        };
        let laid = if building {
            layout::lay_out_line(
                &mut ctx,
                &match self.slot.kind {
                    Kind::Building => format!("Building {}…", self.slot.title),
                    _ => "Building visual…".to_owned(),
                },
                self.palette.faint,
                self.width,
            )
        } else {
            let writing = matches!(self.wrote, Some((_, false)));
            let (body, stopped) = match (&self.load, &self.tree) {
                (Load::Failed(why), _) => (Body::Failed(why), None),
                (Load::Ready, Some(tree)) => (Body::Tree(tree), self.error.as_deref()),
                (Load::Ready, None) => (
                    Body::Failed(self.error.as_deref().unwrap_or_default()),
                    None,
                ),
                (Load::Loading, _) => (Body::Loading, None),
            };
            let sent = self.slot.kind == Kind::Sent;
            let sheet = Sheet {
                title: sent.then_some(self.slot.title.as_str()),
                caption: self.slot.caption.as_deref(),
                reset: !writing && matches!(body, Body::Tree(tree) if layout::has_control(tree)),
                body,
                stopped,
            };
            layout::lay_out_sheet(&mut ctx, &self.palette, &mut self.held, &sheet, self.width)
        };
        let mut surfaces = HashMap::with_capacity(laid.surfaces.len());
        for spec in &laid.surfaces {
            let state = match self.surfaces.remove(&spec.id) {
                Some(mut state) => {
                    if state.spec != *spec {
                        state.spec = spec.clone();
                        state.dirty = true;
                    }
                    state
                }
                None => SurfaceState::new(spec.clone()),
            };
            surfaces.insert(spec.id, state);
        }
        for state in surfaces.values_mut() {
            state.dirty = true;
        }
        self.surfaces = surfaces;
        let height = laid.height.ceil();
        self.laid = laid;
        self.display_dirty = true;
        // A visual seen before keeps its height while it is read again: the text below stays where it is.
        if !building && matches!(self.load, Load::Loading) && self.slot.measured_at(self.width) {
            return;
        }
        if self.slot.set(self.writer, self.width, height) {
            (self.changed)(self.row_key);
        }
    }

    fn display(&self) -> VisualDisplay {
        VisualDisplay {
            revision: self.revision,
            width: self.width,
            height: self.laid.height.ceil(),
            building: self.building(),
            focus: self.focus,
            dark: self.palette.dark,
            paint: self.laid.paint.snapshot(),
            surfaces: self
                .laid
                .surfaces
                .iter()
                .map(|spec| {
                    let reads = self.surfaces.get(&spec.id).is_some_and(|s| s.reads_pointer);
                    VisualSurface {
                        id: spec.id,
                        x: spec.rect[0],
                        y: spec.rect[1],
                        w: spec.rect[2],
                        h: spec.rect[3],
                        gesture: layout::gesture(&spec.node, reads),
                    }
                })
                .collect(),
            controls: self
                .laid
                .controls
                .iter()
                .map(|c| c.control.clone())
                .collect(),
            reading: self.laid.reading.clone(),
            styles: self.typo.table().to_vec(),
        }
    }

    fn publish(&mut self) {
        let Some(listener) = self.listener.clone() else {
            return;
        };
        let error = self.error.clone();
        let mut frames = self.frames();
        if self.error != error {
            self.relayout();
            frames.extend(self.frames());
        }
        if self.display_dirty {
            self.display_dirty = false;
            self.revision += 1;
            listener.display(self.display());
            self.focus = None;
        }
        for frame in frames {
            listener.frame(frame);
        }
    }

    fn time(&self) -> f64 {
        self.started.elapsed().as_secs_f64()
    }

    fn moving(&self, state: &SurfaceState) -> bool {
        if self.reduce_motion {
            return false;
        }
        let dragging = state.orbit.as_ref().is_some_and(|o| o.drag.is_some());
        match &state.spec.node {
            SurfaceNode::Canvas(canvas) => canvas.animate,
            SurfaceNode::Scene(scene) => scene.animate || (scene.spin != 0.0 && !dragging),
            SurfaceNode::Shader(shader) => {
                shader.animate || !shader.buffers.is_empty() || (shader.spin != 0.0 && !dragging)
            }
            SurfaceNode::Chart { .. } => false,
        }
    }

    fn next_frame(&self) -> Option<Duration> {
        let retry = self
            .retry
            .map(|(at, _)| at.saturating_duration_since(Instant::now()));
        let frame = self.listener.as_ref().and_then(|_| {
            self.surfaces
                .values()
                .any(|s| self.moving(s))
                .then(|| FRAME.saturating_sub(self.last_frame.elapsed()))
        });
        match (frame, retry) {
            (Some(a), Some(b)) => Some(a.min(b)),
            (a, b) => a.or(b),
        }
    }

    fn frames(&mut self) -> Vec<SurfaceFrame> {
        let ids: Vec<u64> = self.laid.surfaces.iter().map(|s| s.id).collect();
        let mut out = Vec::new();
        let mut rendered = false;
        for id in ids {
            let Some(state) = self.surfaces.get(&id) else {
                continue;
            };
            if !(state.dirty || self.moving(state) && self.last_frame.elapsed() >= FRAME) {
                continue;
            }
            rendered = true;
            if let Some(frame) = self.frame(id) {
                out.push(frame);
            }
        }
        if rendered {
            self.last_frame = Instant::now();
        }
        out
    }

    fn frame(&mut self, id: u64) -> Option<SurfaceFrame> {
        let mut state = self.surfaces.remove(&id)?;
        state.dirty = false;
        let frame = match state.spec.node.clone() {
            SurfaceNode::Canvas(canvas) => self.canvas_frame(&mut state, &canvas),
            SurfaceNode::Chart { chart, legend } => {
                let mut ctx = TextCtx {
                    typo: &mut self.typo,
                    cache: &mut self.cache,
                };
                let paint = chart::paint(
                    &mut ctx,
                    &self.palette,
                    &chart,
                    state.spec.rect[2],
                    legend,
                    state.hover,
                );
                Some((None, paint))
            }
            SurfaceNode::Scene(scene) => self.scene_frame(&mut state, &scene),
            SurfaceNode::Shader(shader) => self.shader_frame(&mut state, &shader),
        };
        self.surfaces.insert(id, state);
        let (image, paint) = frame?;
        Some(SurfaceFrame {
            surface: id,
            image,
            paint: paint.finish(),
            styles: self.typo.table().to_vec(),
        })
    }

    fn canvas_frame(
        &mut self,
        state: &mut SurfaceState,
        canvas: &zeron_visual::Canvas,
    ) -> Option<(Option<FrameImage>, Paint)> {
        let (w, h) = state.spec.size();
        let pointer = state.pointer.map(|[x, y]| zeron_visual::Pointer {
            x,
            y,
            down: state.down,
        });
        let time = self.time();
        let drawn = self
            .visual
            .as_mut()?
            .draw_canvas_traced(canvas.draw, w, h, time, pointer);
        let drawing = match drawn {
            Ok(drawing) => drawing,
            Err(error) => {
                self.error = Some(error.message);
                return None;
            }
        };
        if drawing.reads_pointer != state.reads_pointer {
            state.reads_pointer = drawing.reads_pointer;
            self.display_dirty = true;
        }
        let mut ctx = TextCtx {
            typo: &mut self.typo,
            cache: &mut self.cache,
        };
        let mut paint = Paint::default();
        for command in &drawing.commands {
            match command {
                DrawCmd::Stroke {
                    points,
                    closed,
                    color,
                    width,
                    dash,
                } => paint.stroke(
                    points.iter().copied(),
                    *closed,
                    *width,
                    *dash,
                    self.palette.color(*color),
                ),
                DrawCmd::Fill { points, color } => {
                    paint.fill(points.iter().copied(), self.palette.color(*color))
                }
                DrawCmd::Text(text) => {
                    let face = Face {
                        size: text.size,
                        weight: text.weight,
                        mono: text.mono,
                        italic: false,
                    };
                    paint.label(
                        &mut ctx,
                        &text.text,
                        face,
                        self.palette.color(text.color),
                        [text.x, text.y],
                        text.align,
                        text.baseline,
                    );
                }
            }
        }
        Some((None, paint))
    }

    fn scene_frame(
        &mut self,
        state: &mut SurfaceState,
        node: &zeron_visual::SceneNode,
    ) -> Option<(Option<FrameImage>, Paint)> {
        let (w, h) = state.spec.size();
        let animate = node.animate && !self.reduce_motion;
        let fresh = state
            .scene
            .as_ref()
            .is_some_and(|(generation, _)| *generation == self.generation && !animate);
        if !fresh {
            let time = self.time();
            match self.visual.as_mut()?.draw_scene(node.draw, time) {
                Ok(scene) => state.scene = Some((self.generation, scene)),
                Err(error) => {
                    self.error = Some(error.message);
                    return None;
                }
            }
        }
        let (_, scene) = state.scene.as_ref()?;
        let spin = if self.reduce_motion { 0.0 } else { node.spin };
        let orbit = state.orbit.as_ref()?;
        let camera = zeron_visual::Camera {
            yaw: orbit.yaw(spin),
            pitch: orbit.pitch,
            zoom: node.zoom,
        };
        let palette = self.palette;
        let rgba = move |color| {
            let c = palette.color(color);
            [c.r, c.g, c.b, c.a]
        };
        let pixel_scale = self.source.pixel_scale.min(MAX_GPU_SCALE);
        let (image, hints, labels) = match zeron_visual_gpu::render_scene(
            scene,
            camera,
            w,
            h,
            pixel_scale,
            &rgba,
            &mut state.scene_gpu,
        ) {
            Some(frame) => {
                let (hints, labels) = scene.annotations(camera, w, h);
                (
                    image_of(frame.width, frame.height, frame.bgra),
                    hints,
                    labels,
                )
            }
            None => {
                let quality = if self.moving(state) || orbit.drag.is_some() {
                    zeron_visual::Quality::Draft
                } else {
                    zeron_visual::Quality::Final
                };
                let raster = scene.render(camera, w, h, pixel_scale, quality, &rgba);
                (
                    image_of(raster.width, raster.height, raster.bgra),
                    raster.hints,
                    raster.labels,
                )
            }
        };
        state.hints = hints;
        let mut ctx = TextCtx {
            typo: &mut self.typo,
            cache: &mut self.cache,
        };
        let mut paint = Paint::default();
        for label in &labels {
            let face = Face::new(label.size, zeron_visual::Weight::Regular);
            paint.label(
                &mut ctx,
                &label.text,
                face,
                palette.color(label.color),
                label.at,
                zeron_visual::Align::Center,
                zeron_visual::Align::End,
            );
        }
        if let Some(hint) = &state.hint {
            let face = Face::new(zeron_visual::TextSize::Sm, zeron_visual::Weight::Medium);
            paint.label(
                &mut ctx,
                hint,
                face,
                palette.text,
                [0.0, 0.0],
                zeron_visual::Align::Start,
                zeron_visual::Align::Start,
            );
        }
        Some((Some(image), paint))
    }

    fn shader_frame(
        &mut self,
        state: &mut SurfaceState,
        node: &zeron_visual::ShaderNode,
    ) -> Option<(Option<FrameImage>, Paint)> {
        let (w, h) = state.spec.size();
        let scale = self.source.pixel_scale.min(MAX_GPU_SCALE);
        let size = (
            (w * scale).round().max(1.0) as u32,
            (h * scale).round().max(1.0) as u32,
        );
        let animate = node.animate && !self.reduce_motion;
        let spin = if self.reduce_motion { 0.0 } else { node.spin };
        let orbit = state.orbit.as_ref()?;
        let yaw = orbit.yaw(spin);
        let device = |[x, y]: [f32; 2]| [x * scale, size.1 as f32 - y * scale];
        let mouse = match (state.pointer, state.press) {
            (Some(now), Some(start)) if state.down => {
                let ([x, y], [sx, sy]) = (device(now), device(start));
                [x, y, sx, sy]
            }
            (Some(now), _) => {
                let [x, y] = device(now);
                [x, y, -1.0, -1.0]
            }
            _ => [0.0, 0.0, -1.0, -1.0],
        };
        let mut inputs = [[0.0f32; 4]; zeron_visual::shader::MAX_INPUTS / 4];
        for (i, (_, value)) in node.inputs.iter().enumerate() {
            inputs[i / 4][i % 4] = *value;
        }
        let time = self.time();
        let shown_time = if animate { time } else { state.shader_time };
        let delta = (time - state.shader_time).max(0.0);
        let uniforms = zeron_visual::shader::ShaderUniforms {
            resolution: [size.0 as f32, size.1 as f32, scale, 0.0],
            mouse,
            camera: [yaw, orbit.pitch, node.zoom, 0.0],
            time: [
                shown_time as f32,
                delta as f32,
                state.shader_frame as f32,
                0.0,
            ],
            inputs,
            channels: Default::default(),
        };
        let names: Vec<String> = node.inputs.iter().map(|(n, _)| n.clone()).collect();
        let assets = self.visual.as_ref()?.assets().clone();
        let textures: Vec<zeron_visual::TextureData> = node
            .textures
            .iter()
            .map(|name| {
                zeron_visual::TextureData::Encoded(
                    assets.get(name).unwrap_or_else(|| Arc::from([])),
                )
            })
            .collect();
        let rendered = zeron_visual_gpu::render_shader(
            &zeron_visual_gpu::ShaderSpec {
                image: &node.code,
                buffers: &node.buffers,
                inputs: &names,
                blend: node.blend,
                bloom: node.bloom,
                textures: &textures,
            },
            &uniforms,
            size.0,
            size.1,
            &mut state.shader,
        );
        state.shader_frame += 1;
        if animate || !node.buffers.is_empty() {
            state.shader_time = time;
        }
        match rendered {
            Ok(frame) => Some((
                Some(image_of(frame.width, frame.height, frame.bgra)),
                Paint::default(),
            )),
            Err(error) => {
                self.error = Some(error);
                self.display_dirty = true;
                None
            }
        }
    }

    fn pointer(&mut self, id: u64, phase: PointerPhase, at: [f32; 2]) -> bool {
        let Some(mut state) = self.surfaces.remove(&id) else {
            return false;
        };
        state.dirty = true;
        let mut call = None;
        match phase {
            PointerPhase::Down => {
                state.pointer = Some(at);
                state.down = true;
                state.press = Some(at);
                state.moved = false;
                let spin = match &state.spec.node {
                    SurfaceNode::Scene(s) => s.spin,
                    SurfaceNode::Shader(s) => s.spin,
                    _ => 0.0,
                };
                let orbits = matches!(&state.spec.node, SurfaceNode::Scene(s) if s.orbit)
                    || matches!(&state.spec.node, SurfaceNode::Shader(s) if s.orbit);
                if let Some(orbit) = state.orbit.as_mut()
                    && orbits
                {
                    orbit.yaw = orbit.yaw(if self.reduce_motion { 0.0 } else { spin });
                    orbit.drag = Some((at, orbit.yaw, orbit.pitch));
                }
            }
            PointerPhase::Move => {
                state.pointer = Some(at);
                if let Some([sx, sy]) = state.press
                    && (at[0] - sx).hypot(at[1] - sy) > 8.0
                {
                    state.moved = true;
                }
                if let Some(orbit) = state.orbit.as_mut()
                    && let Some(([sx, sy], yaw, pitch)) = orbit.drag
                {
                    orbit.yaw = yaw - (at[0] - sx) * 0.01;
                    orbit.pitch = (pitch + (at[1] - sy) * 0.01).clamp(-1.5, 1.5);
                }
            }
            PointerPhase::Up | PointerPhase::Cancel => {
                state.pointer = Some(at);
                state.down = false;
                if let Some(orbit) = state.orbit.as_mut()
                    && orbit.drag.take().is_some()
                {
                    orbit.spin_epoch = Instant::now();
                }
                let tap = phase == PointerPhase::Up && !state.moved;
                match &state.spec.node {
                    SurfaceNode::Canvas(canvas) if tap => {
                        call = canvas
                            .on_click
                            .map(|h| (h, HandlerArg::Point(at[0], at[1])));
                    }
                    SurfaceNode::Scene(_) if tap => {
                        state.hint = state
                            .hints
                            .iter()
                            .map(|([hx, hy], r, text)| ((hx - at[0]).hypot(hy - at[1]), *r, text))
                            .filter(|(d, r, _)| *d <= r + 16.0)
                            .min_by(|a, b| a.0.total_cmp(&b.0))
                            .map(|(_, _, text)| text.clone());
                    }
                    _ => {}
                }
            }
        }
        if let SurfaceNode::Chart { chart, legend } = &state.spec.node {
            state.hover = if state.down {
                let mut ctx = TextCtx {
                    typo: &mut self.typo,
                    cache: &mut self.cache,
                };
                chart::hover_at(&mut ctx, chart, state.spec.rect[2], *legend, at)
            } else {
                chart::Hover::default()
            };
        }
        self.surfaces.insert(id, state);
        match call {
            Some((handler, arg)) => self.dispatch(handler, arg),
            None => false,
        }
    }

    fn control(&self, id: u64) -> Option<layout::ControlSpec> {
        self.laid
            .controls
            .iter()
            .find(|c| c.control.id == id)
            .cloned()
    }

    fn action(&self, id: u64) -> Option<Action> {
        self.control(id)
            .filter(|c| c.control.enabled)
            .map(|c| c.action)
    }

    fn activate(&mut self, id: u64) -> bool {
        let Some(action) = self.action(id) else {
            return false;
        };
        match action {
            Action::Call(handler, ActionArg::None) => self.dispatch(handler, HandlerArg::None),
            Action::Call(handler, ActionArg::Bool(value)) => {
                self.dispatch(handler, HandlerArg::Bool(value))
            }
            Action::Call(handler, ActionArg::Text(value)) => {
                self.dispatch(handler, HandlerArg::Text(value))
            }
            Action::Fold {
                key,
                open,
                on_toggle,
            } => {
                self.held.fold(&key, open);
                if let Some(handler) = on_toggle {
                    self.dispatch(handler, HandlerArg::Bool(open));
                }
                true
            }
            Action::Data(key) => {
                if !self.held.data.remove(&key) {
                    self.held.data.insert(key);
                }
                true
            }
            Action::Quiz(key, step) => {
                if self.held.quizzes.entry(key).or_default().step(&step) {
                    self.save();
                }
                true
            }
            Action::Send {
                text,
                on_click,
                sent,
            } => {
                if let Some(handler) = on_click {
                    self.dispatch(handler, HandlerArg::None);
                }
                self.send_message(&text, sent);
                true
            }
            Action::Submit(control, field) => {
                self.submit(control, field);
                true
            }
            Action::Reset => {
                self.reset();
                true
            }
            Action::Call(_, ActionArg::Slider { .. })
            | Action::Choose(..)
            | Action::Field(_)
            | Action::None => false,
        }
    }

    fn slide(&mut self, id: u64, fraction: f32) -> bool {
        let Some(control) = self.control(id) else {
            return false;
        };
        let (
            Action::Call(handler, ActionArg::Slider { min, max, step }),
            ControlKind::Slider { value: current, .. },
        ) = (control.action, control.control.kind)
        else {
            return false;
        };
        let value = slider_value(min, max, step, fraction);
        if (value - current).abs() <= f64::EPSILON {
            return false;
        }
        self.dispatch(handler, HandlerArg::Number(value))
    }
}

fn slider_value(min: f64, max: f64, step: f64, fraction: f32) -> f64 {
    let mut value = min + (max - min) * f64::from(fraction.clamp(0.0, 1.0));
    if step > 0.0 {
        value = min + ((value - min) / step).round() * step;
    }
    value.clamp(min, max)
}

fn image_of(width: u32, height: u32, mut bgra: Vec<u8>) -> FrameImage {
    for px in bgra.chunks_exact_mut(4) {
        let a = u16::from(px[3]);
        if a < 255 {
            for c in &mut px[..3] {
                *c = ((u16::from(*c) * a + 127) / 255) as u8;
            }
        }
    }
    FrameImage {
        width,
        height,
        bgra,
    }
}

fn block_on<F: std::future::Future>(future: F) -> F::Output {
    use std::task::{Context, Poll, Wake, Waker};
    struct Unpark(std::thread::Thread);
    impl Wake for Unpark {
        fn wake(self: Arc<Self>) {
            self.0.unpark();
        }
    }
    let waker = Waker::from(Arc::new(Unpark(std::thread::current())));
    let mut cx = Context::from_waker(&waker);
    let mut future = std::pin::pin!(future);
    loop {
        if let Poll::Ready(out) = future.as_mut().poll(&mut cx) {
            return out;
        }
        std::thread::park();
    }
}

#[cfg(test)]
mod tests;
