use serde::{Deserialize, Serialize};

pub const AGENT_ADDRESS: &str = "127.0.0.1:18765";
pub const MAX_QUERY_CHARS: usize = 600;
pub const MAX_NATIVE_ANSWER_CHARS: usize = 1_600;
pub const MAX_REQUEST_BYTES: usize = 8_192;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct QueryRequest {
    pub kind: QueryKind,
    pub dialog_id: String,
    pub query: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub native_answer: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RequestDecodeError {
    TooLarge,
    InvalidJson,
}

pub fn decode_query_request(bytes: &[u8]) -> Result<QueryRequest, RequestDecodeError> {
    if bytes.len() > MAX_REQUEST_BYTES {
        return Err(RequestDecodeError::TooLarge);
    }
    serde_json::from_slice(bytes).map_err(|_| RequestDecodeError::InvalidJson)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum QueryKind {
    Refusal,
    Expand,
    Direct,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ValidationError {
    InvalidDialogId,
    EmptyQuery,
    QueryTooLong,
    MissingPreviousAnswer,
    PreviousAnswerTooLong,
    UnexpectedPreviousAnswer,
}

impl QueryRequest {
    pub fn validate(&self) -> Result<(), ValidationError> {
        if !valid_dialog_id(&self.dialog_id) {
            return Err(ValidationError::InvalidDialogId);
        }

        let query = self.query.trim();
        if query.is_empty() {
            return Err(ValidationError::EmptyQuery);
        }
        if query.chars().count() > MAX_QUERY_CHARS {
            return Err(ValidationError::QueryTooLong);
        }

        let previous = self.native_answer.as_deref().unwrap_or_default();
        if previous.chars().count() > MAX_NATIVE_ANSWER_CHARS {
            return Err(ValidationError::PreviousAnswerTooLong);
        }

        match self.kind {
            QueryKind::Expand if previous.trim().is_empty() => {
                Err(ValidationError::MissingPreviousAnswer)
            }
            QueryKind::Expand => Ok(()),
            QueryKind::Refusal | QueryKind::Direct if !previous.is_empty() => {
                Err(ValidationError::UnexpectedPreviousAnswer)
            }
            QueryKind::Refusal | QueryKind::Direct => Ok(()),
        }
    }

    pub fn answer_query(&self) -> String {
        if self.kind != QueryKind::Expand {
            return self.query.clone();
        }

        format!(
            "请重新、详细且准确地回答下面这个问题；先前小爱的回答仅供参考，可能过于简略或有误，请自行核实并纠正，不要只扩写旧答案。\n原始问题：{}\n小爱之前的回答：{}",
            self.query,
            self.native_answer.as_deref().unwrap_or_default()
        )
    }
}

pub fn valid_dialog_id(value: &str) -> bool {
    (31..=32).contains(&value.len()) && value.bytes().all(|byte| byte.is_ascii_hexdigit())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn request(
        kind: QueryKind,
        dialog_id: &str,
        query: &str,
        native: Option<&str>,
    ) -> QueryRequest {
        QueryRequest {
            kind,
            dialog_id: dialog_id.to_owned(),
            query: query.to_owned(),
            native_answer: native.map(str::to_owned),
        }
    }

    #[test]
    fn accepts_existing_refusal_and_direct_contract() {
        for kind in [QueryKind::Refusal, QueryKind::Direct] {
            assert!(
                request(kind, "0123456789abcdef0123456789abcde", "问题", None)
                    .validate()
                    .is_ok()
            );
        }
    }

    #[test]
    fn expand_requires_previous_answer() {
        assert_eq!(
            request(
                QueryKind::Expand,
                "0123456789abcdef0123456789abcde",
                "问题",
                None
            )
            .validate(),
            Err(ValidationError::MissingPreviousAnswer)
        );
    }

    #[test]
    fn rejects_bad_dialog_and_limits() {
        assert_eq!(
            request(QueryKind::Direct, "not-a-dialog", "问题", None).validate(),
            Err(ValidationError::InvalidDialogId)
        );
        assert_eq!(
            request(
                QueryKind::Direct,
                "0123456789abcdef0123456789abcde",
                &"问".repeat(601),
                None
            )
            .validate(),
            Err(ValidationError::QueryTooLong)
        );
    }

    #[test]
    fn decoder_enforces_body_size_and_strict_json_contract() {
        let valid =
            r#"{"kind":"direct","dialog_id":"0123456789abcdef0123456789abcde","query":"问题"}"#
                .as_bytes();
        assert!(decode_query_request(valid).is_ok());
        assert_eq!(
            decode_query_request(&vec![b' '; MAX_REQUEST_BYTES + 1]),
            Err(RequestDecodeError::TooLarge)
        );
        let unknown = r#"{"kind":"direct","dialog_id":"0123456789abcdef0123456789abcde","query":"问题","extra":true}"#.as_bytes();
        assert_eq!(
            decode_query_request(unknown),
            Err(RequestDecodeError::InvalidJson)
        );
        let trailing =
            r#"{"kind":"direct","dialog_id":"0123456789abcdef0123456789abcde","query":"问题"} {}"#
                .as_bytes();
        assert_eq!(
            decode_query_request(trailing),
            Err(RequestDecodeError::InvalidJson)
        );
    }

    #[test]
    fn expand_prompt_keeps_original_question_and_previous_answer() {
        let value = request(
            QueryKind::Expand,
            "0123456789abcdef0123456789abcde",
            "原始问题",
            Some("之前回答"),
        );
        assert!(value.validate().is_ok());
        let prompt = value.answer_query();
        assert!(prompt.contains("原始问题：原始问题"));
        assert!(prompt.contains("小爱之前的回答：之前回答"));
    }
}
