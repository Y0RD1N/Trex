//! Per-chat capability and stdio MCP adapter. Loopback only, no files or Codex auth in the adapter.
use super::*;
use std::io::{BufRead, Read, Write};
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt};
const FLAG: &str = "--trex-images-mcp";
const FRAME: u64 = 65536;
const HELP:&str="Create and edit images using the user's Codex subscription. Only when the user asks for images. Call generate_image once per request with a unique requestId. Call image_status with waitSeconds:20 until the job is completed, failed or cancelled. Never submit again after a timeout. Only use returned paths after completion. Attach each result as a Markdown file link on its own line. Never use API keys as a fallback.";
fn tools(limit: u8) -> Value {
    let id = json!({"type":"string","description":"Job id from generate_image"});
    json!({"tools":[
        {"name":"generate_image","description":HELP,"inputSchema":{"type":"object","additionalProperties":false,"properties":{
            "prompt":{"type":"string","maxLength":6000,"minLength":1},"requestId":{"type":"string","maxLength":120,"minLength":1},
            "count":{"type":"integer","minimum":1,"maximum":limit},"transparent":{"type":"boolean"},
            "reference":{"type":"string","description":"Optional project PNG or JPEG path, or a previous result's image id for editing."}
        },"required":["prompt","requestId"]}},
        {"name":"image_status","description":"Wait for a job, inspect progress and get original image ids and local paths. Does not spend quota.","annotations":{"readOnlyHint":true},"inputSchema":{"type":"object","additionalProperties":false,"properties":{"id":id,"waitSeconds":{"type":"integer","minimum":0,"maximum":20}},"required":["id"]}},
        {"name":"cancel_image","description":"Cancel a pending image job when the user requests it.","inputSchema":{"type":"object","additionalProperties":false,"properties":{"id":id},"required":["id"]}}
    ]})
}
async fn call(app: &AppHandle, session: &str, p: &Value) -> Result<Value> {
    let args = &p["arguments"];
    match p["name"].as_str() {
        Some("generate_image") => {
            let request: Request = serde_json::from_value(args.clone())
                .map_err(|_| "Argumentos de imagen inválidos. Incluye prompt y requestId.")?;
            let id = submit(app, session, request, false)?;
            Ok(json!({"id":id,"next":"Use image_status with waitSeconds:20. Do not resubmit."}))
        }
        Some("image_status") => {
            let deadline = tokio::time::Instant::now()
                + Duration::from_secs(args["waitSeconds"].as_u64().unwrap_or(0).min(20));
            loop {
                {
                    let state = app.state::<Images>();
                    let inner = state.lock()?;
                    let job = inner
                        .chats
                        .get(session)
                        .and_then(|c| c.jobs.iter().find(|j| args["id"] == j.id))
                        .ok_or("Solicitud de imagen desconocida en este chat.")?;
                    if !job.pending() || tokio::time::Instant::now() >= deadline {
                        let photos:Vec<_>=job.photos.iter().map(|p|json!({"id":p.id,"path":p.path,"width":p.width,"height":p.height})).collect();
                        return Ok(
                            json!({"status":job.status,"count":job.count,"images":photos,"error":job.error}),
                        );
                    }
                }
                tokio::time::sleep(Duration::from_millis(300)).await;
            }
        }
        Some("cancel_image") => {
            images_decide(
                app.clone(),
                session.into(),
                args["id"].as_str().unwrap_or_default().into(),
                false,
            )?;
            Ok(json!({"cancelled":true}))
        }
        _ => Err("Herramienta de imagen desconocida.".into()),
    }
}
async fn dispatch(app: &AppHandle, token: &str, msg: &Value) -> Result<Value> {
    let session = {
        let state = app.state::<Images>();
        let inner = state.lock()?;
        inner
            .tokens
            .iter()
            .find(|(_, value)| value.as_str() == token)
            .map(|(k, _)| k.clone())
            .ok_or("Permiso de imágenes caducado.")?
    };
    let id = &msg["id"];
    let result = match msg["method"].as_str() {
        Some("initialize") => {
            json!({"protocolVersion":msg["params"]["protocolVersion"].as_str().unwrap_or("2025-06-18"),"serverInfo":{"name":"trex_images","version":env!("CARGO_PKG_VERSION")},"capabilities":{"tools":{}},"instructions":HELP})
        }
        Some("ping") => json!({}),
        Some("tools/list") => tools(scope_for(app, &session).map(|s| s.limit).unwrap_or(1)),
        Some("tools/call") => match call(app, &session, &msg["params"]).await {
            Ok(value) => {
                json!({"content":[{"type":"text","text":value.to_string()}],"structuredContent":value,"isError":false})
            }
            Err(error) => json!({"content":[{"type":"text","text":error}],"isError":true}),
        },
        _ => {
            return Ok(
                json!({"jsonrpc":"2.0","id":id,"error":{"code":-32601,"message":"Method not found"}}),
            )
        }
    };
    Ok(json!({"jsonrpc":"2.0","id":id,"result":result}))
}
async fn handle(app: AppHandle, stream: tokio::net::TcpStream) -> Result<()> {
    let mut stream = tokio::io::BufReader::new(stream);
    let mut data = Vec::new();
    (&mut stream)
        .take(FRAME + 256)
        .read_until(b'\n', &mut data)
        .await
        .map_err(|e| e.to_string())?;
    let (token, msg): (String, Value) =
        serde_json::from_slice(&data).map_err(|_| "Formato inválido.")?;
    let reply = dispatch(&app, &token, &msg).await?;
    stream
        .get_mut()
        .write_all(format!("{reply}\n").as_bytes())
        .await
        .map_err(|e| e.to_string())
}
#[tauri::command]
pub async fn images_mcp(app: AppHandle, session: String) -> Result<Value> {
    let state = app.state::<Images>();
    let port = state
        .port
        .get_or_try_init(|| async {
            let listener = tokio::net::TcpListener::bind(("127.0.0.1", 0)).await?;
            let port = listener.local_addr()?.port();
            let host = app.clone();
            tauri::async_runtime::spawn(async move {
                let slots = Arc::new(tokio::sync::Semaphore::new(32));
                while let Ok((stream, _)) = listener.accept().await {
                    let Ok(permit) = slots.clone().try_acquire_owned() else {
                        continue;
                    };
                    let host = host.clone();
                    tauri::async_runtime::spawn(async move {
                        let _slot = permit;
                        let _ = tokio::time::timeout(Duration::from_secs(26), handle(host, stream))
                            .await;
                    });
                }
            });
            Ok::<u16, std::io::Error>(port)
        })
        .await
        .map_err(|e| e.to_string())?;
    let token = state
        .lock()?
        .tokens
        .entry(session)
        .or_insert(random()?)
        .clone();
    Ok(
        json!({"command":std::env::current_exe().map_err(|e|e.to_string())?,"args":[FLAG,port.to_string()],"token":token}),
    )
}
use std::sync::Arc;
fn proxy(port: u16, token: &str) -> std::io::Result<()> {
    use std::net::{Ipv4Addr, TcpStream};
    let mut input = std::io::stdin().lock();
    let mut output = std::io::stdout().lock();
    loop {
        let mut data = Vec::new();
        if (&mut input).take(FRAME).read_until(b'\n', &mut data)? == 0
            || data.len() >= FRAME as usize
        {
            return Ok(());
        }
        let msg: Value = serde_json::from_slice(&data)?;
        if msg.get("id").is_none() {
            continue;
        }
        let mut socket = TcpStream::connect((Ipv4Addr::LOCALHOST, port))?;
        socket.set_read_timeout(Some(Duration::from_secs(30)))?;
        writeln!(socket, "{}", json!([token, msg]))?;
        let mut line = String::new();
        std::io::BufReader::new(socket)
            .take(FRAME)
            .read_line(&mut line)?;
        if line.is_empty() {
            return Ok(());
        }
        output.write_all(line.as_bytes())?;
        output.flush()?;
    }
}
pub fn run_if_requested() -> bool {
    let mut args = std::env::args().skip(1);
    if args.next().as_deref() != Some(FLAG) {
        return false;
    }
    if let (Some(port), Some(token), None) = (
        args.next().and_then(|p| p.parse::<u16>().ok()),
        std::env::var("TREX_IMAGES_TOKEN")
            .ok()
            .filter(|s| s.len() == 48 && s.bytes().all(|b| b.is_ascii_hexdigit())),
        args.next(),
    ) {
        let _ = proxy(port, &token);
    }
    true
}
