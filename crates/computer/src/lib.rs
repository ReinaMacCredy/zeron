//! Computer use: driving a Mac's apps, and the Zeron browser pane, for an agent. What needs the
//! engine's sessions (consent cards in a chat, the runtime, the tool calls) is in zeron-engine.

pub mod activation;
pub mod approval_gate;
pub mod audit_file;
pub mod audit_history;
pub mod audit_log;
pub mod backend;
pub mod call_context;
pub mod consent_cards;
pub mod control_state;
pub mod cua_backend;
pub mod cua_space_inventory;
pub mod cursor_activity;
pub mod denylist;
pub mod desktop_operation_queue;
pub mod element_identity;
#[cfg(any(test, feature = "test-support"))]
pub mod fake_backend;
pub mod geometry;
pub mod host_wire;
#[cfg(target_os = "macos")]
pub mod js_tool;
pub mod manager;
pub mod model_desktop_observation;
pub mod pane_host;
pub mod permission_wait;
pub mod screenshot_frames;
#[cfg(any(test, feature = "test-support"))]
pub mod scripted_backend;
pub mod scroll_calibration;
pub mod scroll_gearing_file;
pub mod service;
pub mod setup_signal;
pub mod shield;
pub mod space_broker;
pub mod space_designation;
pub mod still_frame_dedupe;
pub mod still_frame_publisher;
pub mod task_context;
pub mod tools;
pub mod turn_timing;
pub mod ui_tree_targeting;
pub mod ui_tree_text;
pub mod unavailable_backend;
pub mod utf8_truncation;
pub mod visible_use;
pub mod wait_for_control;
pub mod wait_for_window;
