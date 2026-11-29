use serde::Deserialize;
pub mod client;
pub mod runtime;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OemInstruction {
    pub kind: &'static str,
    pub dialog_id: String,
    pub text: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ArmResult {
    pub dialog_id: String,
    pub accepted: bool,
}

pub fn valid_dialog_id(value: &str) -> bool {
    (31..=32).contains(&value.len()) && value.bytes().all(|byte| byte.is_ascii_hexdigit())
}

pub fn parse_oem(line: &str) -> Option<OemInstruction> {
    let marker = "instruction=";
    let json = line.get(line.find(marker)? + marker.len()..)?.trim();

    #[derive(Deserialize)]
    struct Header {
        namespace: String,
        name: String,
        dialog_id: String,
    }
    #[derive(Deserialize)]
    struct SkillIcon {
        description: String,
    }
    #[derive(Deserialize)]
    struct ResultText {
        text: String,
    }
    #[derive(Deserialize)]
    struct Payload {
        #[serde(default)]
        text: String,
        #[serde(default)]
        is_final: bool,
        #[serde(default)]
        skill_icon: Option<SkillIcon>,
        #[serde(default)]
        results: Vec<ResultText>,
    }
    #[derive(Deserialize)]
    struct Envelope {
        header: Header,
        payload: Payload,
    }

    let event: Envelope = serde_json::from_str(json).ok()?;
    let dialog_id = event.header.dialog_id.to_ascii_lowercase();
    if !valid_dialog_id(&dialog_id) {
        return None;
    }

    let event_name = format!("{}.{}", event.header.namespace, event.header.name);
    let (kind, text) = match event_name.as_str() {
        "SpeechRecognizer.RecognizeResult" if event.payload.is_final => {
            ("asr", event.payload.results.first()?.text.as_str())
        }
        "Template.General" if event.payload.skill_icon.as_ref()?.description == "智能问答" => {
            ("knowledge", event.payload.text.as_str())
        }
        _ => return None,
    };

    let text = text.trim();
    if text.is_empty() {
        return None;
    }
    Some(OemInstruction {
        kind,
        dialog_id,
        text: text.to_owned(),
    })
}

pub fn parse_arm_result(line: &str) -> Option<ArmResult> {
    let body = line.strip_prefix("XIAONEXUS_ARM:")?;
    let (id, accepted) = body.split_once(':')?;
    if !valid_dialog_id(id) || (accepted != "0" && accepted != "1") {
        return None;
    }
    Some(ArmResult {
        dialog_id: id.to_ascii_lowercase(),
        accepted: accepted == "1",
    })
}

pub fn parse_arm_reason(line: &str) -> Option<&str> {
    let reason = line.strip_prefix("XIAONEXUS_ARM_REASON:")?;
    if !(8..=80).contains(&reason.len())
        || !reason
            .bytes()
            .all(|b| b.is_ascii_uppercase() || b == b'_' || b == b':')
    {
        return None;
    }
    Some(reason)
}

pub fn parse_gate(line: &str) -> Option<String> {
    #[derive(Deserialize)]
    struct Payload {
        kind: String,
        dialog_id: String,
    }
    #[derive(Deserialize)]
    struct Message {
        #[serde(rename = "type")]
        message_type: String,
        payload: Payload,
    }
    let message: Message = serde_json::from_str(line).ok()?;
    if message.message_type != "send"
        || message.payload.kind != "gate_accepted"
        || !valid_dialog_id(&message.payload.dialog_id)
    {
        return None;
    }
    Some(message.payload.dialog_id.to_ascii_lowercase())
}

pub fn frida_inject_args(pid: u32, script: &str) -> Vec<String> {
    vec![
        "-p".to_owned(),
        pid.to_string(),
        "-s".to_owned(),
        script.to_owned(),
        "-i".to_owned(),
    ]
}

pub fn parse_oem_process_list(ps: &str) -> Result<u32, String> {
    let mut zygotes = std::collections::HashSet::new();
    for line in ps.lines() {
        let fields: Vec<_> = line.split_whitespace().collect();
        if fields.len() >= 3 && matches!(fields.last(), Some(&"zygote") | Some(&"zygote64")) {
            if let Ok(pid) = fields[1].parse::<u32>() {
                if pid > 0 {
                    zygotes.insert(pid);
                }
            }
        }
    }

    let mut found = Vec::new();
    for line in ps.lines() {
        let fields: Vec<_> = line.split_whitespace().collect();
        if fields.len() < 3 || fields.last() != Some(&"com.xiaomi.micolauncher") {
            continue;
        }
        let Ok(parent) = fields[2].parse::<u32>() else {
            continue;
        };
        let Ok(pid) = fields[1].parse::<u32>() else {
            continue;
        };
        if pid > 0 && zygotes.contains(&parent) {
            found.push(pid);
        }
    }

    match found.as_slice() {
        [pid] => Ok(*pid),
        _ => Err(format!(
            "expected one zygote-owned OEM process, found {}",
            found.len()
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ID: &str = "0123456789abcdef0123456789abcde";

    #[test]
    fn parses_final_asr_but_not_partial_asr() {
        let line = format!(
            "I MICO.cap: instruction={{\"header\":{{\"namespace\":\"SpeechRecognizer\",\"name\":\"RecognizeResult\",\"dialog_id\":\"{ID}\"}},\"payload\":{{\"is_final\":true,\"results\":[{{\"text\":\"测试问题\"}}]}}}}"
        );
        let event = parse_oem(&line).unwrap();
        assert_eq!(event.kind, "asr");
        assert_eq!(event.dialog_id, ID);
        assert_eq!(event.text, "测试问题");
        assert!(parse_oem(&line.replace("\"is_final\":true", "\"is_final\":false")).is_none());
    }

    #[test]
    fn ignores_non_knowledge_general_cards() {
        let line = format!(
            "instruction={{\"header\":{{\"namespace\":\"Template\",\"name\":\"General\",\"dialog_id\":\"{ID}\"}},\"payload\":{{\"text\":\"卡片\",\"skill_icon\":{{\"description\":\"计算器\"}}}}}}"
        );
        assert!(parse_oem(&line).is_none());
    }

    #[test]
    fn parses_gate_and_arm_acknowledgement() {
        let gate = format!(
            "{{\"type\":\"send\",\"payload\":{{\"kind\":\"gate_accepted\",\"dialog_id\":\"{ID}\"}}}}"
        );
        assert_eq!(parse_gate(&gate).as_deref(), Some(ID));
        assert_eq!(
            parse_arm_result(&format!("XIAONEXUS_ARM:{ID}:1")),
            Some(ArmResult {
                dialog_id: ID.to_owned(),
                accepted: true
            })
        );
        assert_eq!(
            parse_arm_reason("XIAONEXUS_ARM_REASON:HOOK_READY"),
            Some("HOOK_READY")
        );
    }

    #[test]
    fn matches_exactly_one_zygote_owned_launcher() {
        let ps = "USER PID PPID NAME\nroot 100 1 zygote\nshell 200 100 com.xiaomi.micolauncher\nshell 201 1 com.xiaomi.micolauncher";
        assert_eq!(parse_oem_process_list(ps), Ok(200));
    }

    #[test]
    fn reproduces_inject_command_arguments() {
        assert_eq!(
            frida_inject_args(123, "/data/gate.js"),
            vec!["-p", "123", "-s", "/data/gate.js", "-i"]
        );
    }
}

pub mod update_slot;

pub mod router;
