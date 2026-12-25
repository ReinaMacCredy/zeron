//! What a view laid out of a chat, for the next view of that chat. It lies beside the loaded chat in the core and goes
//! when the chat is unloaded. A view takes it away: a second one of the same chat beside it starts from nothing.

use std::sync::Arc;

use zeron_text::WidthCache;

use super::markdown::{MathFailures, MathSettings};
use super::rows::RowBuilder;
use super::source::Source;
use super::style::Typography;
use super::{LayoutFrame, TextSystem, Worker};
use crate::client_ffi::CoreClient;

struct Kept {
    text: Arc<TextSystem>,
    labels_rev: u64,
    zone: i32,
    cwd: Option<String>,
    /// The rows name its styles by their place in its table.
    typo: Typography,
    cache: WidthCache,
    builder: RowBuilder,
    math: MathSettings,
    math_failures: MathFailures,
    frame: Arc<LayoutFrame>,
}

fn cwd_of(source: &Source) -> Option<String> {
    source.client.client().chat(source.handle.chat_id())?.cwd
}

impl Worker {
    pub(super) fn take_over(&mut self, source: &Source) {
        if !self.shared.frame.lock().unwrap().rows.is_empty() {
            return;
        }
        let Some(kept) = source
            .handle
            .take_layout()
            .and_then(|kept| kept.downcast::<Kept>().ok())
        else {
            return;
        };
        if !Arc::ptr_eq(&kept.text, &self.text)
            || kept.labels_rev != zeron_client::catalog::labels_rev()
            || kept.zone != super::seams::zone()
            || kept.cwd != cwd_of(source)
        {
            return;
        }
        let (scale, math, hidden) = (self.typo.scale, self.math, self.builder.runs.hidden);
        self.labels_rev = kept.labels_rev;
        self.zone = kept.zone;
        self.typo = kept.typo;
        self.cache = kept.cache;
        self.builder = kept.builder;
        self.builder.runs.hidden = hidden;
        self.math = kept.math;
        self.math_failures = kept.math_failures;
        self.before = Some(kept.frame);
        self.set_math(math);
        // Without a width nobody has told the scale yet either.
        if self.width > 0.0 {
            self.set_scale(scale);
        }
    }

    pub(super) fn leave(mut self) {
        let Some(source) = self.source.take() else {
            return;
        };
        let frame = self.shared.frame.lock().unwrap().clone();
        if frame.rows.is_empty() {
            return;
        }
        self.builder.put_away();
        let kept = Kept {
            text: self.text,
            labels_rev: self.labels_rev,
            zone: self.zone,
            cwd: cwd_of(&source),
            typo: self.typo,
            cache: self.cache,
            builder: self.builder,
            math: self.math,
            math_failures: self.math_failures,
            frame,
        };
        source.handle.keep_layout(Box::new(kept));
    }
}

/// Memory is short: what no view shows is laid out again at the chat's next visit.
#[uniffi::export]
pub fn drop_kept_layouts(client: Arc<CoreClient>) {
    client.client().drop_layouts();
}
