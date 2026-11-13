use base64::{
    alphabet,
    engine::{DecodePaddingMode, GeneralPurpose, GeneralPurposeConfig},
    Engine,
};

use super::model::ActivityStatus;

/// Pi and Antigravity report root state using OSC 7501. Child records must
/// never replace the Activity's state. This consumer does not negotiate
/// support or render report text; launchers enable reporting for the process.
/// https://www.superlogical.com/rex/docs/build/program-status
pub(super) fn parse_root_status(payload: &str) -> Option<ActivityStatus> {
    // ESC ] 7501 ; <payload> ESC \ is at most 4096 bytes.
    if payload.len() > 4087 || payload.trim_start().starts_with('?') {
        return None;
    }
    let mut state = None;
    for pair in payload.split(':') {
        let Some((key, value)) = pair.split_once('=') else {
            continue;
        };
        let key = key.trim();
        let value = value.trim();
        // Even a malformed child id must not fall back to the root record.
        if key == "id" || key.len() > 16 {
            return None;
        }
        if key.is_empty()
            || !key.bytes().all(|b| b.is_ascii_lowercase())
            || !value
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"_.,+/=-".contains(&b))
        {
            continue;
        }
        match key {
            "state" => state = Some(value),
            // Validate even unused text: a bad text field invalidates the
            // complete report. Standard base64 permits omitted padding.
            "msg" if !valid_text(value, 2732, 2048) => return None,
            "title" if !valid_text(value, 256, 192) => return None,
            "app" if value.len() > 32 => return None,
            _ => {}
        }
    }
    match state? {
        "working" => Some(ActivityStatus::Working),
        "blocked" => Some(ActivityStatus::NeedsInput),
        "done" => Some(ActivityStatus::Done),
        "error" => Some(ActivityStatus::Error),
        "idle" | "clear" => Some(ActivityStatus::Idle),
        _ => None,
    }
}

fn valid_text(value: &str, encoded_limit: usize, decoded_limit: usize) -> bool {
    if value.len() > encoded_limit {
        return false;
    }
    let decoder = GeneralPurpose::new(
        &alphabet::STANDARD,
        GeneralPurposeConfig::new().with_decode_padding_mode(DecodePaddingMode::Indifferent),
    );
    decoder
        .decode(value)
        .ok()
        .filter(|bytes| bytes.len() <= decoded_limit)
        .and_then(|bytes| String::from_utf8(bytes).ok())
        .is_some_and(|text| !text.chars().any(char::is_control))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_pi_root_reports_and_optional_fields() {
        for (state, expected) in [
            ("working", ActivityStatus::Working),
            ("blocked", ActivityStatus::NeedsInput),
            ("done", ActivityStatus::Done),
            ("error", ActivityStatus::Error),
            ("idle", ActivityStatus::Idle),
            ("clear", ActivityStatus::Idle),
        ] {
            assert_eq!(
                parse_root_status(&format!("state={state}:app=pi:kind=question:msg=SGVsbG8=")),
                Some(expected)
            );
        }
        assert_eq!(
            parse_root_status("state=idle:state=working:msg=SGVsbG8:future=yes"),
            Some(ActivityStatus::Working)
        );
        assert_eq!(
            parse_root_status(" state = working : malformed : msg =  "),
            Some(ActivityStatus::Working)
        );
    }

    #[test]
    fn parses_antigravity_setup_report_with_unpadded_message() {
        // Captured from AGY 1.5.8 with AGY_CLI_OSC7501=on in an isolated home.
        assert_eq!(
            parse_root_status("state=blocked:kind=question:app=antigravity:msg=RmluaXNoIHNldHVw"),
            Some(ActivityStatus::NeedsInput)
        );
    }

    #[test]
    fn ignores_queries_unknown_states_and_all_child_records() {
        for payload in [
            "?",
            "?:states=working",
            "?:state=working",
            "app=pi",
            "state=unknown",
            "state=working:state=unknown",
            "state=working:id=child",
            "state=working:id=",
            "state=working:id=bad//id",
            "state=working:id=bad!id",
            "state=working:id=/",
        ] {
            assert_eq!(parse_root_status(payload), None, "{payload}");
        }
    }

    #[test]
    fn rejects_bad_text_and_size_limits_before_applying_state() {
        for payload in [
            "state=working:msg=A",
            "state=working:msg=/w==",
            "state=working:msg=Cg==",
            "state=working:title=woU=",
            "state=working:msg=G1sySg==",
            "state=working:msg=Cg==:msg=SGVsbG8=",
        ] {
            assert_eq!(parse_root_status(payload), None, "{payload}");
        }
        assert_eq!(
            parse_root_status(&format!("state=working:msg={}", "a".repeat(2733))),
            None
        );
        assert_eq!(
            parse_root_status(&format!("state=working:title={}", "a".repeat(257))),
            None
        );
        assert_eq!(
            parse_root_status(&format!("state=working:app={}", "a".repeat(33))),
            None
        );
        assert_eq!(
            parse_root_status(&format!("state=working:{}=ok", "a".repeat(17))),
            None
        );
        assert_eq!(
            parse_root_status(&format!("state=working:future={}", "a".repeat(4096))),
            None
        );
    }
}
