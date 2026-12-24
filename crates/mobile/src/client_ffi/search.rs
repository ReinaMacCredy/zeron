use std::sync::Arc;

use zeron_client as zc;

use super::tasks::TaskRow;
use super::{CoreClient, SearchHit};

#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct ProjectHit {
    pub id: String,
    pub name: String,
    pub color_index: u32,
    pub device_id: String,
    pub device_name: Option<String>,
    pub threads: u32,
}

#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct DocsHit {
    pub id: String,
    pub title: String,
    pub snippet: String,
}

/// What the phone can answer by itself, at once.
#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct SearchGroups {
    pub threads: Vec<SearchHit>,
    pub projects: Vec<ProjectHit>,
    pub tasks: Vec<TaskRow>,
    pub docs: Vec<DocsHit>,
    /// Computers that are off: the words in their threads and their files are not searched.
    pub off: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct MessageHit {
    pub chat_id: String,
    pub entry_id: String,
    pub snippet: String,
    pub from_person: bool,
    pub created_at_ms: i64,
    pub count: u32,
}

#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct MessagePage {
    pub hits: Vec<MessageHit>,
    pub more: bool,
    pub unreached: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct FileHit {
    pub path: String,
    pub project_id: String,
    pub project_name: String,
    pub device_id: String,
    pub device_name: String,
}

/// One query's walk through the words in threads, newest thread first.
#[derive(uniffi::Object)]
pub struct MessageSearch(Arc<zc::MessageSearch>);

#[uniffi::export]
impl MessageSearch {
    pub async fn next(&self) -> MessagePage {
        let search = self.0.clone();
        let page = zc::runtime::run(async move { Ok(search.next().await) })
            .await
            .unwrap_or_default();
        MessagePage {
            hits: page
                .hits
                .into_iter()
                .map(|hit| MessageHit {
                    chat_id: hit.chat_id,
                    entry_id: hit.entry_id,
                    snippet: hit.snippet,
                    from_person: hit.from_person,
                    created_at_ms: hit.created_at_ms,
                    count: hit.count,
                })
                .collect(),
            more: page.more,
            unreached: page.unreached,
        }
    }
}

#[uniffi::export]
impl CoreClient {
    pub fn search_groups(&self, query: String, threads: u32) -> SearchGroups {
        let snapshot = self.client.workspace();
        SearchGroups {
            threads: snapshot
                .search(&query, threads as usize)
                .iter()
                .map(Into::into)
                .collect(),
            projects: snapshot
                .search_projects(&query)
                .iter()
                .map(|project| ProjectHit {
                    id: project.id.clone(),
                    name: project.name.clone(),
                    color_index: project.color_index,
                    device_id: project.device_id.clone(),
                    device_name: project.device_name.clone(),
                    threads: project.sessions.len() as u32,
                })
                .collect(),
            tasks: snapshot
                .search_tasks(&query)
                .iter()
                .map(Into::into)
                .collect(),
            docs: zeron_docs::docs()
                .search(&query)
                .into_iter()
                .map(|hit| DocsHit {
                    id: hit.article.id.clone(),
                    title: hit.article.title.clone(),
                    snippet: hit.snippet,
                })
                .collect(),
            off: snapshot.unsearched_devices(),
        }
    }

    pub fn search_messages(&self, query: String) -> Arc<MessageSearch> {
        Arc::new(MessageSearch(Arc::new(self.client.search_messages(&query))))
    }

    pub async fn search_recent_files(&self, query: String) -> Vec<FileHit> {
        let client = self.client.clone();
        zc::runtime::run(async move { Ok(client.search_recent_files(&query).await) })
            .await
            .unwrap_or_default()
            .into_iter()
            .map(|hit| FileHit {
                path: hit.path,
                project_id: hit.project_id,
                project_name: hit.project_name,
                device_id: hit.device_id,
                device_name: hit.device_name,
            })
            .collect()
    }
}
