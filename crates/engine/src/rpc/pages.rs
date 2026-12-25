use zeron_proto::html_render::{
    PageNewsParams, PublishHtmlRenderParams, RENDERED_MESSAGE, RenderInput, SharePageParams,
    also_shown, render_request, rendered_message, taken_message, title_key,
};

use super::*;

fn failed(err: impl std::fmt::Display) -> RpcError {
    RpcError::Failed(err.to_string())
}

// (Run by `deep`: in the dispatcher their futures overflowed a worker's stack in debug builds.)
impl EngineRpc {
    pub(super) async fn publish_html_render(
        &self,
        params: serde_json::Value,
    ) -> Result<RpcReply, RpcError> {
        let p: PublishHtmlRenderParams = parse_params(params)?;
        if self
            .sessions
            .computer_run(&p.chat_id, &p.run_secret)
            .is_none()
        {
            return Err(RpcError::Failed(
                "html_render needs this chat's live Zeron run".into(),
            ));
        }
        let close: Vec<String> = p
            .close
            .iter()
            .map(|t| t.trim().to_owned())
            .filter(|t| !t.is_empty())
            .collect();
        let thread = p.thread.as_deref().map(str::trim).filter(|t| !t.is_empty());
        let input = render_request(
            p.html.as_deref(),
            p.path.as_deref(),
            p.url.as_deref(),
            thread,
            &close,
        )
        .map_err(RpcError::BadParams)?;
        let audience = match input {
            Some(input) => self
                .doc_host
                .page_audience(
                    &p.chat_id,
                    p.in_opener,
                    &p.title,
                    &close,
                    matches!(input, RenderInput::Url(_)),
                )
                .map_err(failed)?,
            None => Vec::new(),
        };
        let handle = self.doc_host.open(&p.chat_id).map_err(failed)?;
        if !close.is_empty() {
            let entries = handle.doc().read_entries().map_err(failed)?;
            crate::html_render::check_close(&entries, &close).map_err(RpcError::BadParams)?;
        }
        if let Some(thread) = thread {
            let title = Some(p.title.trim().to_owned()).filter(|t| !t.is_empty());
            let page = self
                .doc_host
                .take_page(&p.chat_id, thread, title)
                .await
                .map_err(failed)?;
            if !close.is_empty() {
                self.doc_host
                    .close_pages(&p.chat_id, &close)
                    .map_err(failed)?;
            }
            self.sessions
                .bind_html_render(&p.chat_id, thread, page.clone());
            return RpcReply::value(&serde_json::json!({
                "message": taken_message(&page),
                "htmlRender": page,
            }));
        }
        let Some(input) = input else {
            self.doc_host
                .close_pages(&p.chat_id, &close)
                .map_err(failed)?;
            let entries = handle.doc().read_entries().map_err(failed)?;
            let open = crate::html_render::open_pages(&entries);
            return RpcReply::value(&serde_json::json!({
                "message": format!("Closed. {}", crate::html_render::open_pages_words(&open)),
                "openPages": open,
            }));
        };
        let mut message = RENDERED_MESSAGE.to_owned();
        let mut page = match input {
            RenderInput::Url(url) => {
                crate::html_render::live_page(url, &p.title, p.height).map_err(failed)?
            }
            RenderInput::Html(_) | RenderInput::Path(_) => {
                let html = match input {
                    RenderInput::Path(path) => self.chat_page(&p.chat_id, path.to_owned()).await?,
                    _ => p.html.clone().unwrap_or_default(),
                };
                message = rendered_message(&html);
                let uploads = self.uploads.clone();
                let (chat_id, title, height) = (p.chat_id.clone(), p.title.clone(), p.height);
                let (page, holders) = tokio::task::spawn_blocking(move || {
                    let page =
                        crate::html_render::publish(&uploads, &chat_id, &html, &title, height)?;
                    let holders = crate::html_render::holders(&uploads, &page);
                    Ok::<_, crate::html_render::PrepareError>((page, holders))
                })
                .await
                .map_err(failed)?
                .map_err(failed)?;
                self.doc_host
                    .check_copy(&p.chat_id, &page, holders)
                    .map_err(failed)?;
                page
            }
        };
        let key = match input {
            RenderInput::Html(html) => html,
            RenderInput::Path(_) => p.path.as_deref().unwrap_or_default(),
            RenderInput::Url(_) => p.url.as_deref().unwrap_or_default(),
        };
        if !close.is_empty() {
            self.doc_host
                .close_pages(&p.chat_id, &close)
                .map_err(failed)?;
        }
        self.doc_host
            .make_way(&p.chat_id, &page.title)
            .map_err(failed)?;
        page.shown_in = audience;
        if !page.shown_in.is_empty() {
            message.push_str(&also_shown(&self.doc_host.chat_names(&page.shown_in)));
        }
        let entries = handle.doc().read_entries().map_err(failed)?;
        let shown = title_key(&page.title);
        let mut open = crate::html_render::open_pages(&entries);
        open.retain(|p| title_key(&p.title) != shown);
        if !page.groups.is_empty() {
            open.push(crate::html_render::OpenPage {
                title: page.title.clone(),
                groups_left: page.groups.clone(),
            });
        }
        self.sessions
            .bind_html_render(&p.chat_id, key, page.clone());
        self.doc_host.announce_page(&p.chat_id, &page);
        RpcReply::value(&serde_json::json!({
            "htmlRender": page,
            "message": message,
            "openPages": open,
        }))
    }

    pub(super) fn share_page(&self, params: serde_json::Value) -> Result<RpcReply, RpcError> {
        let p: SharePageParams = parse_params(params)?;
        let known = |id: &str| matches!(self.workspace.chat(id), Ok(Some(chat)) if !chat.is_system() && !zeron_proto::is_supervisor_chat(id));
        if !self.doc_host.is_host(&p.chat_id) || !known(&p.chat_id) || !known(&p.to) {
            return Err(RpcError::BadParams("no such chat here".into()));
        }
        RpcReply::value(&self.doc_host.share_page(&p).map_err(failed)?)
    }

    pub(super) async fn page_news(&self, params: serde_json::Value) -> Result<RpcReply, RpcError> {
        let p: PageNewsParams = parse_params(params)?;
        let open = self.doc_host.hear_page_news(p).await.map_err(failed)?;
        RpcReply::value(&serde_json::json!({ "open": open }))
    }
}
