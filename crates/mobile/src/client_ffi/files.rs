use std::sync::Arc;

use super::{CoreClient, CoreResult, on_runtime, zc};

/// A file of another device on its way to a screen that shows it as it comes.
#[derive(uniffi::Object)]
pub struct FileLoad(Arc<zc::attachments::FileLoad>);

#[uniffi::export]
impl FileLoad {
    /// What there is to show next, or nothing once there is nothing better. Asked again after an error, it goes on
    /// from what has arrived.
    pub async fn next(&self) -> CoreResult<Option<Vec<u8>>> {
        let load = self.0.clone();
        let next = on_runtime(async move { load.next().await }).await?;
        Ok(next.map(|bytes| bytes.as_ref().clone()))
    }

    /// How much has come, from 0 to 1; an older computer does not say.
    pub fn progress(&self) -> Option<f64> {
        self.0.progress()
    }

    /// The viewer closed: a download only it waited for ends, and what has arrived stays for the next time.
    pub fn cancel(&self) {
        self.0.close();
    }
}

#[uniffi::export]
impl CoreClient {
    /// A page or a picture of a chat. Its download goes on when the row scrolls away, and ends with a viewer.
    pub fn open_attachment(&self, device_id: String, path: String, viewer: bool) -> Arc<FileLoad> {
        let load = self.client.open_attachment(&device_id, &path, viewer);
        Arc::new(FileLoad(Arc::new(load)))
    }

    pub fn open_chat_file(&self, chat_id: String, path: String) -> Arc<FileLoad> {
        Arc::new(FileLoad(Arc::new(
            self.client.open_chat_file(&chat_id, &path),
        )))
    }

    pub fn open_project_file(
        &self,
        device_id: String,
        space_id: String,
        path: String,
    ) -> Arc<FileLoad> {
        let load = self.client.open_project_file(&device_id, &space_id, &path);
        Arc::new(FileLoad(Arc::new(load)))
    }
}
