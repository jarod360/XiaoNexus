use std::collections::HashMap;
use std::time::{Duration, Instant};
use unicode_categories::UnicodeCategories;

const EXPAND_ACTIONS: &[&str] = &[
    "补充",
    "完善",
    "补全",
    "展开",
    "详细",
    "细讲",
    "细说",
    "讲清楚",
    "说清楚",
    "讲透",
    "重讲",
    "重新回答",
    "重新解释",
    "再回答",
    "多讲",
    "接着讲",
    "接着说",
    "扩展",
    "拓展",
    "纠正",
    "更正",
];
const PRIOR_REFERENCES: &[&str] = &[
    "刚才",
    "刚刚",
    "上一轮",
    "上轮",
    "上一个问题",
    "上个问题",
    "之前",
    "前面",
    "那个回答",
    "那个问题",
    "你刚才",
];
const ANSWER_OBJECTS: &[&str] = &[
    "回答", "答案", "问题", "问答", "解释", "内容", "说的", "讲的", "那段", "知识",
];
const NATIVE_ACTIONS: &[&str] = &[
    "开灯",
    "关灯",
    "打开",
    "关闭",
    "播放",
    "暂停",
    "停止播放",
    "音量",
    "下一首",
    "上一首",
    "退出",
    "闹钟",
    "定时",
    "设置",
    "门铃",
    "米家",
    "空调",
];
const BRIEF_EXPANDS: &[&str] = &[
    "补充",
    "完善",
    "补全",
    "展开讲讲",
    "展开",
    "详细",
    "细讲",
    "细说",
    "讲详细",
    "说详细",
    "详细讲",
    "详细说",
    "讲清楚",
    "说清楚",
    "重新回答",
    "重新解释",
    "多讲",
    "接着讲",
];
const BRIEF_SUFFIXES: &[&str] = &["一下", "下", "一点", "点", "一些", "些", "一遍", "吧"];
const STRIP_PREFIXES: &[&str] = &[
    "请你",
    "请",
    "帮我",
    "给我",
    "小爱同学",
    "小爱",
    "让deepseek",
    "deepseek",
    "你",
];

pub fn canon(value: &str) -> String {
    value
        .chars()
        .filter(|ch| !ch.is_whitespace() && !ch.is_punctuation() && !ch.is_symbol())
        .flat_map(char::to_lowercase)
        .collect()
}

fn has_any(value: &str, options: &[&str]) -> bool {
    options.iter().any(|word| value.contains(word))
}

fn is_brief_expand(value: &str) -> bool {
    let mut normalized = canon(value);
    for _ in 0..4 {
        let old = normalized.clone();
        if let Some(prefix) = STRIP_PREFIXES.iter().find(|p| normalized.starts_with(**p)) {
            normalized = normalized[prefix.len()..].to_owned();
        }
        if old == normalized {
            break;
        }
    }
    for leading in ["", "再"] {
        for action in BRIEF_EXPANDS {
            if let Some(rest) = normalized.strip_prefix(&format!("{leading}{action}")) {
                if rest.is_empty() || BRIEF_SUFFIXES.iter().any(|suffix| rest == *suffix) {
                    return true;
                }
            }
        }
    }
    false
}

