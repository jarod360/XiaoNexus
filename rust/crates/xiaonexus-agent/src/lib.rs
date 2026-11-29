pub mod admin;
pub mod auth;
#[cfg(test)]
mod compat_tests;
pub mod device;
mod display;
pub mod doorbell;
pub mod http;
pub mod jobs;
pub mod management;
pub mod model;
pub mod old_slots;
pub mod resident;
pub mod runtime;
pub mod token_store;
pub mod update;
pub mod updater;
pub mod xiaomi;
pub mod xiaomi_login;
pub mod xiaomi_setup;

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct AdminRules {
    #[serde(default)]
    pub refusals: Vec<String>,
    #[serde(default)]
    pub expansions: Vec<String>,
    #[serde(default)]
    pub direct: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RulesError {
    TooManyRules,
    InvalidRule,
    InvalidDirectPrefix,
    OverlappingDirectPrefixes,
}

impl AdminRules {
    pub fn validate(&self) -> Result<(), RulesError> {
        for list in [&self.refusals, &self.expansions, &self.direct] {
            if list.len() > 12 {
                return Err(RulesError::TooManyRules);
            }
            for (index, phrase) in list.iter().enumerate() {
                if phrase.is_empty()
                    || phrase.trim() != phrase
                    || phrase.chars().count() > 80
                    || phrase.chars().any(char::is_control)
                    || list[..index].iter().any(|prior| prior == phrase)
                {
                    return Err(RulesError::InvalidRule);
                }
            }
        }

        for prefix in &self.direct {
            let chars: Vec<char> = prefix.chars().collect();
            if !(2..=24).contains(&chars.len())
                || !chars
                    .iter()
                    .all(|c| c.is_ascii_alphanumeric() || ('\u{4e00}'..='\u{9fff}').contains(c))
            {
                return Err(RulesError::InvalidDirectPrefix);
            }
            let lower = prefix.to_lowercase();
            for other in &self.direct {
                if prefix != other && other.to_lowercase().starts_with(&lower) {
                    return Err(RulesError::OverlappingDirectPrefixes);
                }
            }
        }
        Ok(())
    }
}

pub fn normalize_admin_reply(text: &str) -> String {
    let mut result = String::with_capacity(text.len());
    for ch in text.chars() {
        match ch {
            ',' | '，' => result.push('，'),
            '!' | '！' => result.push('！'),
            '\u{FEFF}' => {}
            '\u{0085}' => result.push(ch),
            c if c.is_whitespace() => {}
            c => result.push(c),
        }
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validates_rule_limits_and_duplicates() {
        assert!(AdminRules {
            refusals: vec!["无法回答".into()],
            expansions: vec!["补充一下".into()],
            direct: vec!["小纽".into()],
        }
        .validate()
        .is_ok());

        assert_eq!(
            AdminRules {
                refusals: vec!["重复".into(), "重复".into()],
                ..Default::default()
            }
            .validate(),
            Err(RulesError::InvalidRule)
        );
        assert_eq!(
            AdminRules {
                refusals: vec![" 空格".into()],
                ..Default::default()
            }
            .validate(),
            Err(RulesError::InvalidRule)
        );
        assert_eq!(
            AdminRules {
                refusals: vec!["规则".repeat(41)],
                ..Default::default()
            }
            .validate(),
            Err(RulesError::InvalidRule)
        );
    }

    #[test]
    fn validates_direct_prefix_character_set_and_overlap() {
        assert_eq!(
            AdminRules {
                direct: vec!["A".into()],
                ..Default::default()
            }
            .validate(),
            Err(RulesError::InvalidDirectPrefix)
        );
        assert_eq!(
            AdminRules {
                direct: vec!["小纽".into(), "小纽助手".into()],
                ..Default::default()
            }
            .validate(),
            Err(RulesError::OverlappingDirectPrefixes)
        );
        assert_eq!(
            AdminRules {
                direct: vec!["小纽".into(), "DeepSeek".into()],
                ..Default::default()
            }
            .validate(),
            Ok(())
        );
    }

    #[test]
    fn normalizes_only_the_oem_hook_equivalent_characters() {
        assert_eq!(
            normalize_admin_reply(" 你好,世界!\u{FEFF} "),
            "你好，世界！"
        );
        assert_eq!(normalize_admin_reply("A\u{0085}B"), "A\u{0085}B");
    }
}
