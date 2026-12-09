use super::*;

const DESKTOP_TABS_ID: &str = "desktopTabs";
const MAX_DESKTOP_TABS_BYTES: usize = 12 * 1024;
const LAYOUT: &str = "layout";

impl RegistryDoc {
    pub fn desktop_tabs(&self) -> Option<Value> {
        self.overlay_row(KIND_PREFERENCES, DESKTOP_TABS_ID)?
            .fields
            .get(LAYOUT)
            .filter(|layout| layout.is_object())
            .cloned()
    }

    pub fn set_desktop_tabs(&mut self, layout: Value) -> Result<(), DocError> {
        if !layout.is_object() {
            return Err(DocError::Schema("The tab layout must be an object".into()));
        }
        if layout.to_string().len() > MAX_DESKTOP_TABS_BYTES {
            return Err(DocError::Schema("Too many tabs to sync".into()));
        }
        if self.desktop_tabs().as_ref() == Some(&layout) {
            return Ok(());
        }
        self.write(
            KIND_PREFERENCES,
            DESKTOP_TABS_ID,
            OpKind::Upsert,
            fields([(LAYOUT, layout)]),
        );
        Ok(())
    }
}