pub fn is_expand(value: &str) -> bool {
    let normalized = canon(value);
    if normalized.is_empty()
        || normalized.chars().count() > 60
        || normalized.ends_with("怎么样")
        || has_any(&normalized, NATIVE_ACTIONS)
    {
        return false;
    }
    if is_brief_expand(value) {
        return true;
    }
    has_any(&normalized, EXPAND_ACTIONS)
        && has_any(&normalized, PRIOR_REFERENCES)
        && has_any(&normalized, ANSWER_OBJECTS)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Dialog {
    pub query: String,
    pub at: Instant,
    pub expand: bool,
    pub routed: bool,
    pub native_query: String,
    pub native_answer: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Knowledge {
    pub dialog_id: String,
    pub query: String,
    pub answer: String,
    pub at: Instant,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RouteAction {
    pub kind: &'static str,
    pub id: String,
    pub query: String,
    pub answer: String,
}

impl RouteAction {
    fn new(kind: &'static str, id: &str) -> Self {
        Self {
            kind,
            id: id.to_owned(),
            query: String::new(),
            answer: String::new(),
        }
    }
}

#[derive(Debug, Default)]
pub struct Router {
    pub last: String,
    pub previous: Option<Knowledge>,
    pub dialogs: HashMap<String, Dialog>,
    pub expansions: Vec<String>,
}

impl Router {
    pub fn feed(&mut self, kind: &str, id: &str, text: &str, now: Instant) -> RouteAction {
        self.dialogs.retain(|_, dialog| {
            now.saturating_duration_since(dialog.at) <= Duration::from_secs(300)
        });

        if kind == "asr" {
            if self.dialogs.contains_key(id) {
                return RouteAction::new("", "");
            }
            let previous_id = self.last.clone();
            self.last = id.to_owned();
            let mut expand = is_expand(text);
            let normalized = canon(text);
            let custom = !normalized.is_empty()
                && !has_any(&normalized, NATIVE_ACTIONS)
                && self
                    .expansions
                    .iter()
                    .any(|phrase| normalized == canon(phrase));
            expand |= custom;

            if custom || (expand && is_brief_expand(text)) {
                expand = self.previous.as_ref().is_some_and(|previous| {
                    previous.dialog_id == previous_id
                        && now >= previous.at
                        && now.duration_since(previous.at) <= Duration::from_secs(60)
                });
            }

            let mut dialog = Dialog {
                query: text.to_owned(),
                at: now,
                expand,
                routed: false,
                native_query: String::new(),
                native_answer: String::new(),
            };

            if expand {
                if let Some(previous) = self.previous.as_ref().filter(|previous| {
                    previous.dialog_id == previous_id
                        && now >= previous.at
                        && now.duration_since(previous.at) <= Duration::from_secs(300)
                }) {
                    dialog.native_query = previous.query.clone();
                    dialog.native_answer = previous.answer.clone();
                    let action = RouteAction::new("arm_expand", id);
                    self.insert_dialog(id, dialog);
                    return action;
                }
                self.insert_dialog(id, dialog);
                return RouteAction::new("expand_unavailable", id);
            }

            self.insert_dialog(id, dialog);
            return RouteAction::new("arm", id);
        }

        if kind == "knowledge" && id == self.last {
            if let Some(dialog) = self.dialogs.get(id).filter(|dialog| !dialog.expand) {
                self.previous = Some(Knowledge {
                    dialog_id: id.to_owned(),
                    query: dialog.query.clone(),
                    answer: text.to_owned(),
                    at: now,
                });
            }
        }
        RouteAction::new("", "")
    }

    fn insert_dialog(&mut self, id: &str, dialog: Dialog) {
        self.dialogs.insert(id.to_owned(), dialog);
        if self.dialogs.len() > 64 {
            if let Some(oldest) = self
                .dialogs
                .iter()
                .min_by_key(|(_, dialog)| dialog.at)
                .map(|(id, _)| id.clone())
            {
                self.dialogs.remove(&oldest);
            }
        }
    }

    pub fn gate(&mut self, id: &str, now: Instant) -> RouteAction {
        let Some(dialog) = self.dialogs.get_mut(id) else {
            return RouteAction::new("", "");
        };
        if dialog.routed || now.saturating_duration_since(dialog.at) > Duration::from_secs(12) {
            return RouteAction::new("", "");
        }
        if dialog.expand && (dialog.native_query.is_empty() || dialog.native_answer.is_empty()) {
            return RouteAction::new("", "");
        }
        dialog.routed = true;
        if dialog.expand {
            RouteAction {
                kind: "expand",
                id: id.to_owned(),
                query: dialog.native_query.clone(),
                answer: dialog.native_answer.clone(),
            }
        } else {
            RouteAction {
                kind: "refusal",
                id: id.to_owned(),
                query: dialog.query.clone(),
                answer: String::new(),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn id(ch: char) -> String {
        std::iter::repeat(ch).take(32).collect()
    }

    #[test]
    fn routes_refusal_only_for_matching_dialog_and_once() {
        let now = Instant::now();
        let a = id('a');
        let mut router = Router::default();
        assert_eq!(router.feed("asr", &a, "为什么海水是咸的", now).kind, "arm");
        assert_eq!(router.gate(&id('b'), now).kind, "");
        assert_eq!(router.gate(&a, now).kind, "refusal");
        assert_eq!(router.gate(&a, now).kind, "");
    }

    #[test]
    fn expands_only_the_previous_oem_knowledge_answer() {
        let now = Instant::now();
        let a = id('a');
        let b = id('b');
        let c = id('c');
        let mut router = Router::default();
        router.feed("asr", &a, "黑洞是什么", now);
        router.feed("knowledge", &a, "一种时空区域", now);
        assert_eq!(
            router
                .feed(
                    "asr",
                    &b,
                    "让DeepSeek完善下小爱同学上轮的回答",
                    now + Duration::from_secs(1)
                )
                .kind,
            "arm_expand"
        );
        let action = router.gate(&b, now + Duration::from_secs(1));
        assert_eq!(action.kind, "expand");
        assert_eq!(action.query, "黑洞是什么");
        assert_eq!(action.answer, "一种时空区域");
        assert_eq!(router.gate(&b, now + Duration::from_secs(1)).kind, "");
        assert_eq!(
            router
                .feed(
                    "asr",
                    &c,
                    "让DeepSeek完善下小爱同学上轮的回答",
                    now + Duration::from_secs(2)
                )
                .kind,
            "expand_unavailable"
        );
    }

    #[test]
    fn rejects_compound_native_commands_and_stale_context() {
        assert!(!is_expand(
            "小爱请帮我关灯，再让DeepSeek完善下小爱同学上轮的回答"
        ));
        assert!(!is_expand(
            "今天让DeepSeek完善一下小爱同学上一轮的回答怎么样"
        ));
        let now = Instant::now();
        let a = id('a');
        let b = id('b');
        let mut router = Router::default();
        router.feed("asr", &a, "什么是地球", now);
        router.feed("knowledge", &a, "一颗行星", now);
        assert_eq!(
            router
                .feed("asr", &b, "补充下", now + Duration::from_secs(61))
                .kind,
            "arm"
        );
    }

    #[test]
    fn requires_context_for_brief_expansion() {
        assert!(is_expand("补充下"));
        assert!(is_expand("再详细点"));
        assert!(is_expand("展开讲讲"));
        assert!(!is_expand("详细说一下天气"));
    }
}
