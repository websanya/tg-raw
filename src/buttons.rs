//! Raw-JSON button decoration for Telegram Bot API 10.5: styled buttons
//! (`style`), custom-emoji icons (`icon_custom_emoji_id`) and the `disabled`
//! state that `teloxide 0.17.0` does not model yet.
//!
//! Reusable across bots (`slovobot-pro`, `dndbot`): no DB, no `AppState`, no
//! user-facing strings. Every entry point works on a `serde_json::Value`
//! payload (raw HTTP client) and/or on teloxide's typed `InlineKeyboardMarkup`.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use teloxide::types::{InlineKeyboardButton, InlineKeyboardMarkup};
use unicode_segmentation::UnicodeSegmentation;

/// Visual style of an inline button (Bot API 10.5 `InlineKeyboardButton.style`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ButtonStyle {
    /// Blue main action.
    Primary,
    /// Green positive action.
    Success,
    /// Red destructive action.
    Danger,
}

impl ButtonStyle {
    /// Wire representation used in raw JSON payloads.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Primary => "primary",
            Self::Success => "success",
            Self::Danger => "danger",
        }
    }

    /// Parses a user/config-provided style string.
    ///
    /// * `"primary" | "success" | "danger"` -> `Ok(Some(style))`
    /// * `"none" | "neutral" | "default" | ""` -> `Ok(None)` (explicitly no style)
    /// * anything else -> `Err(())`
    #[allow(clippy::result_unit_err)]
    pub fn parse_config(raw: &str) -> Result<Option<Self>, ()> {
        match raw {
            "primary" => Ok(Some(Self::Primary)),
            "success" => Ok(Some(Self::Success)),
            "danger" => Ok(Some(Self::Danger)),
            "none" | "neutral" | "default" | "" => Ok(None),
            _ => Err(()),
        }
    }
}

/// Logical role of a button; the key used for [`ButtonTheme`] lookups.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ButtonRole {
    /// Main action of the keyboard.
    Primary,
    /// Positive confirmation.
    Confirm,
    /// Dangerous / irreversible action.
    Destructive,
    /// Currently active tab toggle.
    ActiveTab,
    /// Anything else.
    Neutral,
}

impl ButtonRole {
    /// Theme/config key for this role.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Primary => "primary",
            Self::Confirm => "confirm",
            Self::Destructive => "destructive",
            Self::ActiveTab => "active_tab",
            Self::Neutral => "neutral",
        }
    }
}

/// Bot-wide styling preset applied when a role has no explicit override.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ButtonStylePreset {
    /// Full preset: every role gets a style.
    #[default]
    Default,

    /// Only `primary` and `destructive` roles get a style.
    Minimal,
    /// No styles at all.
    Off,
}

impl ButtonStylePreset {
    /// Style this preset assigns to `role`, if any.
    pub fn style_for(self, role: ButtonRole) -> Option<ButtonStyle> {
        match self {
            Self::Default => match role {
                ButtonRole::Primary | ButtonRole::ActiveTab => Some(ButtonStyle::Primary),
                ButtonRole::Confirm => Some(ButtonStyle::Success),
                ButtonRole::Destructive => Some(ButtonStyle::Danger),
                ButtonRole::Neutral => None,
            },
            Self::Minimal => match role {
                ButtonRole::Primary => Some(ButtonStyle::Primary),
                ButtonRole::Destructive => Some(ButtonStyle::Danger),
                ButtonRole::Confirm | ButtonRole::ActiveTab | ButtonRole::Neutral => None,
            },
            Self::Off => None,
        }
    }
}

/// Marker payload for `"disabled": {}` on an inline button.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct DisabledButton {}

