mod page;

use std::cell::{Cell, RefCell};
use std::collections::VecDeque;
use std::future::Future;
use std::rc::Rc;
use std::task::Poll;
use std::time::{Duration, Instant};

use base64::Engine as _;
use objc2::rc::Retained;
use objc2::runtime::ProtocolObject;
use objc2::{DefinedClass, MainThreadMarker, MainThreadOnly, define_class, msg_send};
use objc2_foundation::{NSError, NSObject, NSObjectProtocol, NSString};
use objc2_web_kit::{
    WKFrameInfo, WKMediaCaptureType, WKNavigation, WKNavigationAction, WKNavigationActionPolicy,
    WKNavigationDelegate, WKPermissionDecision, WKSecurityOrigin, WKUIDelegate, WKUserScript,
    WKUserScriptInjectionTime, WKWebView, WKWebViewConfiguration,
};
use serde_json::json;
use zeron_proto::html_render::{
    self as shared, ConsoleMessage, HtmlPreview, HtmlPreviewRequest, MAX_CAPTURE_HEIGHT, PageTheme,
    PreviewAppearance, PreviewInspect, PreviewRect, PreviewShot, RenderSource, Rgba,
};
use zgx::task::{LatestReceiver, LatestSender};
use zgx::theme::{ThemeOverride, Themes, TokenValue};
use zgx_desktop::WindowContext;

use crate::engine::rpc::{Rpc, Watch};

const RETRY_MIN: Duration = Duration::from_millis(500);
const RETRY_MAX: Duration = Duration::from_secs(30);
const LOAD_TIMEOUT: Duration = Duration::from_secs(20);
// The engine stops waiting at 30 seconds.
const STALE_AFTER: Duration = Duration::from_secs(25);
const MAX_PNG_WIDTH: u32 = 1600;
const FONT_SIZE: f32 = 16.;
// With no real origin, WebKit reports every uncaught error as "Script error." with no message or stack.
const PREVIEW_ORIGIN: &str = "https://preview.zeron.invalid/";

const CONSOLE_SCRIPT: &str = r#"(function(){var out=[];window.__zeronConsole=out;function push(l,a){try{out.push({level:l,text:Array.prototype.map.call(a,function(x){try{return typeof x==="string"?x:(x instanceof Error?(String(x)+(x.stack?"\n"+x.stack:"")):JSON.stringify(x))}catch(e){return String(x)}}).join(" ").slice(0,2000)});if(out.length>200)out.shift()}catch(e){}}["log","info","warn","error"].forEach(function(k){var o=console[k];console[k]=function(){push(k==="warn"?"warning":k,arguments);return o.apply(console,arguments)}});window.addEventListener("error",function(e){push("error",[(e.message||"Error")+((e.error&&e.error.stack)?"\n"+e.error.stack:" at "+e.filename+":"+e.lineno)])});window.addEventListener("unhandledrejection",function(e){push("error",["Unhandled rejection: "+((e.reason&&e.reason.stack)||e.reason)])});})();"#;

const MEASURE_SCRIPT: &str = r#"if (document.fonts) { await document.fonts.ready; } await new Promise(function (r) { setTimeout(r, 50); }); var r = document.documentElement; return JSON.stringify({ height: Math.ceil(r.scrollHeight > r.clientHeight ? r.scrollHeight : r.getBoundingClientRect().height), console: window.__zeronConsole || [] });"#;

const SETTLE_SCRIPT: &str =
    r#"await new Promise(function (r) { setTimeout(r, 50); }); return "1";"#;

struct Job {
    rpc: Rpc,
    request: HtmlPreviewRequest,
    queued: Instant,
}

thread_local! {
    static INSTALLED: Cell<bool> = const { Cell::new(false) };
    static THEMES: RefCell<Option<Rc<Themes>>> = const { RefCell::new(None) };
    static WATCH: RefCell<Option<Watch>> = const { RefCell::new(None) };
    static QUEUE: RefCell<VecDeque<Job>> = const { RefCell::new(VecDeque::new()) };
    static BUSY: Cell<bool> = const { Cell::new(false) };
}

