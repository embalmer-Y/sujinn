//! DSH 适配器的集成测试：需要本机有 `dsh`。没有时跳过。

use std::sync::Arc;
use std::time::Duration;

use sujinn_adapters::{AgentAdapter, AllowAll, DshAdapter, Permission, WorkerEvent, WorkerRequest};

fn request(cwd: std::path::PathBuf) -> WorkerRequest {
    WorkerRequest {
        bot_id: "b-test".into(),
        subtask_id: "s-test".into(),
        cwd,
        prompt: "只回复 OK".into(),
        system_prompt: "You are a test bot. Reply in one word.".into(),
        session_id: None,
        permission: Permission::ReadOnly,
        model: None,
        reasoning_effort: None,
        mcp_servers: vec![],
        env: Default::default(),
    }
}

async fn adapter() -> Option<DshAdapter> {
    let base = tempfile::tempdir().unwrap().keep();
    let adapter = DshAdapter::new(base, Arc::new(AllowAll));
    let status = adapter.detect().await;
    if !status.available {
        eprintln!("skipping: dsh is not available: {:?}", status.reason);
        return None;
    }
    println!("dsh version: {:?}", status.version);
    Some(adapter)
}

#[tokio::test]
async fn dsh_starts_a_session_and_finishes() {
    let Some(adapter) = adapter().await else {
        return;
    };
    let cwd = tempfile::tempdir().unwrap();
    let mut handle = adapter
        .start(request(cwd.path().to_path_buf()))
        .await
        .unwrap();

    let result = tokio::time::timeout(Duration::from_secs(120), handle.done)
        .await
        .expect("dsh did not finish within 120s")
        .expect("worker task dropped");

    let mut session_event = None;
    let mut final_event = None;
    while let Ok(event) = handle.events.try_recv() {
        match event {
            WorkerEvent::Session { session_id } => session_event = Some(session_id),
            WorkerEvent::Final { text } => final_event = Some(text),
            other => println!("event: {other:?}"),
        }
    }

    // 不管有没有 API key，会话都必须先建立起来。
    let session_id = session_event.expect("no session event");
    assert!(!session_id.is_empty());
    assert!(
        final_event.is_some(),
        "the adapter must always emit a final event"
    );
    if result.error.is_none() {
        // 本机有可用的 API key：对话成功。
        assert!(!result.final_text.is_empty());
    } else {
        // 本机没有 API key（或网络问题）：错误信息来自 DSH，会话 id 仍然有效，可以续接。
        println!("expected failure on this machine: {:?}", result.error);
    }
    assert!(!result.session_id.is_empty());
}

#[tokio::test]
async fn cancelling_a_running_turn_reports_cancelled() {
    let Some(adapter) = adapter().await else {
        return;
    };
    let cwd = tempfile::tempdir().unwrap();
    let handle = adapter
        .start(request(cwd.path().to_path_buf()))
        .await
        .unwrap();
    handle.cancel.cancel();

    let result = tokio::time::timeout(Duration::from_secs(60), handle.done)
        .await
        .expect("cancel did not settle within 60s")
        .expect("worker task dropped");
    // 取消可能发生在会话建立之前，也可能在提示词进行中；两种情况都必须结束。
    assert!(
        result.error.is_some(),
        "a cancelled run must not look like a success"
    );
}

#[tokio::test]
async fn a_session_can_be_resumed_from_another_process() {
    let Some(adapter) = adapter().await else {
        return;
    };
    let cwd = tempfile::tempdir().unwrap();

    // 第一次：建立会话。
    let first = adapter
        .start(request(cwd.path().to_path_buf()))
        .await
        .unwrap();
    let first_result = tokio::time::timeout(Duration::from_secs(120), first.done)
        .await
        .expect("first run timed out")
        .unwrap();
    let session_id = first_result.session_id;
    assert!(!session_id.is_empty());

    // 第二次：另一个进程，恢复同一个会话。
    let mut second_request = request(cwd.path().to_path_buf());
    second_request.session_id = Some(session_id.clone());
    let mut second = adapter.start(second_request).await.unwrap();
    let second_result = tokio::time::timeout(Duration::from_secs(120), second.done)
        .await
        .expect("second run timed out")
        .unwrap();
    assert_eq!(second_result.session_id, session_id);
    // 恢复失败会带着 session/resume failed 的错误。
    if let Some(error) = &second_result.error {
        assert!(
            !error.contains("session/resume failed"),
            "session/resume should work across processes: {error}"
        );
    }
    let mut session_event = None;
    while let Ok(event) = second.events.try_recv() {
        if let WorkerEvent::Session { session_id } = event {
            session_event = Some(session_id);
        }
    }
    assert_eq!(session_event.as_deref(), Some(session_id.as_str()));
}
