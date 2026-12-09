uniffi::setup_scaffolding!("zeron_core");

mod client_ffi;
pub mod agent_terminal;
pub mod docs;
pub mod layout;
pub mod caption;
pub mod icon;
pub mod orb;
pub mod picks;
pub mod terminal;
pub mod wallpaper;
pub mod visual;

#[uniffi::export]
pub fn core_version() -> String {
    env!("CARGO_PKG_VERSION").to_owned()
}