pub fn install(cx: &mut WindowContext) {
    THEMES.with(|t| *t.borrow_mut() = Some(cx.ui.theme().clone()));
    if INSTALLED.with(|i| i.replace(true)) {
        return;
    }
    crate::engine::get().on_connect(|rpc| watch(rpc, RETRY_MIN));
}

fn watch(rpc: &Rpc, backoff: Duration) {
    let (heard, again) = (rpc.clone(), rpc.clone());
    let watch = rpc.watch_ending(
        "WatchHtmlPreviewHost",
        json!({}),
        move |item| {
            if let Ok(request) = serde_json::from_value::<HtmlPreviewRequest>(item) {
                enqueue(Job {
                    rpc: heard.clone(),
                    request,
                    queued: Instant::now(),
                });
            }
        },
        move |why| {
            if why == "closed" || why.starts_with("unknown method") {
                return;
            }
            eprintln!("zeron-zgx: html preview host: {why}");
            crate::engine::get().spawn(async move {
                zgx::timer::sleep(backoff).await;
                if !again.is_closed()
                    && crate::engine::get()
                        .current()
                        .is_some_and(|rpc| rpc.same(&again))
                {
                    watch(&again, (backoff * 2).min(RETRY_MAX));
                }
            });
        },
    );
    WATCH.with(|w| *w.borrow_mut() = Some(watch));
}

struct Busy;

impl Drop for Busy {
    fn drop(&mut self) {
        BUSY.with(|b| b.set(false));
    }
}

fn enqueue(job: Job) {
    QUEUE.with(|q| q.borrow_mut().push_back(job));
    if BUSY.with(|b| b.replace(true)) {
        return;
    }
    let busy = Busy;
    crate::engine::get().spawn(async move {
        let _busy = busy;
        while let Some(job) = QUEUE.with(|q| q.borrow_mut().pop_front()) {
            serve(job).await;
        }
    });
}

struct Reply {
    rpc: Rpc,
    id: String,
    sent: bool,
}

impl Reply {
    fn send(&mut self, result: Result<HtmlPreview, String>) {
        self.sent = true;
        let params = match result {
            Ok(preview) => json!({ "id": self.id, "preview": preview }),
            Err(error) => json!({ "id": self.id, "error": error }),
        };
        drop(self.rpc.call("RespondHtmlPreview", params));
    }
}

impl Drop for Reply {
    fn drop(&mut self) {
        if !self.sent {
            self.send(Err("The preview was dropped.".into()));
        }
    }
}

async fn serve(job: Job) {
    let mut reply = Reply {
        rpc: job.rpc,
        id: job.request.id.clone(),
        sent: false,
    };
    if job.queued.elapsed() > STALE_AFTER {
        return reply.send(Err("The preview waited too long behind others.".into()));
    }
    let result = within(LOAD_TIMEOUT, preview(&job.request))
        .await
        .unwrap_or_else(|| {
            Err("The page did not finish within 20 seconds; check its scripts.".into())
        });
    reply.send(result);
}

async fn within<T>(limit: Duration, work: impl Future<Output = T>) -> Option<T> {
    let mut work = std::pin::pin!(work);
    let mut timer = std::pin::pin!(zgx::timer::sleep(limit));
    std::future::poll_fn(|cx| {
        if let Poll::Ready(value) = work.as_mut().poll(cx) {
            return Poll::Ready(Some(value));
        }
        timer.as_mut().poll(cx).map(|_| None)
    })
    .await
}

async fn preview(request: &HtmlPreviewRequest) -> Result<HtmlPreview, String> {
    let html;
    let page = match &request.url {
        Some(url) => RenderSource::Url(url),
        None => {
            let themes = THEMES
                .with(|t| t.borrow().clone())
                .ok_or("No window is open to theme the page.")?;
            html = shared::themed_page(
                &request.html,
                &page_theme(&themes, request.appearance),
                FONT_SIZE,
                false,
                "",
            );
            RenderSource::Html(&html)
        }
    };
    render(page, request.width, &request.inspect).await
}

fn default_theme(current_dark: bool, appearance: PreviewAppearance) -> Option<[&'static str; 2]> {
    let dark = appearance == PreviewAppearance::Dark;
    (current_dark != dark).then_some(if dark {
        ["zeron-dark", zgx::theme::DARK]
    } else {
        ["zeron-light", zgx::theme::LIGHT]
    })
}

