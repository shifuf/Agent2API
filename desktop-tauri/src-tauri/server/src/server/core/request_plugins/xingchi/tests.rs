use super::*;

fn context(settings: &Settings, tokens: bool, protocol: &str) -> Value {
    let mut settings = settings.clone();
    settings.enabled = true;
    if tokens { settings.token_account_ids = vec!["account".into()]; }
    json!({"provider":{"id":"custom-provider","origin":"https://example.invalid/v1/responses"},
        "protocol":protocol,"path":"/v1/responses","options":options(&settings,"custom-provider","account")})
}

fn history(count: usize) -> Value {
    let mut input = vec![json!({"role":"system","content":"system exact"}),
        json!({"role":"developer","content":"developer exact"}),
        json!({"role":"user","content":"initial task exact"})];
    for index in 0..count {
        input.push(json!({"type":"function_call","call_id":format!("call-{index}"),
            "name":"exec_command","arguments":format!("{{\"cmd\":\"echo {index}\"}}") }));
        input.push(json!({"type":"function_call_output","call_id":format!("call-{index}"),
            "output":"Process exited with code 0\nOutput:\nfixture"}));
        input.push(json!({"role":"user","content":format!("steer {index}")}));
    }
    json!({"model":"wire","stream":true,"prompt_cache_key":"client-session","input":input,
        "tools":[{"type":"function","name":"exec_command"}]})
}

#[test]
fn original_middleware_is_pinned_with_mit_license() {
    let canonical = SCRIPT.replace("\r\n", "\n");
    assert_eq!(format!("{:x}", Sha256::digest(canonical.as_bytes())),
        "09de68d877822059bf52fd7434e96d7a7eb771e8fcd552e14cd3dbb7b6907d08");
    assert!(include_str!("../turn_guard_assets/LICENSE").contains("Copyright (c) 2026 Contributors"));
}

#[test]
fn context_limit_detection_handles_variable_turns_and_token_windows() {
    for turns in [105,128,200] {
        let error = GatewayError::with_status(400,format!("This conversation has reached {turns} model turns. Run /compact or /new."));
        assert_eq!(context_limit(&error),Some(ContextLimit::Turns));
    }
    let error = GatewayError::with_status(400,"当前会话模型已回复 105 轮，达到上限。Codex 请输入 /compact 压缩上下文后继续");
    assert_eq!(context_limit(&error),Some(ContextLimit::Turns));
    let error = GatewayError::with_status(400,"This conversation exceeds the context window (270k tokens per conversation)");
    assert_eq!(context_limit(&error),Some(ContextLimit::Tokens));
    let error = GatewayError::with_status(400,"too long").with_code("context_length_exceeded");
    assert_eq!(context_limit(&error),Some(ContextLimit::Tokens));
    let error = GatewayError::with_status(400,"invalid input").with_code("invalid_request_error");
    assert_eq!(context_limit(&error),None);
    let error = GatewayError::with_status(400,"This conversation exceeds the context window").with_code("invalid_prompt");
    assert_eq!(context_limit(&error),None);
}

#[test]
fn token_accounts_keep_the_turn_guard_enabled() {
    let original = history(100);
    let result = execute(original.clone(),context(&Settings::default(),true,"responses"),None).unwrap();
    let compacted = &result["body"];
    assert!(compacted["input"].as_array().unwrap().len()<original["input"].as_array().unwrap().len());
    assert_eq!(compacted["input"].as_array().unwrap().last(),original["input"].as_array().unwrap().last());
    assert!(compacted["prompt_cache_key"].as_str().unwrap().ends_with("-ep1"));
}

#[test]
fn error_recovery_compacts_histories_below_the_proactive_threshold() {
    let original = history(40);
    let mut ctx = context(&Settings::default(),false,"responses");
    assert!(execute(original.clone(),ctx.clone(),None).unwrap()["body"].is_null());
    ctx["recovery"] = "turns".into();
    let compacted = execute(original.clone(),ctx.clone(),None).unwrap()["body"].clone();
    assert!(compacted["input"].as_array().unwrap().len()<original["input"].as_array().unwrap().len());
    assert_eq!(compacted["input"].as_array().unwrap().last(),original["input"].as_array().unwrap().last());
    assert_eq!(compacted["input"][0],original["input"][0]);
    assert_eq!(compacted["tools"],original["tools"]);
    assert!(compacted["input"][3]["content"][0]["text"].as_str().unwrap().contains("turn-guard-checkpoint"));
    assert_eq!(compacted["input"][5]["call_id"],"call-9");
    assert!(execute(history(12),ctx,None).unwrap()["body"].is_null());
}

#[test]
fn old_saved_config_preserves_switch_and_accounts_with_new_defaults() {
    let settings: Settings = serde_json::from_value(json!({"enabled":true,"accountIds":["old"],
        "headerName":"session_id","maxAttempts":1})).unwrap();
    assert!(settings.enabled);
    assert_eq!(settings.account_ids, ["old"]);
    assert_eq!(settings.mode, "checkpoint");
    assert_eq!(settings.max_turns,85);
    assert_eq!(settings.keep_recent_turns,30);
    assert!(validate(&settings,&["old".into()]).is_ok());
}

