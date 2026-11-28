use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};

use serde_json::{Value as Json, json};
use zgx_desktop::WindowContext;
use zgx_script::{ScriptHost, Shared, Value};

use crate::auth::text;
use crate::engine;
use crate::tasks::strings;

#[derive(Default)]
struct Takeover {
    value: RefCell<Option<Value>>,
    shared: RefCell<Vec<(u64, Shared)>>,
    next_window: Cell<u64>,
    watching: Cell<bool>,
    watch: RefCell<Option<engine::rpc::Watch>>,
    tabs: RefCell<Option<Json>>,
}

thread_local! {
    static TAKEOVER: Rc<Takeover> = Rc::new(Takeover::default());
}

fn ids(v: &Json) -> Value {
    Value::List(
        v.as_array()
            .into_iter()
            .flatten()
            .filter_map(Json::as_str)
            .map(Value::from)
            .collect::<Vec<_>>()
            .into(),
    )
}

fn state_of(item: &Json) -> Value {
    Value::record([
        (
            "holder",
            item["holder"].as_str().map_or(Value::Nil, Value::from),
        ),
        ("managed", ids(&item["managed"])),
        ("person", ids(&item["person"])),
        ("close", ids(&item["closeTabs"])),
    ])
}

fn send(rpc: engine::rpc::Rpc, method: &'static str, params: Json) {
    engine::get().spawn(async move {
        let _ = rpc.call(method, params).await;
    });
}

fn report(method: &'static str, params: Json) {
    if let Some(rpc) = engine::get().current() {
        send(rpc, method, params);
    }
}

impl Takeover {
    fn value(&self) -> Value {
        self.value
            .borrow()
            .clone()
            .unwrap_or_else(|| state_of(&Json::Null))
    }

    fn publish(&self, value: Value) {
        *self.value.borrow_mut() = Some(value.clone());
        for (_, shared) in self.shared.borrow().iter() {
            shared.set(value.clone());
        }
    }
}

pub fn install(cx: &mut WindowContext, host: &ScriptHost) {
    let t = TAKEOVER.with(Rc::clone);
    let window = t.next_window.get();
    t.next_window.set(window + 1);
    t.shared
        .borrow_mut()
        .push((window, host.shared("takeover", t.value())));
    let me = Rc::downgrade(&t);
    cx.on_closed(move || {
        if let Some(t) = me.upgrade() {
            t.shared.borrow_mut().retain(|(w, _)| *w != window);
        }
    });
    if !t.watching.replace(true) {
        let weak = Rc::downgrade(&t);
        engine::get().on_connect(move |rpc| {
            let Some(t) = weak.upgrade() else { return };
            let (heard, ended) = (Rc::downgrade(&t), Rc::downgrade(&t));
            *t.watch.borrow_mut() = Some(rpc.watch_ending(
                "WatchTakeover",
                json!({}),
                move |item| {
                    if let Some(t) = heard.upgrade() {
                        t.publish(state_of(&item));
                    }
                },
                move |_| {
                    if let Some(t) = ended.upgrade() {
                        t.publish(state_of(&Json::Null));
                    }
                },
            ));
            if let Some(tabs) = t.tabs.borrow().clone() {
                send(rpc.clone(), "ReportTabs", tabs);
            }
        });
    }
    let me = t.clone();
    host.action("takeover.tabs", move |args| {
        if crate::plugins::preview::refuse("takeover.tabs").is_err() {
            return;
        }
        let tabs = json!({
            "open": strings(args.field("open")),
            "pinned": strings(args.field("pinned")),
            "viewing": strings(args.field("viewing")),
        });
        *me.tabs.borrow_mut() = Some(tabs.clone());
        report("ReportTabs", tabs);
    });
    host.action("takeover.typing", |id| {
        let id = text(&id);
        if !id.is_empty() && crate::plugins::preview::refuse("takeover.typing").is_ok() {
            report("ReportPersonTyping", json!({ "chatId": id }));
        }
    });
    host.async_action("takeover.release", |_| {
        let allowed = crate::plugins::preview::refuse("takeover.release");
        async move {
            allowed?;
            engine::get()
                .call("SetTakeover", json!({ "on": false }))
                .await
                .map(|_| Value::Nil)
        }
    });
}
