use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};

use serde_json::{Value as Json, json};
use zgx_desktop::WindowContext;
use zgx_script::{ScriptHost, Shared, Value};

use crate::engine;

#[derive(Default)]
struct TabSync {
    state: RefCell<Json>,
    shared: RefCell<Vec<(u64, Shared)>>,
    next_window: Cell<u64>,
    watching: Cell<bool>,
    watch: RefCell<Option<engine::rpc::Watch>>,
}

thread_local! {
    static TAB_SYNC: Rc<TabSync> = Rc::new(TabSync::default());
}

impl TabSync {
    fn value(&self) -> Value {
        let state = self.state.borrow();
        let value = json!({
            "heard": !state.is_null(),
            "synced": state["synced"].as_bool().unwrap_or(false),
            "layout": state["layout"],
        });
        Value::from_json(&value.to_string()).unwrap_or(Value::Nil)
    }

    fn heard(&self, item: Json) {
        if *self.state.borrow() == item {
            return;
        }
        *self.state.borrow_mut() = item;
        let value = self.value();
        for (_, shared) in self.shared.borrow().iter() {
            shared.set(value.clone());
        }
    }
}

pub fn install(cx: &mut WindowContext, host: &ScriptHost) {
    let t = TAB_SYNC.with(Rc::clone);
    let window = t.next_window.get();
    t.next_window.set(window + 1);
    t.shared
        .borrow_mut()
        .push((window, host.shared("tab_sync.state", t.value())));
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
            let heard = Rc::downgrade(&t);
            *t.watch.borrow_mut() = Some(rpc.watch("WatchDesktopTabs", json!({}), move |item| {
                if let Some(t) = heard.upgrade() {
                    t.heard(item);
                }
            }));
        });
    }
    host.async_action("tab_sync.share", |args| async move {
        let layout: Json = args
            .field("layout")
            .and_then(|v| serde_json::from_str(&v.to_json()).ok())
            .filter(Json::is_object)
            .ok_or("invalid")?;
        engine::get()
            .call(
                "Mutate",
                json!({ "op": "setDesktopTabs", "layout": layout }),
            )
            .await
            .map(|_| Value::Nil)
    });
}
