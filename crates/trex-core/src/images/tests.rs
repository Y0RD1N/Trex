use super::*;
use base64::{engine::general_purpose::STANDARD, Engine};
use std::{fs, process::Stdio};
const ICON: &[u8] = include_bytes!("../../../../src-tauri/icons/32x32.png");
/// Carpeta propia de cada prueba, que la borra al acabar.
fn scratch() -> PathBuf {
    std::env::temp_dir().join(format!("trex-images-{}", random().unwrap()))
}
fn profile() -> Profile {
    Profile {
        id: "fake".into(),
        program: "".into(),
        config_dir: env!("CARGO_MANIFEST_DIR").into(),
    }
}
async fn fake(mode: &str) -> codex::Client {
    // An in-memory JSON-RPC peer. No Codex process, network or account is involved.
    let mut command = tokio::process::Command::new("node");
    command.kill_on_drop(true).stdin(Stdio::piped()).stdout(Stdio::piped()).args(["-e",r#"
const [mode,result]=process.argv.slice(1), send=m=>console.log(JSON.stringify(m));
require('readline').createInterface({input:process.stdin}).on('line',s=>{
 const {id,method,params}=JSON.parse(s), reply=result=>send({id,result});
 if(method==='initialized') return;
 if(method==='initialize'||method==='thread/unsubscribe'||method==='turn/interrupt')return reply({});
 if(method==='account/read')return reply({account:{type:mode==='api'?'apiKey':'chatgpt',planType:mode==='free'?'free':'plus'}});
 if(method==='modelProvider/capabilities/read')return reply({imageGeneration:mode!=='unavailable'});
 if(method==='account/rateLimits/read')return reply({ordinaryUsageAllowed:mode!=='blocked',rateLimits:{spendControlReached:mode==='cap',primary:{usedPercent:mode==='limit'?100:0}}});
 if(method==='thread/start'){
  if(!params.ephemeral||params.sandbox!=='read-only'||params.approvalPolicy!=='never'||params.modelProvider!=='openai')process.exit(1);
  return reply({thread:{id:'t',ephemeral:mode!=='disk'},sandbox:{type:'readOnly',networkAccess:mode==='network'},modelProvider:'openai',approvalPolicy:'never'});
 }
 if(method!=='turn/start'||params.threadId!=='t')process.exit(2);
 if(mode==='edit'&&params.input[0].type!=='image')process.exit(3);
 if(mode!=='early')reply({turn:{id:'a'}});
 if(mode==='hang')return;
 const item={id:'i',type:'imageGeneration',status:'completed',result};
 if(mode==='two')send({method:'item/started',params:{threadId:'t',turnId:'a',item:{...item,id:'other'}}});
 send({method:'item/completed',params:{threadId:'other',turnId:'a',item}});
 if(mode==='fail'){item.status='failed';item.failure={type:'usageLimitExceeded'}}
 if(mode==='missing'){delete item.result;item.fileId='file-only'}
 if(mode!=='none')send({method:'item/completed',params:{threadId:'t',turnId:'a',item}});
 send({method:'turn/completed',params:{threadId:'t',turn:{id:'a',status:'completed'}}});
 if(mode==='early')reply({turn:{id:'a'}});
});
"#,mode,&STANDARD.encode(ICON)]);
    #[cfg(windows)]
    command.creation_flags(0x08000000);
    codex::Client::connect(
        command,
        &profile(),
        PathBuf::from(env!("CARGO_MANIFEST_DIR")),
        "0.0.0",
    )
    .await
    .unwrap()
}
#[tokio::test]
async fn image_and_edit_are_distinct_ephemeral_turns() {
    let mut server = fake("ok").await;
    for _ in 0..2 {
        assert_eq!(server.generate("sample", None, false).await.unwrap(), ICON)
    }
    assert_eq!(
        fake("edit")
            .await
            .generate("edit", Some("data:image/png;base64,test"), true)
            .await
            .unwrap(),
        ICON
    );
}
#[tokio::test]
async fn handle_completion_before_turn_acknowledgment() {
    let mut server = fake("early").await;
    assert_eq!(server.generate("sample", None, false).await.unwrap(), ICON);
}
#[tokio::test]
async fn fails_closed_without_retry() {
    for (mode, expected) in [
        ("api", "API"),
        ("free", "Free"),
        ("blocked", "Cuota"),
        ("cap", "Cuota"),
        ("network", "permisos"),
        ("disk", "permisos"),
        ("two", "más de una imagen"),
        ("limit", "Cuota"),
        ("unavailable", "proveedor"),
        ("fail", "Límite"),
        ("missing", "archivo local"),
        ("none", "sin generar"),
    ] {
        let error = fake(mode)
            .await
            .generate("sample", None, false)
            .await
            .unwrap_err();
        assert!(error.contains(expected), "{mode}: {error}");
    }
}
#[tokio::test]
async fn interrupt_an_active_turn() {
    let mut server = fake("hang").await;
    assert!(tokio::time::timeout(
        Duration::from_millis(500),
        server.generate("x", None, false)
    )
    .await
    .is_err());
    assert!(server.active.is_some());
    server.interrupt().await;
    assert!(server.active.is_none());
}
#[test]
fn library_preserves_source_and_rejects_path_escapes() {
    let dir = scratch();
    let id = library::key("test");
    let photo = library::store(&dir, &id, "example", true, None, ICON).unwrap();
    assert_eq!(photo.width, 32);
    assert!(photo.preview.exists());
    assert_eq!(fs::read(&photo.path).unwrap(), ICON);
    assert_eq!(
        library::store(&dir, &id, "duplicate", true, None, ICON)
            .unwrap()
            .prompt,
        "example"
    );
    assert_eq!(library::list(&dir).unwrap().len(), 1);
    assert!(library::reference(&id, &dir, &dir, false).is_ok());
    assert!(library::reference("../../icons/32x32.png", &dir, &dir, false).is_err());
    assert!(library::store(&dir, &library::key("bad"), "bad", false, None, b"not png").is_err());
    fs::remove_dir_all(dir).unwrap();
}
#[test]
fn mcp_cannot_choose_account_or_approve_itself() {
    for extra in [
        "approve",
        "fullAccess",
        "access",
        "confirm",
        "command",
        "configDir",
        "profile",
        "output",
        "session",
    ] {
        assert!(serde_json::from_value::<Request>(
            json!({"prompt":"x","requestId":"a",extra:true})
        )
        .is_err());
    }
}

fn test_chat() -> Chat {
    Chat {
        scope: Scope {
            cwd: PathBuf::from(env!("CARGO_MANIFEST_DIR")),
            provider: "trex".into(),
            profile: profile(),
            limit: 2,
            confirm: "session".into(),
            native_home: String::new(),
        },
        access: Access::Confirm,
        jobs: VecDeque::new(),
        retired: HashSet::new(),
    }
}
fn request(id: &str) -> Request {
    serde_json::from_value(json!({"requestId":id, "prompt":"A local test"})).unwrap()
}
#[test]
fn confirmation_is_per_chat_and_a_repeated_request_never_spends_quota() {
    let mut chat = test_chat();
    let (first, queued) = prepare(&mut chat, request("1"), false).unwrap();
    assert!(!queued);
    assert_eq!(chat.jobs[0].status, "approval");
    chat.remember_approval();
    chat.set_full_access(false);
    assert_eq!(
        prepare(&mut chat, request("1"), false).unwrap(),
        (first, false)
    );
    assert_eq!(chat.jobs.len(), 1);
    assert!(prepare(&mut chat, request("2"), false).unwrap().1);
    let mut other = test_chat();
    assert!(!prepare(&mut other, request("2"), false).unwrap().1);
    assert!(prepare(&mut other, request("direct"), true).unwrap().1);
    assert!(other.access == Access::Confirm);
}
#[test]
fn the_chat_can_match_a_job_with_the_call_that_asked_for_it() {
    let mut chat = test_chat();
    prepare(&mut chat, request("cover-1"), false).unwrap();
    let job = serde_json::to_value(&chat.jobs[0]).unwrap();
    assert_eq!(job["requestId"], "cover-1");
    assert!(job.get("inline").is_none() && job.get("cancel").is_none());
}
#[test]
fn full_access_is_live_scoped_and_does_not_replay_or_cancel_jobs() {
    for policy in ["always", "session"] {
        let mut chat = test_chat();
        chat.scope.confirm = policy.into();
        let (waiting, queued) = prepare(&mut chat, request("pending"), false).unwrap();
        assert!(!queued);
        chat.set_full_access(true);
        assert_eq!(
            prepare(&mut chat, request("pending"), false).unwrap(),
            (waiting, false)
        );
        assert_eq!(chat.jobs[0].status, "approval");
        let (id, queued) = prepare(&mut chat, request("active"), false).unwrap();
        assert!(queued);
        chat.jobs[1].status = "running";
        assert!(
            !prepare(&mut test_chat(), request("other"), false)
                .unwrap()
                .1
        );
        let mut too_many = request("limit");
        too_many.count = 3;
        assert!(prepare(&mut chat, too_many, false).is_err());
        chat.remember_approval();
        chat.set_full_access(false);
        assert_eq!(chat.jobs[1].status, "running");
        assert_eq!(
            prepare(&mut chat, request("active"), false).unwrap(),
            (id, false)
        );
        assert!(!prepare(&mut chat, request("restricted"), false).unwrap().1);
        chat.remember_approval();
        assert_eq!(
            prepare(&mut chat, request("next"), false).unwrap().1,
            policy == "session"
        );
    }
}
#[test]
fn do_not_reissue_requests_after_trimming_history() {
    let mut chat = test_chat();
    for i in 0..33 {
        prepare(&mut chat, request(&i.to_string()), true).unwrap();
        chat.jobs.back_mut().unwrap().stop();
    }
    assert_eq!(chat.jobs.len(), 32);
    assert!(prepare(&mut chat, request("0"), true).is_err());
}
#[test]
fn per_request_limits_cancellation_and_revocation() {
    let mut chat = test_chat();
    let mut too_many = request("too_many");
    too_many.count = 3;
    assert!(prepare(&mut chat, too_many, false).is_err());
    let mut inline = request("inline");
    inline.reference = Some("data:image/png;base64,bytes".into());
    assert!(prepare(&mut chat, inline, false).is_err());
    prepare(&mut chat, request("cancel"), false).unwrap();
    chat.jobs[0].stop();
    assert_eq!(chat.jobs[0].status, "cancelled");
    for n in 1..=4 {
        prepare(&mut chat, request(&n.to_string()), false).unwrap();
    }
    assert!(prepare(&mut chat, request("overflow"), false).is_err());
    let revoked = chat.jobs[1].cancel.subscribe();
    drop(chat);
    assert!(*revoked.borrow());
}
#[test]
fn native_local_files_are_scoped_to_generated_images() {
    let root = scratch();
    let dir = root.join("generated_images");
    fs::create_dir_all(&dir).unwrap();
    let file = dir.join("sample.png");
    fs::write(&file, ICON).unwrap();
    let event = json!({"status":"completed","fileId":"only-reference","savedPath":file});
    assert_eq!(library::extract(&event, &profile(), &root).unwrap(), ICON);
    assert!(library::extract(&event, &profile(), &dir).is_err());
    fs::remove_dir_all(root).unwrap();
}
