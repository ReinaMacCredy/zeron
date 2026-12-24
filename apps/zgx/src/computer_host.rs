mod desktop_events;
mod escape_classifier;
mod escape_monitor;
mod permissions;
mod release_held_input;
mod window_info;

use std::cell::{Cell, RefCell};
use std::collections::HashSet;
use std::path::PathBuf;
use std::ptr::NonNull;
use std::rc::Rc;
use std::sync::{Arc, OnceLock};
use std::time::Duration;

use block2::RcBlock;
use objc2_foundation::{NSNotification, NSNotificationCenter, NSString};
use serde_json::json;
use zeron_computer_host::host::{
    ComputerInputMonitorState, CuaDriverHost, CuaDriverHostOptions, PhysicalComputerInput,
    TakeoverEvent, sweep_orphaned_cua_drivers,
};
use zeron_proto::computer::ComputerHostStreamItem;
use zeron_proto::control::ControlReport;
use zeron_rpc::ComputerHost;

use crate::engine::rpc::{Rpc, Watch};
use escape_monitor::{EscapeKillSwitchMonitor, EscapeMonitorSink, INPUT_MONITORING_REQUIRED};

const RETRY_MIN: Duration = Duration::from_millis(500);
const RETRY_MAX: Duration = Duration::from_secs(30);
const RETIRE_BUDGET: Duration = Duration::from_secs(5);
const DEV_BUNDLE_ID: &str = "sh.zeron.app.zgx.dev";

struct Desktop {
    driver: CuaDriverHost,
    bundle_id: String,
    monitor: Arc<EscapeKillSwitchMonitor>,
    _lifecycle: desktop_events::DesktopLifecycleWatch,
}

struct Events {
    host: OnceLock<CuaDriverHost>,
}

impl EscapeMonitorSink for Events {
    fn physical_input(&self, input: PhysicalComputerInput) {
        if let Some(host) = self.host.get() {
            drop(host.physical_input(input));
        }
    }

    fn state_changed(&self, state: ComputerInputMonitorState) {
        if let Some(host) = self.host.get() {
            host.input_monitor_state_changed(state);
        }
    }

    fn error(&self, message: &str) {
        eprintln!("zeron-zgx: computer host: Escape monitor: {message}");
    }
}

#[derive(Clone, Copy)]
enum Served {
    Waiting,
    Registered,
    Refused(Duration),
}

thread_local! {
    static INSTALLED: Cell<bool> = const { Cell::new(false) };
    static DESKTOP: RefCell<Option<Rc<Desktop>>> = const { RefCell::new(None) };
    static WATCH: RefCell<Option<Watch>> = const { RefCell::new(None) };
}

fn runtime() -> &'static tokio::runtime::Runtime {
    static RUNTIME: OnceLock<tokio::runtime::Runtime> = OnceLock::new();
    RUNTIME.get_or_init(|| {
        tokio::runtime::Builder::new_multi_thread()
            .worker_threads(1)
            .thread_name("zeron-cua-app")
            .enable_all()
            .build()
            .expect("the computer host runtime")
    })
}

fn driver_binary() -> Option<PathBuf> {
    if let Some(path) = crate::dev::smoke_switch("ZERON_ZGX_CUA_DRIVER") {
        return Some(path.into());
    }
    let exe = std::env::current_exe().ok()?;
    let path = exe
        .parent()?
        .parent()?
        .join("Resources")
        .join("cua-driver")
        .join("cua-driver");
    path.is_file().then_some(path)
}

pub fn install() {
    if INSTALLED.with(|i| i.replace(true)) {
        return;
    }
    let _ = std::thread::Builder::new()
        .name("zeron-cua-sweep".into())
        .spawn(sweep_orphaned_cua_drivers);
    let Some(binary_path) = driver_binary() else {
        return;
    };
    let bundle_id =
        permissions::running_app_bundle_identifier().unwrap_or_else(|| DEV_BUNDLE_ID.into());
    match start(binary_path, bundle_id) {
        Ok(desktop) => DESKTOP.with(|d| *d.borrow_mut() = Some(Rc::new(desktop))),
        Err(error) => {
            eprintln!("zeron-zgx: computer host failed to start: {error}");
            return;
        }
    }
    retire_on_terminate();
    crate::engine::get().on_connect(|rpc| watch(rpc, RETRY_MIN));
}