fn page_theme(themes: &Themes, appearance: PreviewAppearance) -> PageTheme {
    let root = themes.root().clone();
    let other = default_theme(root.theme_kind().is_dark(), appearance)
        .and_then(|names| names.into_iter().find(|name| themes.theme(name).is_some()));
    let scope = match other {
        Some(name) => root.child(ThemeOverride::new().theme(name)),
        None => root,
    };
    let dark = scope.theme_kind().is_dark();
    theme_of(dark, |name| scope.get_untracked(zgx::theme::token(name)))
}

fn theme_of(dark: bool, get: impl Fn(&str) -> TokenValue) -> PageTheme {
    let color = |name: &str| {
        get(name).color().map_or(
            Rgba {
                r: 0.5,
                g: 0.5,
                b: 0.5,
                a: 1.0,
            },
            |zgx::scene::Color(r, g, b, a)| Rgba {
                r: f32::from(r) / 255.0,
                g: f32::from(g) / 255.0,
                b: f32::from(b) / 255.0,
                a: f32::from(a) / 255.0,
            },
        )
    };
    let alpha = |c: Rgba, a: f32| Rgba {
        a: (a * 255.0 + 0.5).floor().clamp(0.0, 255.0) / 255.0,
        ..c
    };
    let font = |name: &str| {
        get(name)
            .font()
            .map(|family| zgx::theme::family_name(&family))
            .unwrap_or_default()
    };
    let number = |name: &str, or: f32| get(name).number().unwrap_or(or);
    let (text, accent, bg) = (color("text.primary"), color("accent"), color("background"));
    PageTheme {
        dark,
        glass: false,
        bg,
        text,
        text_faint: color("text.tertiary"),
        text_muted: color("text.secondary"),
        element_hover: color("hover"),
        hover: alpha(text, 0.08),
        selection: color("selection"),
        surface_card: if dark {
            alpha(text, 0.015)
        } else {
            color("surface.raised")
        },
        surface_overlay: color("surface.overlay"),
        surface_raised: color("surface.raised"),
        border: color("border"),
        border_strong: color("border.strong"),
        input_bg: color("surface.sunken"),
        accent,
        solid: text,
        on_solid: bg,
        on_accent: color("accent.text"),
        accent_wash: alpha(accent, 0.16),
        accent_strong: color("accent.hover"),
        danger: color("danger"),
        danger_strong: color("danger"),
        danger_muted: alpha(color("danger"), 0.12),
        warning: color("warning"),
        warning_muted: alpha(color("warning"), 0.12),
        success: color("success"),
        success_muted: alpha(color("success"), 0.12),
        code_wash: color("zeron.prose.code.bg"),
        code_text: text,
        font_sans: font("font.sans"),
        font_mono: font("font.mono"),
        code_font_size: number("zeron.prose.code.size", 12.5),
        text_size: number("zeron.prose.size", 14.0),
        line_height: number("zeron.prose.line", 22.0),
    }
}

struct PolicyState {
    remote: bool,
    loaded: Cell<bool>,
    done: RefCell<Option<LatestSender<Result<(), String>>>>,
}

