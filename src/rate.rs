//! A quiet "Enjoying this? Rate it on the Store" line.
//!
//! Rules (owner, 2026-12-09; Microsoft Store policy: no incentives, no
//! pressure, no star-rating question of our own):
//! - only when the app has a valid Store id (`STORE_ID` in `app.rs`);
//! - only after a genuinely good moment (`good_moment`), and never right
//!   after an error (`bad_moment` hides it);
//! - never in the first sessions: the line needs `MIN_GOOD_SESSIONS` sessions
//!   that each had a good moment;
//! - once per version at most, and never again after a click or a dismiss;
//! - state is kept in `settings.json` only. Nothing is sent anywhere.
//!
//! Wiring: add `pub rate: crate::rate::RateState` (with `#[serde(default)]`)
//! to `Settings`, keep a `crate::rate::RatePrompt` in `App`, call
//! `good_moment`/`bad_moment` where a task succeeds or fails, and call
//! `prompt.show(...)` once per frame in a spot that is always visible (the
//! footer or the result bar). It paints nothing while hidden.
//!
//! The words are here, not in the app's own i18n, so the module drops into
//! any app. Pass the app's language as a code (`"de"`, `"zh-Hans"`, or a
//! Windows locale such as `"pt-BR"`); `None` follows Windows.

use crate::theme;
use eframe::egui;
use serde::{Deserialize, Serialize};

/// Sessions with a good moment needed before the line first appears.
pub const MIN_GOOD_SESSIONS: u32 = 3;

/// What is remembered between runs.
#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
pub struct RateState {
    /// Sessions (runs of the app) that had at least one good moment.
    #[serde(default)]
    pub good_sessions: u32,
    /// The version the line was last shown in.
    #[serde(default)]
    pub shown_version: String,
    /// Clicked or dismissed: never ask again.
    #[serde(default)]
    pub closed: bool,
}

/// The Store's "write a review" page for `store_id`, when it looks like a
/// real Store id (12 or 14 letters and digits).
pub fn review_url(store_id: &str) -> Option<String> {
    let valid = matches!(store_id.len(), 12 | 14) && store_id.chars().all(|c| c.is_ascii_alphanumeric());
    valid.then(|| format!("ms-windows-store://review/?ProductId={store_id}"))
}

/// Whether the line may be offered now, ignoring this session's events.
fn eligible(state: &RateState, version: &str, store_id: &str) -> bool {
    review_url(store_id).is_some()
        && !state.closed
        && state.good_sessions >= MIN_GOOD_SESSIONS
        && state.shown_version != version
}

/// This session's side of the prompt.
#[derive(Default)]
pub struct RatePrompt {
    counted: bool,
    visible: bool,
}

impl RatePrompt {
    /// A task just succeeded with nothing wrong. Returns true when `state`
    /// changed and the settings should be saved.
    pub fn good_moment(&mut self, state: &mut RateState, version: &str, store_id: &str) -> bool {
        if review_url(store_id).is_none() {
            return false;
        }
        let mut changed = false;
        if !self.counted {
            self.counted = true;
            state.good_sessions = state.good_sessions.saturating_add(1);
            changed = true;
        }
        if !self.visible && eligible(state, version, store_id) {
            self.visible = true;
            state.shown_version = version.to_owned();
            changed = true;
        }
        changed
    }

    /// Something failed: take the line away for this session.
    pub fn bad_moment(&mut self) {
        self.visible = false;
    }

    /// Whether the line is on screen (used by tests).
    #[allow(dead_code)]
    pub fn visible(&self) -> bool {
        self.visible
    }

    /// Paints the line, if it is due, into the current row. Returns true when
    /// `state` changed and the settings should be saved. `busy` hides it
    /// while the app is working.
    pub fn show(
        &mut self,
        ui: &mut egui::Ui,
        state: &mut RateState,
        store_id: &str,
        lang: Option<&str>,
        busy: bool,
    ) -> bool {
        let Some(url) = review_url(store_id) else { return false };
        if !self.visible || busy || state.closed {
            return false;
        }
        let words = words(lang);
        let p = theme::palette(ui.ctx());
        let mut changed = false;
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 8.0;
            ui.label(egui::RichText::new(words.question).font(theme::small()).color(p.muted));
            if theme::link(ui, words.action, theme::small()).clicked() {
                open(&url);
                changed = true;
            }
            if theme::link(ui, words.dismiss, theme::small()).clicked() {
                changed = true;
            }
        });
        if changed {
            // A click on either link ends the asking for good.
            state.closed = true;
            self.visible = false;
        }
        changed
    }
}

