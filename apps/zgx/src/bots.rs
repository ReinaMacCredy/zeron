use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};

use serde_json::{Value as Json, json};
use zgx_desktop::WindowContext;
use zgx_script::{ScriptHost, Shared, Value};

use crate::auth::text;
use crate::engine;

#[derive(Default)]
struct Bots {
    list: RefCell<Json>,
    ready: Cell<bool>,
    shared: RefCell<Vec<(u64, Shared)>>,
    next_window: Cell<u64>,
    watching: Cell<bool>,
    watch: RefCell<Option<crate::engine::rpc::Watch>>,
}

thread_local! {
    static BOTS: Rc<Bots> = Rc::new(Bots::default());
}

fn shaped(bot: &Json) -> Json {
    let saved = zeron_proto::BotAvatar {
        frame: bot["avatar"]["frame"].as_str().unwrap_or_default().to_owned(),
        color: bot["avatar"]["color"].as_str().unwrap_or_default().to_owned(),
        ..Default::default()
    };
    let (shape, color, _) = saved.blob(bot["id"].as_str().unwrap_or_default());
    json!({
        "id": bot["id"],
        "name": bot["name"],
        "chat": bot["chatId"],
        "avatar": {
            "frame": shape,
            "color": color,
            "image": bot["avatar"]["image"],
        },
        "pinned": bot["pinned"].as_bool().unwrap_or(false),
        "archived": bot["archived"].as_bool().unwrap_or(false),
        "unread": bot["unread"].as_bool().unwrap_or(false),
        "template": bot["template"],
        "harness": bot["harness"],
        "model": bot["model"],
        "reasoning": bot["reasoning"],
        "access": bot["access"],
        "instructions": bot["instructions"],
        "draft": bot["draft"].as_bool().unwrap_or(false),
        "project": bot["spaceId"],
        "schedules": bot["schedules"].as_bool().unwrap_or(false),
        "memory": bot["memory"].as_bool().unwrap_or(false),
        "created": bot["createdAt"],
        "home": bot["homeDeviceId"],
    })
}

impl Bots {
    fn value(&self) -> Value {
        let bots: Vec<Json> = self
            .list
            .borrow()
            .as_array()
            .into_iter()
            .flatten()
            .map(shaped)
            .collect();
        let state = if self.ready.get() { "ready" } else { "idle" };
        Value::from_json(&json!({ "state": state, "bots": bots }).to_string()).unwrap_or(Value::Nil)
    }

    fn publish(&self) {
        let value = self.value();
        for (_, shared) in self.shared.borrow().iter() {
            shared.set(value.clone());
        }
    }

    fn heard(self: &Rc<Self>, item: Json) {
        *self.list.borrow_mut() = item;
        self.ready.set(true);
        self.publish();
    }

    fn find(&self, id: &str) -> Option<Json> {
        self.list
            .borrow()
            .as_array()?
            .iter()
            .find(|b| b["id"].as_str() == Some(id))
            .cloned()
    }
}

fn json_of(value: Option<&Value>) -> Json {
    value
        .filter(|v| !matches!(v, Value::Nil))
        .and_then(|v| serde_json::from_str(&v.to_json()).ok())
        .unwrap_or(Json::Null)
}

fn avatar_of(args: &Value) -> Option<Json> {
    let avatar = json_of(args.field("avatar"));
    avatar.is_object().then(|| {
        json!({
            "glyph": avatar["glyph"].as_str().unwrap_or_default(),
            "frame": avatar["frame"].as_str().unwrap_or_default(),
            "color": avatar["color"].as_str().unwrap_or_default(),
            "image": avatar["image"].as_str().filter(|i| !i.is_empty()),
        })
    })
}

async fn mutate(params: Json) -> Result<Value, String> {
    engine::get()
        .call("Mutate", params)
        .await
        .map(|_| Value::Nil)
}

pub(crate) fn find(id: &str) -> Option<Json> {
    BOTS.with(|bots| bots.find(id))
}

fn marks_of(args: &Value) -> Json {
    let mut patch = json!({});
    for key in ["pinned", "archived", "unread", "draft", "schedules", "memory"] {
        if let Some(v) = args.field(key).filter(|v| !matches!(v, Value::Nil)) {
            patch[key] = json!(v.truthy());
        }
    }
    patch
}

const IMAGE_MAX_BYTES: u64 = 5 * 1024 * 1024;
/// The avatar's screen, which shows through an image's clear parts.
const SCREEN: [u8; 3] = [0x11, 0x11, 0x11];

