//! Decode the JSON-lines worker log into events. Inspection emits a full result
//! and a compact echo. Keep the full one and avoid dumping file bodies into chat.
use super::text;
use ratatui::{style::Stylize, text::Line};
use serde_json::Value;

fn excerpt(value: &Value, limit: usize) -> String {
    let s = value.as_str().unwrap_or_default();
    let mut out = s
        .chars()
        .filter(|c| !c.is_control() || *c == '\n')
        .take(limit)
        .collect::<String>();
    if s.len() > out.len() {
        out.push('…');
    }
    out
}

pub(super) fn events(raw: &str) -> Vec<Line<'static>> {
    let mut groups = Vec::new();
    let mut last_command = None;
    let mut inspection = false;
    for line in raw.lines() {
        let Ok(event) = serde_json::from_str::<Value>(line) else {
            groups.push(vec![
                Line::from(line.chars().take(160).collect::<String>()).dim(),
            ]);
            continue;
        };
        if !event.is_object() {
            continue;
        }
        let args = &event["input"];
        let mut rows = Vec::new();
        if let Some(tool) = event["tool"].as_str() {
            last_command = None;
            inspection = tool == "inspect_workspace";
            match tool {
                "write_file" => {
                    let action = if args["delete"] == true {
                        "Delete"
                    } else {
                        "Write"
                    };
                    rows.push(Line::from(format!("{action}  {}", text(&args["path"]))).cyan());
                    if let Some(contents) = args["contents"].as_str() {
                        rows.push(
                            Line::from(format!(
                                "{} lines · {} bytes",
                                contents.lines().count(),
                                contents.len()
                            ))
                            .dim(),
                        );
                    }
                }
                "update_progress" => {
                    rows.push(Line::from(format!("Progress  {}", text(&args["progress"]))).cyan())
                }
                "report_result" => {
                    rows.push(Line::from(format!("Report  {}", text(&args["summary"]))).cyan())
                }
                "inspect_workspace" => rows.push(Line::from("Inspect workspace").cyan()),
                _ => rows.push(Line::from(tool.to_owned()).cyan()),
            }
        } else if let Some(code) = event["exit_code"].as_i64() {
            let command = text(&event["command"]);
            if last_command.take().as_ref() == Some(&command) {
                continue;
            }
            let status = format!("Exit {code}  $ {command}");
            rows.push(if code == 0 {
                Line::from(status).green()
            } else {
                Line::from(status).red()
            });
            for key in ["stderr", "stdout"] {
                let output = excerpt(&event[key], 1000);
                if !output.is_empty() {
                    rows.push(Line::from(key).dim());
                    rows.extend(output.lines().map(|l| Line::from(l.to_owned())));
                }
            }
            last_command = inspection.then_some(command);
            inspection = false;
        }
        if !rows.is_empty() {
            groups.push(rows)
        }
    }
    groups.into_iter().rev().flatten().collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn swarm_logs_keep_repeated_checks_and_omit_write_bodies() {
        let raw = r#"{"tool":"write_file","input":{"path":"a","contents":"secret"}}
{"tool":"inspect_workspace"}
{"command":"test","exit_code":1,"stderr":"error"}
{"command":"test","exit_code":1,"stderr":"error"}
{"command":"test","exit_code":0}"#;
        let rows = events(raw)
            .iter()
            .map(ToString::to_string)
            .collect::<Vec<_>>()
            .join("\n");
        assert!(rows.starts_with("Exit 0"));
        assert_eq!(rows.matches("error").count(), 1);
        assert!(rows.contains("1 lines · 6 bytes"));
        assert!(!rows.contains("secret"));
    }
}