/// Configurable theming for keyboard buttons: a preset plus optional
/// per-role style overrides and per-key/per-role custom-emoji icons.
///
/// Deserializes from a plain JSON object; all fields are optional.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ButtonTheme {
    /// Preset used when a role has no override in [`ButtonTheme::roles`].
    pub style_preset: ButtonStylePreset,
    /// Role overrides: `"primary" | "confirm" | "destructive" | "active_tab" | "neutral"`
    /// -> `"primary" | "success" | "danger" | "none"`.
    pub roles: BTreeMap<String, String>,
    /// Icons: logical key or role name -> numeric `custom_emoji_id` string.
    pub icons: BTreeMap<String, String>,
}

impl ButtonTheme {
    /// Logs `tracing::warn!` for unknown role keys, invalid style values and
    /// non-digit/empty icon IDs. Never panics.
    pub fn validate_and_warn(&self) {
        const KNOWN_ROLE_KEYS: [&str; 5] =
            ["primary", "confirm", "destructive", "active_tab", "neutral"];

        for (role, style) in &self.roles {
            if !KNOWN_ROLE_KEYS.contains(&role.as_str()) {
                tracing::warn!(
                    role = %role.as_str(),
                    style = %style.as_str(),
                    "tg-raw buttons: unknown role override key, ignored"
                );
                continue;
            }
            if let Err(()) = ButtonStyle::parse_config(style) {
                tracing::warn!(
                    role = %role.as_str(),
                    style = %style.as_str(),
                    "tg-raw buttons: invalid style override value, falling back to preset"
                );
            }
        }

        for (key, icon_id) in &self.icons {
            let trimmed = icon_id.trim();
            if trimmed.is_empty() || !trimmed.chars().all(|c| c.is_ascii_digit()) {
                tracing::warn!(
                    icon_key = %key.as_str(),
                    icon_id = %icon_id.as_str(),
                    "tg-raw buttons: icon custom_emoji_id must be non-empty ASCII digits, ignored"
                );
            }
        }
    }

    /// `true` iff at least one icon value is non-empty ASCII digits.
    pub fn has_icons(&self) -> bool {
        self.icons.values().any(|raw| {
            let trimmed = raw.trim();
            !trimmed.is_empty() && trimmed.chars().all(|c| c.is_ascii_digit())
        })
    }

    /// Resolves the final appearance for `role`.
    ///
    /// * `style`: an entry in [`ButtonTheme::roles`] wins (parsed via
    ///   [`ButtonStyle::parse_config`]; on `Err` the preset is used as a
    ///   fallback), otherwise [`ButtonStylePreset::style_for`].
    /// * `icon_custom_emoji_id`: the `icon_key` entry wins, then the role
    ///   entry; only non-empty ASCII-digit values (trimmed) are accepted.
    ///
    /// `disabled` is always `false` here — callers set it per button.
    pub fn resolve(&self, role: ButtonRole, icon_key: Option<&str>) -> ButtonAppearance {
        let style = match self.roles.get(role.as_str()) {
            Some(raw) => match ButtonStyle::parse_config(raw) {
                Ok(style) => style,
                Err(()) => self.style_preset.style_for(role),
            },
            None => self.style_preset.style_for(role),
        };

        ButtonAppearance {
            style,
            icon_custom_emoji_id: self.resolve_icon(icon_key, role),
            disabled: false,
        }
    }

    fn resolve_icon(&self, icon_key: Option<&str>, role: ButtonRole) -> Option<String> {
        for key in [icon_key, Some(role.as_str())].into_iter().flatten() {
            let Some(raw) = self.icons.get(key) else {
                continue;
            };
            let trimmed = raw.trim();
            if !trimmed.is_empty() && trimmed.chars().all(|c| c.is_ascii_digit()) {
                return Some(trimmed.to_owned());
            }
        }
        None
    }
}

/// Resolved per-button appearance produced by a decoration `rule`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ButtonAppearance {
    /// `style` to set, if any.
    pub style: Option<ButtonStyle>,
    /// `icon_custom_emoji_id` to set, if any.
    pub icon_custom_emoji_id: Option<String>,
    /// Whether the button should be rendered disabled.
    pub disabled: bool,
}

