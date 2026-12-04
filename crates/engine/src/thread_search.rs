use std::collections::HashMap;

use icu_normalizer::DecomposingNormalizerBorrowed;
use serde::{Deserialize, Serialize};
use zeron_doc::{EntryProse, MessageRole};

use crate::doc_host::DocHost;

const SNIPPET_BEFORE: usize = 60;
const SNIPPET_AFTER: usize = 180;
const SUBAGENT_MARK: &str = "--sub--";

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SearchThreadsParams {
    pub chat_ids: Vec<String>,
    pub terms: Vec<String>,
    pub limit: usize,
    pub hits: usize,
    #[serde(default)]
    pub subagents: bool,
}

#[derive(Debug, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Hit {
    pub entry_id: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub subagent: Option<String>,
    pub role: MessageRole,
    pub created_at: i64,
    pub snippet: String,
}

#[derive(Debug, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ThreadMatch {
    pub chat_id: String,
    pub matched: Vec<String>,
    pub hit_count: usize,
    pub hits: Vec<Hit>,
}

#[derive(Debug, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Found {
    pub threads: Vec<ThreadMatch>,
    pub matched_threads: usize,
    pub searched: usize,
}

struct Source {
    subagent: Option<String>,
    prose: Vec<EntryProse>,
}

pub fn search(
    host: &DocHost,
    threads: &[(String, Option<String>)],
    params: &SearchThreadsParams,
) -> Found {
    let folded: Vec<String> = params.terms.iter().map(|term| fold(term)).collect();
    let mut subagents: HashMap<String, Vec<String>> = HashMap::new();
    if params.subagents {
        for doc_id in host.subagent_doc_ids() {
            if let Some((chat, _)) = doc_id.split_once(SUBAGENT_MARK) {
                subagents.entry(chat.to_owned()).or_default().push(doc_id);
            }
        }
    }
    let mut found: Vec<ThreadMatch> = threads
        .iter()
        .filter_map(|(chat_id, title)| {
            let mut sources = vec![Source {
                subagent: None,
                prose: host.transcript_prose(chat_id).unwrap_or_default(),
            }];
            for doc_id in subagents.get(chat_id).into_iter().flatten() {
                sources.push(Source {
                    subagent: Some(doc_id[chat_id.len() + SUBAGENT_MARK.len()..].to_owned()),
                    prose: host.transcript_prose(doc_id).unwrap_or_default(),
                });
            }
            match_thread(
                chat_id,
                title.as_deref(),
                &sources,
                &params.terms,
                &folded,
                params.hits,
            )
        })
        .collect();
    let matched_threads = found.len();
    found.sort_by_key(|thread| {
        (
            std::cmp::Reverse(thread.matched.len()),
            std::cmp::Reverse(thread.hit_count),
        )
    });
    found.truncate(params.limit);
    Found {
        threads: found,
        matched_threads,
        searched: threads.len(),
    }
}

fn match_thread(
    chat_id: &str,
    title: Option<&str>,
    sources: &[Source],
    terms: &[String],
    folded: &[String],
    hits: usize,
) -> Option<ThreadMatch> {
    let mut matched = vec![false; folded.len()];
    if let Some(title) = title {
        let title = fold(title);
        for (seen, term) in matched.iter_mut().zip(folded) {
            *seen |= !term.is_empty() && title.contains(term.as_str());
        }
    }
    let mut found: Vec<(usize, &Source, &EntryProse, usize)> = Vec::new();
    for source in sources {
        for entry in &source.prose {
            if entry.role == MessageRole::System {
                continue;
            }
            let text = fold(&entry.text);
            let mut distinct = 0;
            let mut first: Option<usize> = None;
            for (seen, term) in matched.iter_mut().zip(folded) {
                if term.is_empty() {
                    continue;
                }
                if let Some(at) = text.find(term.as_str()) {
                    *seen = true;
                    distinct += 1;
                    first = Some(first.map_or(at, |earlier| earlier.min(at)));
                }
            }
            if let Some(at) = first {
                found.push((distinct, source, entry, at));
            }
        }
    }
    if !matched.contains(&true) {
        return None;
    }
    let hit_count = found.len();
    let mut order: Vec<usize> = (0..found.len()).collect();
    let newest = |index: usize| (found[index].2.created_at, index);
    order.sort_by(|a, b| {
        found[*b]
            .0
            .cmp(&found[*a].0)
            .then(newest(*b).cmp(&newest(*a)))
    });
    order.truncate(hits);
    order.sort_by_key(|index| newest(*index));
    Some(ThreadMatch {
        chat_id: chat_id.to_owned(),
        matched: terms
            .iter()
            .zip(&matched)
            .filter(|(_, seen)| **seen)
            .map(|(term, _)| term.clone())
            .collect(),
        hit_count,
        hits: order
            .into_iter()
            .map(|index| {
                let (_, source, entry, at) = found[index];
                Hit {
                    entry_id: entry.id.clone(),
                    subagent: source.subagent.clone(),
                    role: entry.role,
                    created_at: entry.created_at,
                    snippet: snippet(&entry.text, char_at(&entry.text, at)),
                }
            })
            .collect(),
    })
}

fn fold_char(c: char, out: &mut String) {
    if c.is_ascii() {
        out.push(c.to_ascii_lowercase());
        return;
    }
    for part in DecomposingNormalizerBorrowed::new_nfd().normalize_iter(c.to_lowercase()) {
        match part {
            '\u{300}'..='\u{36f}' => {}
            'đ' => out.push('d'),
            other => out.push(other),
        }
    }
}

fn fold(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        fold_char(c, &mut out);
    }
    out
}

fn char_at(text: &str, folded_at: usize) -> usize {
    let mut piece = String::new();
    let mut len = 0;
    for (index, c) in text.chars().enumerate() {
        piece.clear();
        fold_char(c, &mut piece);
        len += piece.len();
        if len > folded_at {
            return index;
        }
    }
    0
}

fn snippet(text: &str, at: usize) -> String {
    let start = at.saturating_sub(SNIPPET_BEFORE);
    let mut rest = text.chars().skip(start);
    let body: String = rest.by_ref().take(SNIPPET_BEFORE + SNIPPET_AFTER).collect();
    let body = body.split_whitespace().collect::<Vec<_>>().join(" ");
    format!(
        "{}{body}{}",
        if start > 0 { "…" } else { "" },
        if rest.next().is_some() { "…" } else { "" }
    )
}