fn avatar_image(path: &str) -> Result<String, String> {
    use base64::Engine as _;
    if !std::path::Path::new(path).is_absolute() {
        return Err("invalid".into());
    }
    let meta = std::fs::metadata(path).map_err(|_| "not_found".to_string())?;
    if meta.len() > IMAGE_MAX_BYTES {
        return Err("too_large".into());
    }
    let bytes = std::fs::read(path).map_err(|_| "failed".to_string())?;
    let decoded = zgx_gpu::assets::decode_image(&bytes).map_err(|_| "invalid".to_string())?;
    let (w, h) = (decoded.width(), decoded.height());
    let rgba = image::RgbaImage::from_raw(w, h, decoded.pixels().to_vec()).ok_or("invalid")?;
    let side = w.min(h).max(1);
    let square =
        image::imageops::crop_imm(&rgba, (w - side) / 2, (h - side) / 2, side, side).to_image();
    for target in [128u32, 96, 64, 48] {
        let sized = if side > target {
            image::imageops::resize(
                &square,
                target,
                target,
                image::imageops::FilterType::Lanczos3,
            )
        } else {
            square.clone()
        };
        let mut rgb = image::RgbImage::new(sized.width(), sized.height());
        for (to, from) in rgb.pixels_mut().zip(sized.pixels()) {
            let a = u32::from(from[3]);
            for c in 0..3 {
                to[c] = ((u32::from(from[c]) * a + u32::from(SCREEN[c]) * (255 - a)) / 255) as u8;
            }
        }
        for quality in [85u8, 70, 55] {
            let mut jpeg = Vec::new();
            image::codecs::jpeg::JpegEncoder::new_with_quality(&mut jpeg, quality)
                .encode_image(&rgb)
                .map_err(|_| "failed".to_string())?;
            let url = format!(
                "data:image/jpeg;base64,{}",
                base64::engine::general_purpose::STANDARD.encode(&jpeg)
            );
            if url.len() <= zeron_proto::BotAvatar::MAX_IMAGE_BYTES {
                return Ok(url);
            }
        }
    }
    Err("too_large".into())
}

