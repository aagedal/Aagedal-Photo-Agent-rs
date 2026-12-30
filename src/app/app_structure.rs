//! State for the app-structure parity work (context menus' name prompt, Activity popover,
//! auxiliary windows), kept in one sub-struct so `PhotoApp` gains a single field.

use super::context_menu::NamePrompt;
use crate::ui::text_input::TextFieldBuffer;

#[derive(Default)]
pub(crate) struct AppStructureState {
    pub(crate) name_prompt: Option<NamePrompt>,
    pub(crate) name_prompt_buf: TextFieldBuffer,
    pub(crate) analysis: super::analysis_keys::AnalysisKeyState,
    pub(crate) develop: super::develop_keys::DevelopKeyState,
    pub(crate) activity: super::activity_popover::ActivityPopoverState,
    pub(crate) review: super::metadata_review::MetadataReviewState,
    pub(crate) feed: super::clean_feed_output::CleanFeedState,
    pub(crate) shortcuts_window: Option<gpui::WindowHandle<crate::settings_window::SettingsWindow>>,
}