impl ButtonAppearance {
    /// `true` when the appearance would not change the button at all.
    pub fn is_empty(&self) -> bool {
        self.style.is_none() && self.icon_custom_emoji_id.is_none() && !self.disabled
    }

    pub fn with_style(mut self, style: Option<ButtonStyle>) -> Self {
        self.style = style;
        self
    }

    pub fn with_icon(mut self, id: Option<String>) -> Self {
        self.icon_custom_emoji_id = id;
        self
    }

    pub fn with_disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }
}

/// Options controlling a decoration pass.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct DecorateOptions {
    /// Whether custom-emoji icons are allowed at all.
    pub custom_emoji_enabled: bool,
    /// Whether to strip a leading emoji from `text` once an icon is set.
    pub strip_leading_emoji_with_icon: bool,
    /// Channel posts do not support button icons.
    pub is_channel: bool,
}

impl DecorateOptions {
    /// `true` when icons may actually be applied to buttons.
    pub const fn icons_active(self) -> bool {
        self.custom_emoji_enabled && !self.is_channel
    }
}

/// Removes a single leading emoji/pictograph grapheme from `text`, trimming
/// leading whitespace.
///
/// Returns the original `text` when the first grapheme is not emoji-like, and
/// also when stripping would leave nothing behind (so `"👍"` stays `"👍"`).
pub fn strip_leading_emoji(text: &str) -> String {
    let mut graphemes = text.graphemes(true);
    let Some(first) = graphemes.next() else {
        return text.to_owned();
    };
    if !first_grapheme_is_emoji(first) {
        return text.to_owned();
    }

    let rest: String = graphemes.collect();
    let trimmed = rest.trim_start();
    if trimmed.is_empty() {
        text.to_owned()
    } else {
        trimmed.to_owned()
    }
}

/// Heuristic: true iff the grapheme is an emoji/pictograph (standard Unicode emoji
/// blocks or VS16/keycap sequences), excluding CJK/Hangul/Kana/Fullwidth and plain text.
fn first_grapheme_is_emoji(grapheme: &str) -> bool {
    let is_emoji_cp = |c: char| {
        matches!(
            c,
            '\u{2300}'..='\u{23FF}'
                | '\u{2600}'..='\u{27BF}'
                | '\u{2B00}'..='\u{2BFF}'
                | '\u{1F000}'..='\u{1FAFF}'
                | '\u{FE0F}'
                | '\u{20E3}'
        )
    };
    let has_emoji = grapheme.chars().any(is_emoji_cp);
    if !has_emoji {
        return false;
    }

    !grapheme.chars().any(|c| {
        c.is_ascii_alphanumeric()
            || c.is_ascii_punctuation()
            || c == '•'
            || ('\u{0400}'..='\u{04FF}').contains(&c)
    })
}

/// Bot API action keys that are mutually exclusive with `"disabled": {}` on
/// an `InlineKeyboardButton` (Bot API 10.5).
const MUTUALLY_EXCLUSIVE_ACTION_KEYS: [&str; 10] = [
    "url",
    "callback_data",
    "web_app",
    "login_url",
    "switch_inline_query",
    "switch_inline_query_current_chat",
    "switch_inline_query_chosen_chat",
    "copy_text",
    "callback_game",
    "pay",
];