pub fn install(cx: &mut WindowContext, host: &ScriptHost) {
    let t = BOTS.with(Rc::clone);
    let window = t.next_window.get();
    t.next_window.set(window + 1);
    t.shared
        .borrow_mut()
        .push((window, host.shared("bots.list", t.value())));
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
            *t.watch.borrow_mut() = Some(rpc.watch("WatchBots", json!({}), move |item| {
                if let Some(t) = heard.upgrade() {
                    t.heard(item);
                }
            }));
        });
    }
    host.async_action("bots.image", |args| async move {
        let path = args.field("path").map(text).unwrap_or_default();
        let (tx, mut rx) = zgx::task::latest();
        std::thread::spawn(move || {
            tx.send(avatar_image(&path));
        });
        rx.recv()
            .await
            .ok_or("failed")?
            .map(|url| Value::from(url.as_str()))
    });
    host.async_action("bots.create", |args| { let allowed = crate::plugins::preview::refuse("bots.create"); async move {
        allowed?;
        let field = |key: &str| args.field(key).map(text).filter(|s| !s.is_empty());
        let name = field("name").unwrap_or_default();
        if name.trim().is_empty() {
            return Err("empty".to_string());
        }
        let picks = args.field("picks").cloned().unwrap_or(Value::Nil);
        let mut config = crate::chat::draft_config(&picks);
        if config["harness"].is_null() {
            return Err("no agent".to_string());
        }
        if let Some(instructions) = field("instructions") {
            config["instructions"] = json!(instructions);
        }
        let id = crate::sessions::new_id();
        let mut params = json!({ "op": "createBot", "botId": id, "name": name, "config": config });
        if let Some(avatar) = avatar_of(&args) {
            params["avatar"] = avatar;
        }
        if let Some(project) = field("project") {
            params["spaceId"] = json!(project);
        }
        for key in ["draft", "schedules", "memory"] {
            params[key] = json!(args.field(key).is_some_and(Value::truthy));
        }
        mutate(params).await?;
        Ok(Value::from_json(&json!({ "id": id }).to_string()).unwrap_or(Value::Nil))
    } });
    let a = t.clone();
    host.async_action("bots.update", move |args| {
        let a = a.clone();
        { let allowed = crate::plugins::preview::refuse("bots.update"); async move {
            allowed?;
            let id = args.field("id").map(text).unwrap_or_default();
            let mut patch = marks_of(&args);
            if let Some(avatar) = avatar_of(&args) {
                patch["avatar"] = avatar;
            }
            if let Some(project) = args.field("project").filter(|v| !matches!(v, Value::Nil)) {
                patch["spaceId"] = json!(text(project));
            }
            let name = args
                .field("name")
                .map(text)
                .filter(|n| !n.trim().is_empty());
            let instructions = args
                .field("instructions")
                .filter(|v| !matches!(v, Value::Nil))
                .map(text);
            let picks = args.field("picks").filter(|v| !matches!(v, Value::Nil));
            if name.is_some() || instructions.is_some() || picks.is_some() {
                let bot = a.find(&id).ok_or("missing")?;
                let mut profile = json!({
                    "name": bot["name"],
                    "harness": bot["harness"],
                    "model": bot["model"],
                    "reasoning": bot["reasoning"],
                    "access": bot["access"],
                    "modelOptions": bot.get("modelOptions").cloned().unwrap_or(json!({})),
                    "notes": bot.get("notes").cloned().unwrap_or(json!("")),
                    "instructions": bot.get("instructions").cloned().unwrap_or(json!("")),
                    "disabledTools": bot.get("disabledTools").cloned().unwrap_or(json!([])),
                });
                if let Some(name) = name {
                    profile["name"] = json!(name);
                }
                if let Some(instructions) = instructions {
                    profile["instructions"] = json!(instructions);
                }
                if let Some(picks) = picks {
                    let config = crate::chat::draft_config(picks);
                    if config["harness"].is_null() {
                        return Err("no agent".to_string());
                    }
                    for key in ["harness", "model", "reasoning", "access", "modelOptions"] {
                        profile[key] = config.get(key).cloned().unwrap_or(Json::Null);
                    }
                }
                patch["profile"] = profile;
            }
            mutate(json!({ "op": "updateBot", "botId": id, "patch": patch })).await
        } }
    });
    host.async_action("bots.move", |args| { let allowed = crate::plugins::preview::refuse("bots.move"); async move {
        allowed?;
        let field = |key: &str| args.field(key).map(text).unwrap_or_default();
        let moved = engine::get()
            .call("MoveBot", json!({ "botId": field("id"), "toDeviceId": field("device") }))
            .await
            .map_err(|error| crate::sessions::work_words(&error))?;
        Ok(moved["homeDeviceId"].as_str().map_or(Value::Nil, Value::from))
    } });
    host.async_action("bots.delete", |args| { let allowed = crate::plugins::preview::refuse("bots.delete"); async move {
        allowed?;
        let id = args.field("id").map(text).unwrap_or_default();
        mutate(json!({ "op": "deleteBot", "botId": id })).await
    } });
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A photo as noisy as film, so no JPEG of it is small.
    fn photo(dir: &std::path::Path, w: u32, h: u32) -> String {
        let mut seed = 0x2545_f491u32;
        let rgb = image::RgbImage::from_fn(w, h, |_, _| {
            seed ^= seed << 13;
            seed ^= seed >> 17;
            seed ^= seed << 5;
            image::Rgb([seed as u8, (seed >> 8) as u8, (seed >> 16) as u8])
        });
        let mut jpeg = Vec::new();
        image::codecs::jpeg::JpegEncoder::new_with_quality(&mut jpeg, 95)
            .encode_image(&rgb)
            .unwrap();
        let path = dir.join("photo.jpg");
        std::fs::write(&path, jpeg).unwrap();
        path.to_string_lossy().into_owned()
    }

    #[test]
    fn an_uploaded_image_becomes_a_square_jpeg_small_enough_to_sync() {
        use base64::Engine as _;
        let dir = tempfile::tempdir().unwrap();
        let url = avatar_image(&photo(dir.path(), 900, 600)).unwrap();
        assert!(
            url.len() <= zeron_proto::BotAvatar::MAX_IMAGE_BYTES,
            "{} bytes",
            url.len()
        );
        let data = url.strip_prefix("data:image/jpeg;base64,").unwrap();
        let jpeg = base64::engine::general_purpose::STANDARD
            .decode(data)
            .unwrap();
        let back = zgx_gpu::assets::decode_image(&jpeg).unwrap();
        assert_eq!(back.width(), back.height());
        assert!(back.width() <= 128);
    }

    #[test]
    fn a_file_that_is_no_image_too_big_or_not_there_is_refused_by_name() {
        let dir = tempfile::tempdir().unwrap();
        let text = dir.path().join("notes.png");
        std::fs::write(&text, b"not an image").unwrap();
        assert_eq!(avatar_image(&text.to_string_lossy()), Err("invalid".into()));
        let big = dir.path().join("big.png");
        std::fs::write(&big, vec![0u8; IMAGE_MAX_BYTES as usize + 1]).unwrap();
        assert_eq!(
            avatar_image(&big.to_string_lossy()),
            Err("too_large".into())
        );
        assert_eq!(
            avatar_image(&dir.path().join("gone.png").to_string_lossy()),
            Err("not_found".into())
        );
        assert_eq!(avatar_image("photo.png"), Err("invalid".into()));
    }
}
