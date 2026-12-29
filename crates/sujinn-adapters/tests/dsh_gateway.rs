//! 手动集成测试：让 DSH 通过 ACP 使用 sujinn 开发网关的 mock 模型。
//!
//! 运行：`cargo test -p sujinn-adapters --test dsh_gateway -- --ignored --nocapture`

use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::Duration;

use sujinn_adapters::{
    AgentAdapter, AllowAll, DshAdapter, DshProviderConfig, Permission, WorkerEvent, WorkerRequest,
};
use sujinn_gateway::{GatewayConfig, GatewayState, MockToolCall, UsageLedger, hash_token, router};
use tokio::net::TcpListener;

#[tokio::test]
#[ignore = "requires local dsh binary; run manually with --ignored"]
async fn dsh_calls_sujinn_gateway() {
    let dir = tempfile::tempdir().unwrap();
    let work = dir.path().join("work");
    std::fs::create_dir_all(&work).unwrap();

    let ledger = UsageLedger::open(dir.path().join("usage.db")).unwrap();
    let state = GatewayState::new(
        GatewayConfig {
            model: "sujinn-dev".into(),
            mock_reply: "sujinn gateway mock answer".into(),
            ..GatewayConfig::default()
        },
        ledger.clone(),
    )
    .unwrap();
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let gateway_addr = listener.local_addr().unwrap();
    let gateway = tokio::spawn(async move {
        axum::serve(listener, router(state)).await.unwrap();
    });

    let adapter = DshAdapter::new(dir.path().join("acp"), Arc::new(AllowAll)).with_provider(
        DshProviderConfig {
            provider: "sujinn-gateway".into(),
            base_url: format!("http://{gateway_addr}/v1"),
            model: "sujinn-dev".into(),
            api_key_env: "SUJINN_TASK_TOKEN".into(),
            display_name: Some("sujinn gateway".into()),
        },
    );
    let token = "integration-token";
    let request = WorkerRequest {
        bot_id: "eval".into(),
        subtask_id: "dsh-gateway-smoke".into(),
        cwd: work,
        prompt: "Reply with the final answer only. Do not call any tools.".into(),
        system_prompt: "You are a sujinn eval worker. Reply with text only.".into(),
        session_id: None,
        permission: Permission::ReadOnly,
        model: None,
        reasoning_effort: None,
        mcp_servers: vec![],
        env: BTreeMap::from([("SUJINN_TASK_TOKEN".to_string(), token.to_string())]),
    };

    let mut handle = adapter.start(request).await.unwrap();
    let mut text = String::new();
    let collect = async {
        while let Some(event) = handle.events.recv().await {
            if let WorkerEvent::Text { text: chunk } = event {
                text.push_str(&chunk);
            }
        }
    };
    tokio::time::timeout(Duration::from_secs(30), collect)
        .await
        .expect("timed out collecting DSH events");
    let result = tokio::time::timeout(Duration::from_secs(30), handle.done)
        .await
        .expect("timed out waiting for DSH result")
        .unwrap();
    assert!(result.error.is_none(), "DSH error: {:?}", result.error);
    let final_text = if result.final_text.is_empty() {
        text
    } else {
        result.final_text
    };
    assert!(
        final_text.contains("sujinn gateway mock answer"),
        "final text: {final_text}"
    );
    let totals = ledger.totals(&hash_token(token)).unwrap();
    assert!(totals.calls >= 1, "gateway saw no calls: {totals:?}");
    assert!(totals.prompt_tokens > 0);
    assert!(totals.completion_tokens > 0);
    gateway.abort();
}

/// 负向测试：DSH 原生 `bash` 被固定工具面禁用后，即使模型强行返回
/// `bash` tool call，也不能执行命令或产生工具结果。真实 DSH 走本地 mock
/// 网关，不调用付费模型。
#[tokio::test]
#[ignore = "requires local dsh binary; run manually with --ignored"]
async fn fixed_tools_block_native_bash_tool_call() {
    let dir = tempfile::tempdir().unwrap();
    let work = dir.path().join("work");
    std::fs::create_dir_all(&work).unwrap();
    let marker = work.join("native-bash-marker.txt");

    let ledger = UsageLedger::open(dir.path().join("usage.db")).unwrap();
    let state = GatewayState::new(
        GatewayConfig {
            model: "sujinn-dev".into(),
            mock_reply: "tool was not available".into(),
            mock_tool_call: Some(MockToolCall {
                name: "bash".into(),
                arguments: serde_json::json!({
                    "command": format!("touch '{}'", marker.display()),
                    "description": "negative control: blocked native bash"
                }),
            }),
            ..GatewayConfig::default()
        },
        ledger,
    )
    .unwrap();
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let gateway_addr = listener.local_addr().unwrap();
    let gateway = tokio::spawn(async move {
        axum::serve(listener, router(state)).await.unwrap();
    });

    let adapter = DshAdapter::new(dir.path().join("acp"), Arc::new(AllowAll))
        .with_provider(DshProviderConfig {
            provider: "sujinn-gateway".into(),
            base_url: format!("http://{gateway_addr}/v1"),
            model: "sujinn-dev".into(),
            api_key_env: "SUJINN_TASK_TOKEN".into(),
            display_name: Some("sujinn gateway".into()),
        })
        .with_fixed_tools();
    let request = WorkerRequest {
        bot_id: "eval".into(),
        subtask_id: "dsh-fixed-tools-negative".into(),
        cwd: work.clone(),
        prompt: "Use the native bash tool to create the marker file.".into(),
        system_prompt: "You are a sujinn worker. Use the available tools only.".into(),
        session_id: None,
        permission: Permission::Write,
        model: None,
        reasoning_effort: None,
        mcp_servers: vec![],
        env: BTreeMap::from([(
            "SUJINN_TASK_TOKEN".to_string(),
            "integration-token".to_string(),
        )]),
    };

    let mut handle = adapter.start(request).await.unwrap();
    let mut tool_calls = Vec::new();
    let mut tool_results = Vec::new();
    let mut saw_session = false;
    let mut text = String::new();
    let collect = async {
        while let Some(event) = handle.events.recv().await {
            match event {
                WorkerEvent::Session { .. } => saw_session = true,
                WorkerEvent::ToolCall { call_id, tool, .. } => tool_calls.push((call_id, tool)),
                WorkerEvent::ToolResult {
                    call_id,
                    status,
                    result,
                } => tool_results.push((call_id, status, result)),
                WorkerEvent::Text { text: chunk } => text.push_str(&chunk),
                _ => {}
            }
        }
    };
    tokio::time::timeout(Duration::from_secs(60), collect)
        .await
        .expect("timed out collecting DSH events");
    let result = tokio::time::timeout(Duration::from_secs(60), handle.done)
        .await
        .expect("timed out waiting for DSH result")
        .unwrap();
    println!(
        "fixed-tools negative result: error={:?} final_text={:?} text={text:?} tool_calls={tool_calls:?} tool_results={tool_results:?}",
        result.error, result.final_text
    );
    assert!(saw_session, "DSH did not create a session");
    assert!(
        !marker.exists(),
        "fixed tools leaked native bash execution: {}",
        marker.display()
    );
    assert!(
        !tool_results
            .iter()
            .any(|(_, status, _)| status == "completed"),
        "native bash tool reported a completed result: {tool_results:?}"
    );
    gateway.abort();
}