/// Opens `target` (a Store link) through the shell.
/// Not through explorer.exe: that reads the `?` and `=` of the address as its
/// own arguments and opens the Documents folder instead.
fn open(target: &str) {
    use windows::core::{w, PCWSTR};
    use windows::Win32::UI::Shell::ShellExecuteW;
    use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
    let target: Vec<u16> = target.encode_utf16().chain(Some(0)).collect();
    // SAFETY: both strings are NUL-terminated and outlive the call.
    unsafe {
        ShellExecuteW(None, w!("open"), PCWSTR(target.as_ptr()), None, None, SW_SHOWNORMAL);
    }
}

/// The three pieces of the line.
pub struct Words {
    /// "Enjoying this?"
    pub question: &'static str,
    /// The link to the Store: "Rate it on the Store".
    pub action: &'static str,
    /// "Dismiss"; ends the asking for good.
    pub dismiss: &'static str,
}

const EN: Words = Words { question: "Enjoying this?", action: "Rate it on the Store", dismiss: "Dismiss" };
const DE: Words = Words { question: "Gefällt dir das?", action: "Im Store bewerten", dismiss: "Ausblenden" };
const FR: Words = Words { question: "Ça vous plaît ?", action: "Donner un avis sur le Store", dismiss: "Masquer" };
const ES: Words = Words { question: "¿Te gusta?", action: "Valóralo en la Store", dismiss: "Ocultar" };
const IT: Words = Words { question: "Ti piace?", action: "Valutala nello Store", dismiss: "Nascondi" };
const PT: Words = Words { question: "Está gostando?", action: "Avalie na Store", dismiss: "Ocultar" };
const NL: Words = Words { question: "Bevalt het?", action: "Beoordeel in de Store", dismiss: "Verbergen" };
const PL: Words = Words { question: "Podoba Ci się?", action: "Oceń w Sklepie", dismiss: "Ukryj" };
const TR: Words = Words { question: "Beğendiniz mi?", action: "Store'da değerlendirin", dismiss: "Gizle" };
const RU: Words = Words { question: "Нравится?", action: "Оставить отзыв в Store", dismiss: "Скрыть" };
const JA: Words = Words { question: "気に入りましたか？", action: "Storeでレビューする", dismiss: "閉じる" };
const KO: Words = Words { question: "마음에 드시나요?", action: "스토어에서 리뷰 남기기", dismiss: "닫기" };
const ZH_HANS: Words = Words { question: "用得还满意吗？", action: "在应用商店中评价", dismiss: "关闭" };
const ZH_HANT: Words = Words { question: "使用還滿意嗎？", action: "在 Store 中評價", dismiss: "關閉" };

/// The words for a language code or Windows locale name; `None` follows
/// Windows. Unknown languages get English.
pub fn words(lang: Option<&str>) -> &'static Words {
    match lang {
        Some(code) => for_locale(code),
        None => for_locale(&system_locale()),
    }
}

/// Maps `de`, `pt-BR`, `zh-Hant-TW` and the like.
pub fn for_locale(locale: &str) -> &'static Words {
    let lower = locale.to_ascii_lowercase();
    let mut parts = lower.split(['-', '_']);
    let language = parts.next().unwrap_or("");
    let rest: Vec<&str> = parts.collect();
    match language {
        "de" => &DE,
        "fr" => &FR,
        "es" => &ES,
        "it" => &IT,
        "pt" => &PT,
        "nl" => &NL,
        "pl" => &PL,
        "tr" => &TR,
        "ru" => &RU,
        "ja" => &JA,
        "ko" => &KO,
        "zh" if rest.iter().any(|p| ["hant", "tw", "hk", "mo"].contains(p)) => &ZH_HANT,
        "zh" => &ZH_HANS,
        _ => &EN,
    }
}

/// The language Windows is displayed in, from the environment-free
/// `GetUserDefaultLocaleName`, or "en" if it cannot be read.
fn system_locale() -> String {
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetUserDefaultLocaleName(name: *mut u16, len: i32) -> i32;
    }
    let mut buffer = [0u16; 85];
    let len = unsafe { GetUserDefaultLocaleName(buffer.as_mut_ptr(), buffer.len() as i32) };
    if len <= 1 {
        return "en".to_owned();
    }
    String::from_utf16_lossy(&buffer[..len as usize - 1])
}