define_class!(
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "ZeronZgxHtmlPreviewPolicy"]
    #[ivars = PolicyState]
    struct Policy;
    unsafe impl NSObjectProtocol for Policy {}
    unsafe impl WKUIDelegate for Policy {
        #[unsafe(method(webView:requestMediaCapturePermissionForOrigin:initiatedByFrame:type:decisionHandler:))]
        fn media(
            &self,
            _view: &WKWebView,
            _origin: &WKSecurityOrigin,
            _frame: &WKFrameInfo,
            _kind: WKMediaCaptureType,
            decision: &block2::Block<dyn Fn(WKPermissionDecision)>,
        ) {
            decision.call((WKPermissionDecision::Deny,));
        }
    }
    unsafe impl WKNavigationDelegate for Policy {
        #[unsafe(method(webView:decidePolicyForNavigationAction:decisionHandler:))]
        fn policy(
            &self,
            _view: &WKWebView,
            action: &WKNavigationAction,
            decision: &block2::Block<dyn Fn(WKNavigationActionPolicy)>,
        ) {
            let url = unsafe { action.request().URL() }
                .and_then(|u| u.absoluteString())
                .map(|u| u.to_string())
                .unwrap_or_default();
            let main =
                unsafe { action.targetFrame() }.is_some_and(|frame| unsafe { frame.isMainFrame() });
            let allow = if self.ivars().remote && main {
                shared::live_url(&url).is_ok()
            } else if main {
                !self.ivars().loaded.replace(true) && url == PREVIEW_ORIGIN
            } else {
                !url.starts_with("file:")
            };
            decision.call((if allow {
                WKNavigationActionPolicy::Allow
            } else {
                WKNavigationActionPolicy::Cancel
            },));
        }
        #[unsafe(method(webView:didFinishNavigation:))]
        fn finish(&self, _view: &WKWebView, _navigation: Option<&WKNavigation>) {
            self.settle(Ok(()));
        }
        #[unsafe(method(webView:didFailProvisionalNavigation:withError:))]
        fn provisional_error(
            &self,
            _view: &WKWebView,
            _navigation: Option<&WKNavigation>,
            error: &NSError,
        ) {
            self.settle(Err(error.localizedDescription().to_string()));
        }
        #[unsafe(method(webView:didFailNavigation:withError:))]
        fn navigation_error(
            &self,
            _view: &WKWebView,
            _navigation: Option<&WKNavigation>,
            error: &NSError,
        ) {
            self.settle(Err(error.localizedDescription().to_string()));
        }
        #[unsafe(method(webViewWebContentProcessDidTerminate:))]
        fn terminated(&self, _view: &WKWebView) {
            self.settle(Err("The page's web process stopped while loading.".into()));
        }
    }
);

impl Policy {
    fn settle(&self, result: Result<(), String>) {
        if let Some(done) = self.ivars().done.borrow_mut().take() {
            done.send(result);
        }
    }
}

fn frame(width: u32, height: u32) -> objc2_foundation::NSRect {
    objc2_foundation::NSRect::new(
        objc2_foundation::NSPoint::new(0.0, 0.0),
        objc2_foundation::NSSize::new(f64::from(width), f64::from(height)),
    )
}

struct Loaded {
    view: Retained<WKWebView>,
    _policy: Retained<Policy>,
    loaded: RefCell<Option<LatestReceiver<Result<(), String>>>>,
}

impl Loaded {
    async fn ready(&self) -> Result<(), String> {
        let mut loaded = self
            .loaded
            .borrow_mut()
            .take()
            .ok_or("The page was already loaded.")?;
        loaded
            .recv()
            .await
            .ok_or_else(|| "The page did not load.".to_string())?
    }
}

impl Drop for Loaded {
    fn drop(&mut self) {
        unsafe {
            self.view.setNavigationDelegate(None);
            self.view.setUIDelegate(None);
            self.view.stopLoading();
        }
    }
}

fn load(page: RenderSource<'_>, width: u32, height: u32) -> Result<Loaded, String> {
    let mtm = MainThreadMarker::new().ok_or("Previews run on the main thread")?;
    let (done, loaded) = zgx::task::latest();
    let policy: Retained<Policy> = {
        let object = mtm.alloc().set_ivars(PolicyState {
            remote: matches!(page, RenderSource::Url(_)),
            loaded: Cell::new(false),
            done: RefCell::new(Some(done)),
        });
        unsafe { msg_send![super(object), init] }
    };
    let view = unsafe {
        let configuration = WKWebViewConfiguration::new(mtm);
        configuration
            .preferences()
            .setJavaScriptCanOpenWindowsAutomatically(false);
        configuration.setWebsiteDataStore(
            &objc2_web_kit::WKWebsiteDataStore::nonPersistentDataStore(mtm),
        );
        let script = WKUserScript::initWithSource_injectionTime_forMainFrameOnly(
            mtm.alloc(),
            &NSString::from_str(CONSOLE_SCRIPT),
            WKUserScriptInjectionTime::AtDocumentStart,
            true,
        );
        configuration.userContentController().addUserScript(&script);
        let view = WKWebView::initWithFrame_configuration(
            mtm.alloc(),
            frame(width, height),
            &configuration,
        );
        view.setNavigationDelegate(Some(ProtocolObject::from_ref(&*policy)));
        view.setUIDelegate(Some(ProtocolObject::from_ref(&*policy)));
        match page {
            RenderSource::Url(url) => {
                let url = objc2_foundation::NSURL::URLWithString(&NSString::from_str(url))
                    .ok_or("The url could not be read.")?;
                let _ = view.loadRequest(&objc2_foundation::NSURLRequest::requestWithURL(&url));
            }
            RenderSource::Html(html) => {
                let origin =
                    objc2_foundation::NSURL::URLWithString(&NSString::from_str(PREVIEW_ORIGIN));
                let _ = view.loadHTMLString_baseURL(&NSString::from_str(html), origin.as_deref());
            }
        }
        view
    };
    Ok(Loaded {
        view,
        _policy: policy,
        loaded: RefCell::new(Some(loaded)),
    })
}