// ⌘Q and the app menu's Quit send `terminate:`, which exits the process without returning from the event loop.
fn retire_on_terminate() {
    let block = RcBlock::new(|_: NonNull<NSNotification>| after_quit());
    let name = NSString::from_str("NSApplicationWillTerminateNotification");
    let observer = unsafe {
        NSNotificationCenter::defaultCenter().addObserverForName_object_queue_usingBlock(
            Some(&name),
            None,
            None,
            &block,
        )
    };
    std::mem::forget(observer);
}

fn start(binary_path: PathBuf, bundle_id: String) -> std::io::Result<Desktop> {
    let events = Arc::new(Events {
        host: OnceLock::new(),
    });
    let monitor = Arc::new(EscapeKillSwitchMonitor::start(events.clone())?);
    let mut options = CuaDriverHostOptions::new(
        binary_path,
        bundle_id.clone(),
        Box::new(|| Box::pin(async { permissions::start_permission_setup().map(|_| ()) })),
    );
    // zgx publishes no approval surfaces yet, so the agent never acts on this app's own windows.
    options.protected_surface = Some(Box::new(|| true));
    options.check_permissions = Some(Box::new({
        let events = events.clone();
        let monitor = monitor.clone();
        move |_force| {
            let events = events.clone();
            let monitor = monitor.clone();
            Box::pin(async move {
                let permissions = permissions::preflight_permissions();
                if permissions.input_monitoring == Some(true)
                    && monitor.state().error.as_deref() == Some(INPUT_MONITORING_REQUIRED)
                    && let Some(host) = events.host.get()
                    && host.is_input_monitor_requested().await
                {
                    monitor.refresh_denied_listener();
                    monitor.activate().await;
                }
                Ok(permissions)
            })
        }
    }));
    options.release_held_input = Some(Box::new(|| {
        Box::pin(async { release_held_input::release_held_input() })
    }));
    options.activate_input_monitor = Some(Box::new({
        let monitor = monitor.clone();
        move || {
            let monitor = monitor.clone();
            Box::pin(async move {
                monitor.activate().await;
                Ok(())
            })
        }
    }));
    options.input_monitor_state = Some(Box::new({
        let monitor = monitor.clone();
        move || monitor.state()
    }));
    options.on_input_monitor_armed_change = Some(Box::new({
        let monitor = monitor.clone();
        move |armed| monitor.set_armed(armed)
    }));
    // The driver says it from its own thread.
    let (touched, touches) = tokio::sync::mpsc::unbounded_channel();
    options.on_takeover = Some(Box::new(move |event| {
        let _ = touched.send(event);
    }));
    report_takeovers(touches);
    let driver = CuaDriverHost::new(options)?;
    let _ = events.host.set(driver.clone());
    let lifecycle = desktop_events::DesktopLifecycleWatch::start(
        Arc::new(driver.clone()),
        runtime().handle().clone(),
        Arc::new(|error| eprintln!("zeron-zgx: computer input pause failed: {error}")),
    );
    Ok(Desktop {
        driver,
        bundle_id,
        monitor,
        _lifecycle: lifecycle,
    })
}

// What is spawned ends with its window: each connection takes the listening up where that left it.
fn report_takeovers(touches: tokio::sync::mpsc::UnboundedReceiver<TakeoverEvent>) {
    let touches = Rc::new(tokio::sync::Mutex::new(touches));
    crate::engine::get().on_connect(move |_| {
        let touches = touches.clone();
        crate::engine::get().spawn(async move {
            let Ok(mut touches) = touches.try_lock() else {
                return;
            };
            while let Some(event) = touches.recv().await {
                let (chat, report) = match event {
                    TakeoverEvent::Paused { thread_id, .. } => (thread_id, ControlReport::TouchedApp),
                    TakeoverEvent::Resumed { thread_id } => (thread_id, ControlReport::LeftApp),
                };
                crate::browser_control::report(&chat, report);
            }
        });
    });
}