#[cfg(test)]
mod tests {
    use super::*;

    const ID: &str = "9NBLGGH4NNS1";

    fn ready() -> RateState {
        RateState { good_sessions: MIN_GOOD_SESSIONS - 1, ..Default::default() }
    }

    #[test]
    fn needs_a_real_store_id() {
        assert_eq!(review_url(""), None);
        assert_eq!(review_url("9NBLGGH4NNS"), None);
        assert_eq!(review_url("9N-LGGH4NNS1"), None);
        assert!(review_url("XP99D661MJWKBX").is_some());
        assert_eq!(
            review_url(ID).as_deref(),
            Some("ms-windows-store://review/?ProductId=9NBLGGH4NNS1")
        );
        let mut state = ready();
        let mut prompt = RatePrompt::default();
        assert!(!prompt.good_moment(&mut state, "1.0.0", ""));
        assert!(!prompt.visible());
        assert_eq!(state.good_sessions, MIN_GOOD_SESSIONS - 1);
    }

    #[test]
    fn not_in_the_first_sessions() {
        let mut state = RateState::default();
        for session in 1..MIN_GOOD_SESSIONS {
            let mut prompt = RatePrompt::default();
            prompt.good_moment(&mut state, "1.0.0", ID);
            assert!(!prompt.visible(), "session {session} must stay quiet");
        }
        let mut prompt = RatePrompt::default();
        prompt.good_moment(&mut state, "1.0.0", ID);
        assert!(prompt.visible());
        assert_eq!(state.good_sessions, MIN_GOOD_SESSIONS);
        assert_eq!(state.shown_version, "1.0.0");
    }

    #[test]
    fn a_session_counts_once() {
        let mut state = RateState::default();
        let mut prompt = RatePrompt::default();
        for _ in 0..10 {
            prompt.good_moment(&mut state, "1.0.0", ID);
        }
        assert_eq!(state.good_sessions, 1);
        assert!(!prompt.visible());
    }

    #[test]
    fn once_per_version() {
        let mut state = ready();
        let mut prompt = RatePrompt::default();
        prompt.good_moment(&mut state, "1.0.0", ID);
        assert!(prompt.visible());
        // Next run, same version, not answered: stays quiet.
        let mut prompt = RatePrompt::default();
        prompt.good_moment(&mut state, "1.0.0", ID);
        assert!(!prompt.visible());
        // A new version may ask once more.
        let mut prompt = RatePrompt::default();
        prompt.good_moment(&mut state, "1.1.0", ID);
        assert!(prompt.visible());
    }

    #[test]
    fn never_again_once_closed() {
        let mut state = ready();
        state.closed = true;
        let mut prompt = RatePrompt::default();
        prompt.good_moment(&mut state, "9.9.9", ID);
        assert!(!prompt.visible());
    }

    #[test]
    fn an_error_takes_it_away() {
        let mut state = ready();
        let mut prompt = RatePrompt::default();
        prompt.good_moment(&mut state, "1.0.0", ID);
        assert!(prompt.visible());
        prompt.bad_moment();
        assert!(!prompt.visible());
        // The same session's next good moment does not bring it back: the
        // version is already marked as shown.
        prompt.good_moment(&mut state, "1.0.0", ID);
        assert!(!prompt.visible());
    }

    #[test]
    fn old_settings_files_load() {
        let state: RateState = serde_json::from_str("{}").unwrap();
        assert_eq!(state, RateState::default());
    }

    #[test]
    fn all_fourteen_languages_have_words() {
        let codes = [
            "en", "de", "fr", "es", "it", "pt-BR", "nl", "pl", "tr", "ru", "ja", "ko", "zh-Hans", "zh-Hant",
        ];
        let mut seen = std::collections::HashSet::new();
        for code in codes {
            let w = for_locale(code);
            assert!(!w.question.is_empty() && !w.action.is_empty() && !w.dismiss.is_empty());
            seen.insert(w.action);
        }
        assert_eq!(seen.len(), 14, "every language has its own wording");
        assert_eq!(for_locale("zh-TW").action, for_locale("zh-Hant").action);
        assert_eq!(for_locale("zh-CN").action, for_locale("zh-Hans").action);
        assert_eq!(for_locale("sv").action, EN.action);
    }
}