async fn eval(view: &WKWebView, script: &str) -> Result<serde_json::Value, String> {
    page::evaluate(view, script, true)
        .await
        .unwrap_or_else(|| Err("The page did not answer.".into()))
}

async fn settle(view: &WKWebView) -> Result<(), String> {
    eval(view, SETTLE_SCRIPT).await.map(drop)
}

async fn render(
    page: RenderSource<'_>,
    width: u32,
    inspect: &PreviewInspect,
) -> Result<HtmlPreview, String> {
    let page = load(page, width, 600)?;
    let view = &page.view;
    page.ready().await?;
    let measured = eval(view, MEASURE_SCRIPT).await?;
    let content_height = measured["height"].as_f64().unwrap_or(0.0).max(1.0).round() as u32;
    let console_messages: Vec<ConsoleMessage> =
        serde_json::from_value(measured["console"].clone()).unwrap_or_default();
    let captured_height = content_height.clamp(1, MAX_CAPTURE_HEIGHT);
    view.setFrame(frame(width, captured_height));
    settle(view).await?;
    let page = page::Page {
        view,
        size: (width as f32, captured_height as f32),
    };
    let crop = match (inspect.rect, &inspect.select) {
        (Some(rect), _) => Some(rect),
        (None, Some(select)) => {
            let [x, y, w, h] = page.bounds(select, inspect.nth).await?;
            Some(PreviewRect { x, y, w, h })
        }
        (None, None) => None,
    }
    .map(|rect| clip(rect, width, captured_height))
    .transpose()?;
    let tree = match inspect.tree {
        true => Some(page.tree().await?),
        false => None,
    };
    let png = snapshot(view, width, crop).await?;
    let mut steps = Vec::new();
    for step in &inspect.steps {
        let shot = match page.step(step).await {
            Ok(()) => {
                settle(view).await?;
                PreviewShot {
                    step: step.clone(),
                    png: Some(snapshot(view, width, crop).await?),
                    tree: Some(page.tree().await?),
                    error: None,
                }
            }
            Err(error) => PreviewShot {
                step: step.clone(),
                png: None,
                tree: None,
                error: Some(error),
            },
        };
        let failed = shot.error.is_some();
        steps.push(shot);
        if failed {
            break;
        }
    }
    Ok(HtmlPreview {
        width,
        content_height,
        captured_height,
        console_messages,
        missing_images: Vec::new(),
        png,
        tree,
        crop,
        steps,
    })
}

fn clip(rect: PreviewRect, width: u32, height: u32) -> Result<PreviewRect, String> {
    let x = rect.x.min(f64::from(width));
    let y = rect.y.min(f64::from(height));
    let w = (rect.x + rect.w).min(f64::from(width)) - x;
    let h = (rect.y + rect.h).min(f64::from(height)) - y;
    if w < 1.0 || h < 1.0 {
        return Err(format!(
            "the crop lies outside the captured {width}x{height} page"
        ));
    }
    Ok(PreviewRect { x, y, w, h })
}