fn watch(rpc: &Rpc, backoff: Duration) {
    let Some(desktop) = DESKTOP.with(|d| d.borrow().clone()) else {
        return;
    };
    let served = Rc::new(Cell::new(Served::Waiting));
    let in_flight: Rc<RefCell<HashSet<String>>> = Rc::default();
    let (heard, again) = (rpc.clone(), rpc.clone());
    let (state, ended) = (served.clone(), in_flight.clone());
    let driver = desktop.driver.clone();
    let watch = rpc.watch_ending(
        "WatchComputerHostRequests",
        json!({ "bundleId": desktop.bundle_id }),
        move |item| match serde_json::from_value::<ComputerHostStreamItem>(item) {
            Ok(ComputerHostStreamItem::Registered { .. }) => state.set(Served::Registered),
            Ok(ComputerHostStreamItem::Refused { retry_after_ms }) => {
                state.set(Served::Refused(Duration::from_millis(retry_after_ms)));
            }
            Ok(ComputerHostStreamItem::Request(request)) => {
                let correlation_id = request.call.correlation_id.clone();
                in_flight.borrow_mut().insert(correlation_id.clone());
                let (rpc, driver, in_flight) = (heard.clone(), driver.clone(), in_flight.clone());
                crate::engine::get().spawn(async move {
                    let result = driver.request(request.call).await;
                    in_flight.borrow_mut().remove(&correlation_id);
                    let answered = rpc
                        .call(
                            "RespondComputerHostRequest",
                            json!({
                                "hostToken": request.host_token,
                                "correlationId": correlation_id,
                                "result": result,
                            }),
                        )
                        .await;
                    if let Err(error) = answered {
                        eprintln!("zeron-zgx: computer host reply dropped: {error}");
                    }
                });
            }
            Ok(ComputerHostStreamItem::Cancel { correlation_id, .. }) => {
                driver.cancel(&correlation_id);
            }
            Err(error) => eprintln!("zeron-zgx: unreadable computer host item: {error}"),
        },
        move |why| {
            for correlation_id in ended.borrow_mut().drain() {
                desktop.driver.cancel(&correlation_id);
            }
            if why == "closed" || why.starts_with("unknown method") {
                return;
            }
            let (wait, next) = match served.get() {
                Served::Registered => (RETRY_MIN, RETRY_MIN),
                Served::Refused(wait) => (wait, backoff),
                Served::Waiting => {
                    eprintln!("zeron-zgx: computer host registration: {why}");
                    (backoff, (backoff * 2).min(RETRY_MAX))
                }
            };
            crate::engine::get().spawn(async move {
                zgx::timer::sleep(wait).await;
                if !again.is_closed()
                    && crate::engine::get()
                        .current()
                        .is_some_and(|rpc| rpc.same(&again))
                {
                    watch(&again, next);
                }
            });
        },
    );
    WATCH.with(|w| *w.borrow_mut() = Some(watch));
}

pub fn after_quit() {
    WATCH.with(|w| w.borrow_mut().take());
    let Some(desktop) = DESKTOP.with(|d| d.borrow_mut().take()) else {
        return;
    };
    let disposing = desktop.driver.dispose();
    match runtime().block_on(async { tokio::time::timeout(RETIRE_BUDGET, disposing).await }) {
        Ok(Ok(())) => {}
        Ok(Err(error)) => {
            eprintln!("zeron-zgx: computer host retirement failed: {error}");
            release_after_failed_retire();
        }
        Err(_) => {
            eprintln!("zeron-zgx: computer host retirement timed out");
            release_after_failed_retire();
        }
    }
    desktop.monitor.dispose();
}

fn release_after_failed_retire() {
    if let Err(error) = release_held_input::release_held_input() {
        eprintln!("zeron-zgx: releasing held input after quit failed: {error}");
    }
}
