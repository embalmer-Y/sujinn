//! 手动集成测试：让 DSH 通过 ACP 使用 sujinn 开发网关的 mock 模型。
//!
//! 运行：`cargo test -p sujinn-adapters --test dsh_gateway -- --ignored --nocapture`

use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::Duration;

use sujinn_adapters::{
    AgentAdapter, AllowAll, DshAdapter, DshProviderConfig, Permission, WorkerEvent, WorkerRequest,
};
use sujinn_gateway::{GatewayConfig, GatewayState, UsageLedger, hash_token, router};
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
