//! Exercise a real native worker with deterministic model responses and no paid session.
#![cfg(target_os = "linux")]
use anyhow::Result;
use codex_core::TurnInputRequest;
use codex_features::Feature;
use codex_protocol::config_types::ApprovalsReviewer;
use codex_protocol::models::PermissionProfile;
use codex_protocol::openai_models::ToolMode;
use codex_protocol::protocol::{AskForApproval, EventMsg, ThreadSettingsOverrides};
use codex_protocol::request_permissions::{PermissionGrantScope, RequestPermissionsResponse};
use codex_protocol::user_input::UserInput;
use core_test_support::AnswerPrompt;
use core_test_support::responses::{
    ev_assistant_message, ev_completed, ev_function_call, ev_response_created, mount_sse_sequence,
    sse, start_mock_server,
};
use core_test_support::test_codex::{local_requests, test_codex, turn_permission_fields};
use core_test_support::wait_for_event;
use serde_json::{Value, json};

#[tokio::test]
async fn swarm_native_workspace_write() -> Result<()> {
    Box::pin(run_with_git_decision(true)).await
}

#[tokio::test]
async fn swarm_declined_git_grant_starts_no_workers() -> Result<()> {
    Box::pin(run_with_git_decision(false)).await
}

async fn run_with_git_decision(approved: bool) -> Result<()> {
    if !std::path::Path::new("/usr/bin/bwrap").exists() {
        return Ok(());
    }
    let server = start_mock_server().await;
    let call = |id: &str, name: &str, args: Value| {
        sse(vec![
            ev_response_created(id),
            ev_function_call(id, name, &args.to_string()),
            ev_completed(id),
        ])
    };
    let task = json!({
        "task_id":"demo","goal":"create hello","allowed_paths":["hello"],
        "verify_commands":["grep -Fx hello hello"],"depends_on":[]
    });
    let mut sequence = vec![call("plan", "run_swarm", json!({"tasks":[task]}))];
    if approved {
        sequence.push(call(
            "edit",
            "write_file",
            json!({"path":"hello","contents":"hello","delete":false}),
        ));
        sequence.push(call(
            "finish",
            "report_result",
            json!({"summary":"created","risks":"none"}),
        ));
    }
    sequence.push(sse(vec![
        ev_response_created("done"),
        ev_assistant_message("answer", "done"),
        ev_completed("done"),
    ]));
    let mock = mount_sse_sequence(&server, sequence).await;
    let test = test_codex()
        .with_config(|c| {
            c.features.enable(Feature::MultiAgentV2).expect("enable v2");
        })
        .with_model("gpt-5.5")
        .with_model_info_override("gpt-5.5", |m| m.tool_mode = Some(ToolMode::CodeModeOnly))
        .build(&server)
        .await?;
    let root = test.cwd_path();
    for args in [
        vec!["init", "-q"],
        vec!["config", "user.name", "Test"],
        vec!["config", "user.email", "test@example.org"],
        vec!["commit", "--allow-empty", "-qm", "base"],
    ] {
        assert!(
            std::process::Command::new("git")
                .current_dir(root)
                .args(args)
                .status()?
                .success()
        );
    }
    let (sandbox_policy, permission_profile) =
        turn_permission_fields(PermissionProfile::workspace_write(), root);
    let id = uuid::Uuid::new_v4().simple().to_string();
    test.codex
        .start_or_steer_turn(
            TurnInputRequest::user_input(vec![UserInput::Text {
                text: format!("/swarm [run={id}] create hello"),
                text_elements: vec![],
            }])
            .with_thread_settings(ThreadSettingsOverrides {
                environments: Some(local_requests(test.config.cwd.clone())),
                approval_policy: Some(AskForApproval::OnRequest),
                approvals_reviewer: Some(ApprovalsReviewer::User),
                sandbox_policy: Some(sandbox_policy),
                permission_profile,
                ..Default::default()
            }),
        )
        .await?;
    let event = wait_for_event(&test.codex, |e| {
        matches!(
            e,
            EventMsg::RequestPermissions(_) | EventMsg::TurnComplete(_) | EventMsg::Error(_)
        )
    })
    .await;
    let EventMsg::RequestPermissions(request) = event else {
        for r in mock.requests() {
            let b = r.body_json();
            eprintln!(
                "tools {} last {:?}",
                b["tools"],
                b["input"].as_array().and_then(|v| v.last())
            );
        }
        anyhow::bail!("expected parent approval, got {event:?}")
    };
    assert!(serde_json::to_string(&request.permissions)?.contains(".git"));
    test.codex
        .answer_permissions(
            &request,
            RequestPermissionsResponse {
                permissions: if approved {
                    request.permissions.clone()
                } else {
                    Default::default()
                },
                scope: PermissionGrantScope::Turn,
                strict_auto_review: false,
            },
        )
        .await?;
    wait_for_event(&test.codex, |e| matches!(e, EventMsg::TurnComplete(_))).await;
    if !approved {
        assert!(!root.join(".swarm").exists());
        assert_eq!(mock.requests().len(), 2);
        return Ok(());
    }
    assert!(
        root.join(".swarm")
            .join(&id)
            .join("logs/demo.log")
            .is_file()
    );
    let state: Value = serde_json::from_slice(&std::fs::read(
        root.join(".swarm").join(id).join("state.json"),
    )?)?;
    assert_eq!(state["tasks"][0]["state"], "ACCEPTED", "{state}");
    assert_eq!(std::fs::read_to_string(root.join("hello"))?, "hello");
    let requests = mock.requests();
    assert!(
        requests[0].body_json()["tools"]
            .to_string()
            .contains("run_swarm")
    );
    let tools = requests[1].body_json()["tools"].to_string();
    assert!(tools.contains("report_result") && !tools.contains("spawn_agent"));
    Ok(())
}