#[test]
fn checkpoint_is_proactive_and_keeps_a_stable_anchor_and_paired_tail() {
    let settings = Settings::default();
    assert!(execute(history(85),context(&settings,false,"responses"),None).unwrap()["body"].is_null());
    let first = execute(history(86),context(&settings,false,"responses"),None).unwrap()["body"].clone();
    let later = execute(history(100),context(&settings,false,"responses"),None).unwrap()["body"].clone();
    assert_eq!(first["input"][3],later["input"][3]);
    assert_eq!(first["prompt_cache_key"],"client-session-ep1");
    assert_eq!(later["prompt_cache_key"],"client-session-ep1");
    assert_eq!(later["input"][0],history(100)["input"][0]);
    assert_eq!(later["input"][1],history(100)["input"][1]);
    assert_eq!(later["input"][2],history(100)["input"][2]);
    assert_eq!(later["tools"],history(100)["tools"]);
    assert_eq!(later["input"][5]["call_id"],"call-55");
    assert_eq!(later["input"][6]["call_id"],"call-55");
    let digest = later["input"][3]["content"][0]["text"].as_str().unwrap();
    assert!(digest.contains("steer 53") && digest.contains("exec: echo 54"));
    assert!(digest.contains("folded_turns=\"1..55\""));
    assert_eq!(later["input"].as_array().unwrap().last(),history(100)["input"].as_array().unwrap().last());
}

#[test]
fn handoff_uses_twelve_turn_tail_and_rotates_only_existing_cache_key() {
    let settings=Settings {mode:"handoff".into(),..Default::default()};
    let result=execute(history(86),context(&settings,false,"responses"),None).unwrap();
    assert_eq!(result["body"]["input"][5]["call_id"],"call-73");
    assert!(result["body"]["input"][3]["content"][0]["text"].as_str().unwrap().contains("turn-guard-session-handoff"));
    let mut body=history(86);
    body.as_object_mut().unwrap().remove("prompt_cache_key");
    assert!(execute(body,context(&settings,false,"responses"),None).unwrap()["body"].get("prompt_cache_key").is_none());
}

#[test]
fn token_strategy_preserves_latest_user_and_does_not_modify_other_protocols() {
    let mut body=history(40);
    for item in body["input"].as_array_mut().unwrap() {
        if item["type"]=="function_call_output" { item["output"]=Value::String("x".repeat(30_000)); }
    }
    let settings=Settings {max_digest_chars:2000,..Default::default()};
    let result=execute(body.clone(),context(&settings,true,"responses"),None).unwrap();
    assert!(result["body"]["input"].as_array().unwrap().len()<body["input"].as_array().unwrap().len());
    assert_eq!(result["body"]["input"].as_array().unwrap().last(),body["input"].as_array().unwrap().last());
    assert!(result["body"]["prompt_cache_key"].as_str().unwrap().contains("-eptokens-"));
    let chat=json!({"messages":[{"role":"user","content":"x".repeat(900_000)}]});
    assert!(execute(chat,context(&settings,true,"chat"),None).unwrap()["body"].is_null());
}

#[test]
fn chat_and_anthropic_use_original_protocol_specific_compaction() {
    for protocol in ["chat","anthropic"] {
        let mut messages=vec![json!({"role":"user","content":"initial"})];
        for i in 0..100 {
            messages.push(json!({"role":"assistant","content":format!("answer {i}")}));
            messages.push(json!({"role":"user","content":format!("steer {i}")}));
        }
        let original=json!({"model":"wire","messages":messages,"system":"top system"});
        let result=execute(original.clone(),context(&Settings::default(),false,protocol),None).unwrap()["body"].clone();
        assert!(result["messages"].as_array().unwrap().len()<messages.len());
        assert_eq!(result["system"],original["system"]);
        assert_eq!(result["messages"].as_array().unwrap().last(),messages.last());
    }
}

#[test]
fn paused_mode_unmatched_channels_and_compact_endpoint_preserve_request() {
    let settings=Settings {mode:"paused".into(),..Default::default()};
    assert!(execute(history(100),context(&settings,false,"responses"),None).unwrap()["body"].is_null());
    let mut ctx=context(&Settings::default(),false,"responses");
    ctx["path"]="/v1/responses/compact".into();
    assert!(execute(history(100),ctx.clone(),None).unwrap()["body"].is_null());
    ctx["path"]="/v1/responses".into();
    ctx["provider"]["id"]="another-provider".into();
    assert!(execute(history(100),ctx,None).unwrap()["body"].is_null());
}

#[test]
fn validation_rejects_invalid_strategy_scope_and_limits() {
    let mut settings=Settings {enabled:true,account_ids:vec!["a".into()],..Default::default()};
    assert!(validate(&settings,&["a".into()]).is_ok());
    settings.token_account_ids=vec!["b".into()];
    assert!(validate(&settings,&["a".into(),"b".into()]).is_err());
    settings.token_account_ids.clear();settings.max_turns=19;
    assert!(validate(&settings,&["a".into()]).is_err());
}
