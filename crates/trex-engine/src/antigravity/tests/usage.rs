//! El informe de `/usage` y su lectura.
use serde_json::{json, Value};

use crate::antigravity::usage::{parse_antigravity_usage, UsageReader};
use crate::json::record;

pub const REPORT: &str = "### Session Usage
- **Session total:** 13,224 tokens (prompt: 13,138, completion: 6, thinking: 80)

### Quota Limits
- **Gemini Models**
  *(Models within this group: Gemini Flash, Gemini Pro)*
  - **Weekly Limit Remaining:** 95% remaining (resets Nov 01, 2026, 16:02 UTC)
- **Claude and GPT models**
  *(Models within this group: Claude Opus, Claude Sonnet, GPT-OSS)*
  - **Weekly Limit Remaining:** 100% remaining (resets Nov 01, 2026, 16:02 UTC)";

#[test]
fn the_official_report_keeps_thinking_separate_from_completion_and_reads_real_quotas() {
    let read = parse_antigravity_usage(REPORT, Some("Google AI Plus")).unwrap();
    let (usage, plan) = (read.api_usage.unwrap(), read.plan.unwrap());
    assert_eq!((usage.total_tokens, usage.output_tokens, usage.reasoning_tokens, usage.cost_usd, usage.requests), (Some(13224), Some(6), Some(80), None, None));
    assert_eq!(plan.windows.iter().map(|window| window.percent).collect::<Vec<_>>(), [5.0, 0.0]);
    assert_eq!((plan.windows[0].resets_at, plan.plan.as_deref()), (Some(1_793_548_920_000), Some("Google AI Plus")));
}

#[test]
fn the_report_parser_refuses_unexpected_formats_and_never_guesses_the_zone_or_zero_usage() {
    let failure = |report: &str| parse_antigravity_usage(report, None).unwrap_err();
    assert!(failure("not a usage report").contains("formato"));
    assert!(failure(&REPORT.replace("% remaining", "% left")).contains("cuotas"));
    assert!(failure(&REPORT.replace("13,224", "13,24")).contains("inválidos"));
    assert_eq!(parse_antigravity_usage(&REPORT.replace(" UTC", ""), None).unwrap().plan.unwrap().windows[0].resets_at, None);
    assert_eq!(parse_antigravity_usage("### Session Usage\n- **Session total:** data not available yet", None).unwrap().api_usage, None);
}

#[test]
fn the_reader_only_runs_advertised_commands_and_captures_chunks_apart_from_the_chat() {
    let see = |reader: &mut UsageReader, session: &str, update: Value| reader.observe(session, record(&update).unwrap());
    let part = |text: &str| json!({ "sessionUpdate": "agent_message_chunk", "content": { "type": "text", "text": text } });
    let mut reader = UsageReader::default();
    assert!(!reader.supported());
    see(&mut reader, "session", json!({ "sessionUpdate": "available_commands_update", "availableCommands": [{ "name": "usage" }] }));
    assert!(reader.supported());
    let done = json!({ "stopReason": "end_turn" });
    assert_eq!(reader.begin("session"), json!({ "sessionId": "session", "prompt": [{ "type": "text", "text": "/usage" }] }));
    assert!(!see(&mut reader, "other", part("wrong")));
    assert!(see(&mut reader, "session", part(&REPORT[..100])) && see(&mut reader, "session", part(&REPORT[100..])));
    assert_eq!(reader.finish(record(&done).unwrap(), None).unwrap().plan.unwrap().windows.len(), 2);
    // Al acabar, lo que diga la sesión vuelve a ser del chat; y si se mezcló algo más, el informe no vale.
    assert!(!see(&mut reader, "session", part("Hola")));
    reader.begin("session");
    assert!(see(&mut reader, "session", json!({ "sessionUpdate": "tool_call", "toolCallId": "t" })));
    assert!(reader.finish(record(&done).unwrap(), None).unwrap_err().contains("no confirmó"));
}