/// Applies `appearance` to a single serialized button object in place.
///
/// `supports_disabled` is `true` for inline keyboards and `false` for reply
/// keyboards (`KeyboardButton` has no `disabled` field). Returns `true` when
/// the button was modified.
fn apply_inline_button_appearance(
    button: &mut Value,
    opts: DecorateOptions,
    appearance: ButtonAppearance,
    supports_disabled: bool,
) -> bool {
    let Some(obj) = button.as_object_mut() else {
        return false;
    };
    let mut changed = false;

    if let Some(style) = appearance.style {
        obj.insert("style".to_owned(), Value::String(style.as_str().to_owned()));
        changed = true;
    }

    if opts.icons_active() {
        let icon_id = appearance
            .icon_custom_emoji_id
            .as_deref()
            .map(str::trim)
            .filter(|id| !id.is_empty());
        if let Some(icon_id) = icon_id {
            obj.insert(
                "icon_custom_emoji_id".to_owned(),
                Value::String(icon_id.to_owned()),
            );
            if opts.strip_leading_emoji_with_icon
                && let Some(text) = obj.get("text").and_then(Value::as_str)
            {
                let stripped = strip_leading_emoji(text);
                obj.insert("text".to_owned(), Value::String(stripped));
            }
            changed = true;
        }
    }

    if supports_disabled && appearance.disabled {
        for key in MUTUALLY_EXCLUSIVE_ACTION_KEYS {
            obj.remove(key);
        }
        obj.insert("disabled".to_owned(), json!({}));
        changed = true;
    }

    changed
}

/// Decorates a raw `inline_keyboard` payload (e.g. a `sendMessage`/`editMessageText`
/// `reply_markup`) in place. Returns `true` iff any button was modified.
pub fn decorate_inline_keyboard_value(
    kb: &mut Value,
    opts: DecorateOptions,
    rule: impl Fn(&Value) -> ButtonAppearance,
) -> bool {
    let Some(rows) = kb.get_mut("inline_keyboard").and_then(Value::as_array_mut) else {
        return false;
    };

    let mut changed = false;
    for row in rows {
        let Some(buttons) = row.as_array_mut() else {
            continue;
        };
        for button in buttons {
            let appearance = rule(button);
            if apply_inline_button_appearance(button, opts, appearance, true) {
                changed = true;
            }
        }
    }
    changed
}

/// Decorates a typed [`InlineKeyboardMarkup`]: each button is serialized with
/// `serde_json::to_value` and decorated with the same logic as
/// [`decorate_inline_keyboard_value`]. Returns the decorated payload.
pub fn decorate_inline_keyboard(
    kb: &InlineKeyboardMarkup,
    opts: DecorateOptions,
    rule: impl Fn(&InlineKeyboardButton) -> ButtonAppearance,
) -> Value {
    let mut rows: Vec<Value> = Vec::with_capacity(kb.inline_keyboard.len());
    for row in &kb.inline_keyboard {
        let mut buttons: Vec<Value> = Vec::with_capacity(row.len());
        for button in row {
            let mut value = serde_json::to_value(button).unwrap_or_else(|err| {
                tracing::warn!(%err, "tg-raw buttons: failed to serialize inline button");
                Value::Object(Map::new())
            });
            apply_inline_button_appearance(&mut value, opts, rule(button), true);
            buttons.push(value);
        }
        rows.push(Value::Array(buttons));
    }

    let mut root = Map::new();
    root.insert("inline_keyboard".to_owned(), Value::Array(rows));
    Value::Object(root)
}

/// Decorates a raw reply `keyboard` payload in place. Returns `true` iff any
/// button was modified.
///
/// String shorthand buttons (`"text"`) are promoted to `{"text": "..."}`
/// objects only when the rule returns a non-empty appearance. `disabled`
/// appearances are ignored: the Bot API does not support `disabled` on
/// `KeyboardButton`.
pub fn decorate_reply_keyboard_value(
    kb: &mut Value,
    opts: DecorateOptions,
    rule: impl Fn(&Value) -> ButtonAppearance,
) -> bool {
    let Some(rows) = kb.get_mut("keyboard").and_then(Value::as_array_mut) else {
        return false;
    };

    let mut changed = false;
    for row in rows {
        let Some(buttons) = row.as_array_mut() else {
            continue;
        };
        for button in buttons {
            let shorthand_text = button.as_str().map(str::to_owned);
            let appearance = rule(button);

            if let Some(text) = shorthand_text {
                if appearance.is_empty() {
                    continue;
                }
                let mut obj = Map::with_capacity(1);
                obj.insert("text".to_owned(), Value::String(text));
                *button = Value::Object(obj);
                changed = true;
            } else if !button.is_object() || appearance.is_empty() {
                continue;
            }

            if apply_inline_button_appearance(button, opts, appearance, false) {
                changed = true;
            }
        }
    }
    changed
}