async fn capture(view: &WKWebView, crop: Option<PreviewRect>) -> Result<Vec<u8>, String> {
    let (tx, mut rx) = zgx::task::latest::<Result<Vec<u8>, String>>();
    let tx = RefCell::new(Some(tx));
    let completion = block2::RcBlock::new(
        move |image: *mut objc2_app_kit::NSImage, error: *mut NSError| {
            let Some(tx) = tx.borrow_mut().take() else {
                return;
            };
            let tiff = (|| {
                if let Some(error) = unsafe { error.as_ref() } {
                    return Err(error.localizedDescription().to_string());
                }
                let image = unsafe { image.as_ref() }.ok_or("The screenshot came back empty.")?;
                let data = image
                    .TIFFRepresentation()
                    .ok_or("The screenshot came back empty.")?;
                Ok(unsafe { data.as_bytes_unchecked() }.to_vec())
            })();
            tx.send(tiff);
        },
    );
    let configuration = crop.and_then(|rect| {
        let mtm = MainThreadMarker::new()?;
        let configuration = unsafe { objc2_web_kit::WKSnapshotConfiguration::new(mtm) };
        unsafe {
            configuration.setRect(objc2_foundation::NSRect::new(
                objc2_foundation::NSPoint::new(rect.x, rect.y),
                objc2_foundation::NSSize::new(rect.w, rect.h),
            ))
        };
        Some(configuration)
    });
    unsafe {
        view.takeSnapshotWithConfiguration_completionHandler(configuration.as_deref(), &completion)
    };
    rx.recv()
        .await
        .ok_or_else(|| "The screenshot was dropped.".to_string())?
}

async fn snapshot(
    view: &WKWebView,
    width: u32,
    crop: Option<PreviewRect>,
) -> Result<String, String> {
    let tiff = capture(view, crop).await?;
    let (tx, mut rx) = zgx::task::latest();
    std::thread::spawn(move || {
        tx.send(encode_png(&tiff, width));
    });
    rx.recv()
        .await
        .ok_or_else(|| "The screenshot was dropped.".to_string())?
}

// Retina snapshots come back at 2x; wider than 1600px is scaled down to what agents read well.
fn encode_png(tiff: &[u8], width: u32) -> Result<String, String> {
    let image = image::load_from_memory(tiff).map_err(|e| e.to_string())?;
    let limit = MAX_PNG_WIDTH.max(width);
    let image = if image.width() > limit {
        image.resize(limit, u32::MAX, image::imageops::FilterType::Triangle)
    } else {
        image
    };
    let mut png = std::io::Cursor::new(Vec::new());
    image
        .write_to(&mut png, image::ImageFormat::Png)
        .map_err(|e| e.to_string())?;
    Ok(base64::engine::general_purpose::STANDARD.encode(png.into_inner()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wide_retina_captures_scale_down_and_stay_png() {
        let wide = image::DynamicImage::new_rgba8(3200, 100);
        let mut tiff = std::io::Cursor::new(Vec::new());
        wide.write_to(&mut tiff, image::ImageFormat::Tiff).unwrap();
        let png = base64::engine::general_purpose::STANDARD
            .decode(encode_png(tiff.get_ref(), 1600).unwrap())
            .unwrap();
        let decoded = image::load_from_memory(&png).unwrap();
        assert_eq!(decoded.width(), 1600);
        assert!(png.starts_with(b"\x89PNG"));
    }

    #[test]
    fn crops_stay_inside_the_captured_page() {
        let rect = |x, y, w, h| PreviewRect { x, y, w, h };
        assert_eq!(
            clip(rect(700.0, 10.0, 200.0, 50.0), 800, 600).unwrap(),
            rect(700.0, 10.0, 100.0, 50.0)
        );
        assert!(clip(rect(10.0, 700.0, 20.0, 20.0), 800, 600).is_err());
    }

    #[test]
    fn previews_follow_the_requested_appearance() {
        let runtime = zgx::reactive::Runtime::new();
        let themes = Themes::of(&runtime);
        assert!(themes.root().theme_kind().is_dark());
        let dark = page_theme(&themes, PreviewAppearance::Dark);
        let light = page_theme(&themes, PreviewAppearance::Light);
        assert!(dark.dark && !light.dark);
        assert_ne!(dark.bg, light.bg);
        assert_ne!(
            dark.text,
            Rgba {
                r: 0.5,
                g: 0.5,
                b: 0.5,
                a: 1.0
            },
            "the theme's own colours, not the grey fallback"
        );
        assert_eq!(default_theme(true, PreviewAppearance::Dark), None);
        assert_eq!(
            default_theme(false, PreviewAppearance::Dark),
            Some(["zeron-dark", zgx::theme::DARK])
        );
    }
}
