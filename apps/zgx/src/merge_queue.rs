//! The projects whose merge queue waits for the person (`WatchMergeQueueWaits`)
//! as `merge_queue.waits`, a list of space ids: the rail's dot on Git.

use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};

use serde_json::{Value as Json, json};
use zgx_desktop::WindowContext;
use zgx_script::{ScriptHost, Shared, Value};

use crate::engine;

#[derive(Default)]
struct Waits {
    value: RefCell<Option<Value>>,
    shared: RefCell<Vec<(u64, Shared)>>,
    next_window: Cell<u64>,
    watching: Cell<bool>,
    watch: RefCell<Option<engine::rpc::Watch>>,
}

thread_local! {
    static WAITS: Rc<Waits> = Rc::new(Waits::default());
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

impl Waits {
    fn value(&self) -> Value {
        self.value
            .borrow()
            .clone()
            .unwrap_or_else(|| ids(&Json::Null))
    }

    fn publish(&self, value: Value) {
        *self.value.borrow_mut() = Some(value.clone());
        for (_, shared) in self.shared.borrow().iter() {
            shared.set(value.clone());
        }
    }
}

pub fn install(cx: &mut WindowContext, host: &ScriptHost) {
    let w = WAITS.with(Rc::clone);
    let window = w.next_window.get();
    w.next_window.set(window + 1);
    w.shared
        .borrow_mut()
        .push((window, host.shared("merge_queue.waits", w.value())));
    let me = Rc::downgrade(&w);
    cx.on_closed(move || {
        if let Some(w) = me.upgrade() {
            w.shared.borrow_mut().retain(|(at, _)| *at != window);
        }
    });
    if !w.watching.replace(true) {
        let weak = Rc::downgrade(&w);
        engine::get().on_connect(move |rpc| {
            let Some(w) = weak.upgrade() else { return };
            let (heard, ended) = (Rc::downgrade(&w), Rc::downgrade(&w));
            // An engine from before it ends the watch at once: no dot, and no retry until it reconnects.
            *w.watch.borrow_mut() = Some(rpc.watch_ending(
                "WatchMergeQueueWaits",
                json!({}),
                move |item| {
                    if let Some(w) = heard.upgrade() {
                        w.publish(ids(&item));
                    }
                },
                move |_| {
                    if let Some(w) = ended.upgrade() {
                        w.publish(ids(&Json::Null));
                    }
                },
            ));
        });
    }
}
