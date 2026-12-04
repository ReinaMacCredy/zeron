use serde::{Deserialize, Serialize};
use zeron_doc::{EntryProse, MessageRole};

use crate::doc_host::DocHost;

const SNIPPET_BEFORE: usize = 60;
const SNIPPET_AFTER: usize = 180;

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SearchThreadsParams {
    pub chat_ids: Vec<String>,
    pub terms: Vec<String>,
    pub limit: usize,
    pub hits: usize,
}

#[derive(Debug, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Hit {
    pub entry_id: String,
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

pub fn search(
    host: &DocHost,
    threads: &[(String, Option<String>)],
    terms: &[String],
    limit: usize,
    hits: usize,
) -> Found {
    let lowered: Vec<String> = terms.iter().map(|term| term.to_lowercase()).collect();
    let mut found: Vec<ThreadMatch> = threads
        .iter()
        .filter_map(|(chat_id, title)| {
            let prose = host.transcript_prose(chat_id).unwrap_or_default();
            match_thread(chat_id, title.as_deref(), &prose, terms, &lowered, hits)
        })
        .collect();
    let matched_threads = found.len();
    found.sort_by_key(|thread| std::cmp::Reverse(thread.matched.len()));
    found.truncate(limit);
    Found {
        threads: found,
        matched_threads,
        searched: threads.len(),
    }
}

fn match_thread(
    chat_id: &str,
    title: Option<&str>,
    prose: &[EntryProse],
    terms: &[String],
    lowered: &[String],
    hits: usize,
) -> Option<ThreadMatch> {
    let mut matched = vec![false; lowered.len()];
    if let Some(title) = title {
        let title = title.to_lowercase();
        for (seen, term) in matched.iter_mut().zip(lowered) {
            *seen |= title.contains(term.as_str());
        }
    }
    let mut found: Vec<(usize, usize, usize)> = Vec::new();
    for (index, entry) in prose.iter().enumerate() {
        if entry.role == MessageRole::System {
            continue;
        }
        let text = entry.text.to_lowercase();
        let mut distinct = 0;
        let mut first: Option<usize> = None;
        for (seen, term) in matched.iter_mut().zip(lowered) {
            if let Some(at) = text.find(term.as_str()) {
                *seen = true;
                distinct += 1;
                first = Some(first.map_or(at, |earlier| earlier.min(at)));
            }
        }
        if let Some(at) = first {
            found.push((distinct, index, text[..at].chars().count()));
        }
    }
    if !matched.contains(&true) {
        return None;
    }
    let hit_count = found.len();
    found.sort_by(|a, b| b.0.cmp(&a.0).then(b.1.cmp(&a.1)));
    found.truncate(hits);
    found.sort_by_key(|hit| hit.1);
    Some(ThreadMatch {
        chat_id: chat_id.to_owned(),
        matched: terms
            .iter()
            .zip(&matched)
            .filter(|(_, seen)| **seen)
            .map(|(term, _)| term.clone())
            .collect(),
        hit_count,
        hits: found
            .into_iter()
            .map(|(_, index, at)| {
                let entry = &prose[index];
                Hit {
                    entry_id: entry.id.clone(),
                    role: entry.role,
                    created_at: entry.created_at,
                    snippet: snippet(&entry.text, at),
                }
            })
            .collect(),
    })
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