/// Decorates the `reply_markup` of an inline query result (article/game
/// button result) in place. Returns `true` iff a button was modified.
pub fn decorate_inline_query_result_value(
    res: &mut Value,
    opts: DecorateOptions,
    rule: impl Fn(&Value) -> ButtonAppearance,
) -> bool {
    let Some(reply_markup) = res.get_mut("reply_markup") else {
        return false;
    };
    let has_inline_keyboard = reply_markup.is_object()
        && reply_markup
            .get("inline_keyboard")
            .and_then(Value::as_array)
            .is_some();
    if !has_inline_keyboard {
        return false;
    }
    decorate_inline_keyboard_value(reply_markup, opts, rule)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn map2(pairs: &[(&str, &str)]) -> BTreeMap<String, String> {
        pairs
            .iter()
            .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
            .collect()
    }

    fn theme_with(
        preset: ButtonStylePreset,
        roles: &[(&str, &str)],
        icons: &[(&str, &str)],
    ) -> ButtonTheme {
        ButtonTheme {
            style_preset: preset,
            roles: map2(roles),
            icons: map2(icons),
        }
    }

    #[test]
    fn style_parse_config_matches_spec() {
        assert_eq!(
            ButtonStyle::parse_config("primary"),
            Ok(Some(ButtonStyle::Primary))
        );
        assert_eq!(
            ButtonStyle::parse_config("success"),
            Ok(Some(ButtonStyle::Success))
        );
        assert_eq!(
            ButtonStyle::parse_config("danger"),
            Ok(Some(ButtonStyle::Danger))
        );
        for neutral in ["none", "neutral", "default", ""] {
            assert_eq!(ButtonStyle::parse_config(neutral), Ok(None));
        }
        assert_eq!(ButtonStyle::parse_config("rainbow"), Err(()));
    }

    #[test]
    fn default_preset_covers_every_role() {
        let theme = theme_with(ButtonStylePreset::Default, &[], &[]);
        assert_eq!(
            theme.resolve(ButtonRole::Primary, None).style,
            Some(ButtonStyle::Primary)
        );
        assert_eq!(
            theme.resolve(ButtonRole::ActiveTab, None).style,
            Some(ButtonStyle::Primary)
        );
        assert_eq!(
            theme.resolve(ButtonRole::Confirm, None).style,
            Some(ButtonStyle::Success)
        );
        assert_eq!(
            theme.resolve(ButtonRole::Destructive, None).style,
            Some(ButtonStyle::Danger)
        );
        assert_eq!(theme.resolve(ButtonRole::Neutral, None).style, None);
    }

    #[test]
    fn minimal_preset_only_colors_primary_and_destructive() {
        let theme = theme_with(ButtonStylePreset::Minimal, &[], &[]);
        assert_eq!(
            theme.resolve(ButtonRole::Primary, None).style,
            Some(ButtonStyle::Primary)
        );
        assert_eq!(
            theme.resolve(ButtonRole::Destructive, None).style,
            Some(ButtonStyle::Danger)
        );
        assert_eq!(theme.resolve(ButtonRole::Confirm, None).style, None);
        assert_eq!(theme.resolve(ButtonRole::ActiveTab, None).style, None);
        assert_eq!(theme.resolve(ButtonRole::Neutral, None).style, None);
    }

    #[test]
    fn off_preset_never_colors() {
        let theme = theme_with(ButtonStylePreset::Off, &[], &[]);
        for role in [
            ButtonRole::Primary,
            ButtonRole::Confirm,
            ButtonRole::Destructive,
            ButtonRole::ActiveTab,
            ButtonRole::Neutral,
        ] {
            assert_eq!(theme.resolve(role, None).style, None);
        }
    }

    #[test]
    fn role_override_wins_and_none_disables() {
        let theme = theme_with(
            ButtonStylePreset::Default,
            &[("primary", "danger"), ("confirm", "none")],
            &[],
        );
        assert_eq!(
            theme.resolve(ButtonRole::Primary, None).style,
            Some(ButtonStyle::Danger)
        );
        assert_eq!(theme.resolve(ButtonRole::Confirm, None).style, None);
        // Roles without an override keep the preset.
        assert_eq!(
            theme.resolve(ButtonRole::Destructive, None).style,
            Some(ButtonStyle::Danger)
        );
    }

    #[test]
    fn invalid_role_override_falls_back_to_preset() {
        let theme = theme_with(ButtonStylePreset::Default, &[("primary", "rainbow")], &[]);
        assert_eq!(
            theme.resolve(ButtonRole::Primary, None).style,
            Some(ButtonStyle::Primary)
        );
    }

    #[test]
    fn icon_resolution_key_then_role_then_digit_filter() {
        let theme = theme_with(
            ButtonStylePreset::Off,
            &[],
            &[
                ("ok", "111"),
                ("primary", "222"),
                ("bad", "not-an-id"),
                ("empty", ""),
            ],
        );
        assert_eq!(
            theme
                .resolve(ButtonRole::Primary, Some("ok"))
                .icon_custom_emoji_id
                .as_deref(),
            Some("111")
        );
        // Unknown key falls back to the role entry.
        assert_eq!(
            theme
                .resolve(ButtonRole::Primary, Some("missing"))
                .icon_custom_emoji_id
                .as_deref(),
            Some("222")
        );
        assert_eq!(
            theme
                .resolve(ButtonRole::Primary, None)
                .icon_custom_emoji_id
                .as_deref(),
            Some("222")
        );
        // Invalid values are ignored; a valid role entry still applies.
        assert_eq!(
            theme
                .resolve(ButtonRole::Primary, Some("bad"))
                .icon_custom_emoji_id
                .as_deref(),
            Some("222")
        );
        assert_eq!(
            theme
                .resolve(ButtonRole::Primary, Some("empty"))
                .icon_custom_emoji_id
                .as_deref(),
            Some("222")
        );
        assert_eq!(
            theme
                .resolve(ButtonRole::Neutral, None)
                .icon_custom_emoji_id
                .as_deref(),
            None
        );

        // Values are trimmed before the digit check.
        let trimmed = theme_with(ButtonStylePreset::Off, &[], &[("primary", " 42 ")]);
        assert_eq!(
            trimmed
                .resolve(ButtonRole::Primary, None)
                .icon_custom_emoji_id
                .as_deref(),
            Some("42")
        );
    }

    #[test]
    fn has_icons_and_validate_never_panic() {
        let good = theme_with(ButtonStylePreset::Default, &[], &[("ok", "12345")]);
        assert!(good.has_icons());
        good.validate_and_warn();

        let mixed = theme_with(
            ButtonStylePreset::Default,
            &[("mystery", "primary"), ("primary", "rainbow")],
            &[("ok", "1"), ("bad", "abc"), ("empty", "")],
        );
        assert!(mixed.has_icons());
        mixed.validate_and_warn(); // unknown keys / bad values: warn, never panic

        let none = theme_with(ButtonStylePreset::Default, &[], &[("bad", "abc")]);
        assert!(!none.has_icons());
    }

    #[test]
    fn appearance_builders_and_is_empty() {
        assert!(ButtonAppearance::default().is_empty());
        let built = ButtonAppearance::default()
            .with_style(Some(ButtonStyle::Success))
            .with_icon(Some("7".to_owned()))
            .with_disabled(true);
        assert!(!built.is_empty());
        assert_eq!(built.style, Some(ButtonStyle::Success));
        assert_eq!(built.icon_custom_emoji_id.as_deref(), Some("7"));
        assert!(built.disabled);
    }

    #[test]
    fn icons_active_requires_custom_emoji_and_non_channel() {
        let mut opts = DecorateOptions::default();
        assert!(!opts.icons_active());
        opts.custom_emoji_enabled = true;
        assert!(opts.icons_active());
        opts.is_channel = true;
        assert!(!opts.icons_active());
    }

    #[test]
    fn strip_leading_emoji_cases() {
        // Emoji + space + text: emoji stripped, rest trimmed.
        assert_eq!(
            strip_leading_emoji("\u{1F4E2} Показать в чат"),
            "Показать в чат"
        );
        // ZWJ sequence with VS16 counts as a single leading grapheme.
        assert_eq!(
            strip_leading_emoji("\u{1F46E}\u{200D}\u{2642}\u{FE0F} Стоп"),
            "Стоп"
        );
        // Emoji-only button text is preserved.
        assert_eq!(strip_leading_emoji("\u{1F44D}"), "\u{1F44D}");
        // Bullet and plain text are untouched.
        assert_eq!(strip_leading_emoji("\u{2022} Неделя"), "\u{2022} Неделя");
        assert_eq!(strip_leading_emoji("Отмена"), "Отмена");
        assert_eq!(strip_leading_emoji(""), "");
    }

    #[test]
    fn inline_keyboard_value_style_icon_and_strip() {
        let mut kb = json!({
            "inline_keyboard": [[
                {"text": "\u{1F4E2} Показать в чат", "callback_data": "show"},
            ]],
        });
        let opts = DecorateOptions {
            custom_emoji_enabled: true,
            strip_leading_emoji_with_icon: true,
            is_channel: false,
        };
        let rule = |_: &Value| {
            ButtonAppearance::default()
                .with_style(Some(ButtonStyle::Primary))
                .with_icon(Some("1234567890".to_owned()))
        };
        let changed = decorate_inline_keyboard_value(&mut kb, opts, rule);
        assert!(changed);
        let btn = &kb["inline_keyboard"][0][0];
        assert_eq!(btn["style"], json!("primary"));
        assert_eq!(btn["icon_custom_emoji_id"], json!("1234567890"));
        assert_eq!(btn["text"], json!("Показать в чат"));
        assert_eq!(btn["callback_data"], json!("show"));
    }

    #[test]
    fn channel_blocks_icons_but_keeps_style() {
        let mut kb = json!({
            "inline_keyboard": [[
                {"text": "\u{1F4E2} Показать в чат", "callback_data": "show"},
            ]],
        });
        let opts = DecorateOptions {
            custom_emoji_enabled: true,
            strip_leading_emoji_with_icon: true,
            is_channel: true,
        };
        let rule = |_: &Value| {
            ButtonAppearance::default()
                .with_style(Some(ButtonStyle::Primary))
                .with_icon(Some("1234567890".to_owned()))
        };
        let changed = decorate_inline_keyboard_value(&mut kb, opts, rule);
        assert!(changed);
        let btn = &kb["inline_keyboard"][0][0];
        assert_eq!(btn["style"], json!("primary"));
        assert!(btn.get("icon_custom_emoji_id").is_none());
        assert_eq!(btn["text"], json!("\u{1F4E2} Показать в чат"));
    }

    #[test]
    fn inline_keyboard_disabled_drops_action_keys() {
        let mut kb = json!({
            "inline_keyboard": [[
                {"text": "Ссылка", "url": "https://example.com"},
                {"text": "Колбэк", "callback_data": "cb"},
            ]],
        });
        let changed = decorate_inline_keyboard_value(&mut kb, DecorateOptions::default(), |_| {
            ButtonAppearance::default().with_disabled(true)
        });
        assert!(changed);
        for btn in kb["inline_keyboard"][0].as_array().expect("row") {
            assert!(btn.get("url").is_none());
            assert!(btn.get("callback_data").is_none());
            assert_eq!(btn["disabled"], json!({}));
            assert!(btn["text"].is_string());
        }
    }

    #[test]
    fn inline_keyboard_value_noop_returns_false() {
        let mut kb = json!({"inline_keyboard": [[{"text": "A", "callback_data": "a"}]]});
        let changed = decorate_inline_keyboard_value(&mut kb, DecorateOptions::default(), |_| {
            ButtonAppearance::default()
        });
        assert!(!changed);
        assert_eq!(
            kb,
            json!({"inline_keyboard": [[{"text": "A", "callback_data": "a"}]]})
        );
    }

    #[test]
    fn typed_inline_keyboard_decorates() {
        let kb = InlineKeyboardMarkup::new(vec![vec![InlineKeyboardButton::callback(
            "\u{1F44D} Голосовать",
            "vote",
        )]]);
        let opts = DecorateOptions {
            custom_emoji_enabled: true,
            strip_leading_emoji_with_icon: true,
            is_channel: false,
        };
        let out = decorate_inline_keyboard(&kb, opts, |_| {
            ButtonAppearance::default()
                .with_style(Some(ButtonStyle::Success))
                .with_icon(Some("42".to_owned()))
        });
        let btn = &out["inline_keyboard"][0][0];
        assert_eq!(btn["text"], json!("Голосовать"));
        assert_eq!(btn["style"], json!("success"));
        assert_eq!(btn["icon_custom_emoji_id"], json!("42"));
        assert_eq!(btn["callback_data"], json!("vote"));
    }

    #[test]
    fn reply_keyboard_shorthand_and_ignored_disabled() {
        let mut kb = json!({
            "keyboard": [
                ["\u{1F44D} Да", "Отмена"],
                [{"text": "Меню"}],
            ],
        });
        let rule = |btn: &Value| {
            if btn.as_str() == Some("\u{1F44D} Да") {
                return ButtonAppearance::default().with_style(Some(ButtonStyle::Success));
            }
            if btn.get("text").and_then(Value::as_str) == Some("Меню") {
                return ButtonAppearance::default().with_disabled(true);
            }
            ButtonAppearance::default()
        };
        let changed = decorate_reply_keyboard_value(&mut kb, DecorateOptions::default(), rule);
        assert!(changed);

        let row = kb["keyboard"][0].as_array().expect("row");
        // Shorthand promoted only because the rule returned a style.
        assert_eq!(row[0], json!({"text": "\u{1F44D} Да", "style": "success"}));
        // Empty appearance leaves the shorthand as a plain string.
        assert_eq!(row[1], json!("Отмена"));
        // `disabled` is unsupported on KeyboardButton -> object untouched.
        assert_eq!(kb["keyboard"][1][0], json!({"text": "Меню"}));
    }

    #[test]
    fn inline_query_result_decorates_reply_markup() {
        let mut res = json!({
            "type": "article",
            "id": "42",
            "title": "Заголовок",
            "reply_markup": {
                "inline_keyboard": [[
                    {"text": "\u{1F44D} OK", "callback_data": "ok"},
                ]],
            },
        });
        let opts = DecorateOptions {
            custom_emoji_enabled: true,
            strip_leading_emoji_with_icon: true,
            is_channel: false,
        };
        let changed = decorate_inline_query_result_value(&mut res, opts, |_| {
            ButtonAppearance::default().with_style(Some(ButtonStyle::Primary))
        });
        assert!(changed);
        let btn = &res["reply_markup"]["inline_keyboard"][0][0];
        assert_eq!(btn["style"], json!("primary"));
        assert_eq!(btn["text"], json!("\u{1F44D} OK"));

        // Payloads without an inline reply markup are left alone.
        let mut plain = json!({"type": "article", "id": "1", "title": "t"});
        assert!(!decorate_inline_query_result_value(
            &mut plain,
            DecorateOptions::default(),
            |_| ButtonAppearance::default(),
        ));
    }
}
