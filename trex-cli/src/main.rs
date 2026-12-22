use anyhow::{bail, Context, Result};
use clap::{Args, Parser, Subcommand};
use serde_json::{json, Value};
use std::{
    io::{IsTerminal, Read},
    path::PathBuf,
};
use trex_agent::{profile, provider, server};

#[derive(Parser)]
#[command(
    version,
    about = "Native API coding agent; credentials are stored by the operating system"
)]
struct Cli {
    #[arg(long, global = true)]
    profile: Option<String>,
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum BridgeAction {
    /// Blender found, add-on state and running bridge sessions.
    Status,
    /// Install the add-on into Blender and enable it (keeps the user's other preferences).
    Install,
    /// Disable and remove the add-on.
    Uninstall,
    /// Open Blender with the bridge (the user watches it); no change to their preferences.
    Open {
        #[arg(long)]
        file: Option<PathBuf>,
    },
}

#[derive(Subcommand)]
enum HyperframesAction {
    /// Installed version, what blocks work, and the state of the agent skills.
    Status,
    /// Install or update the HyperFrames skills in the user's agent folders (explicit action).
    SkillsUpdate,
}

#[derive(Subcommand)]
enum Command {
    Profiles {
        #[command(subcommand)]
        command: Profiles,
    },
    Models {
        #[command(subcommand)]
        command: Models,
    },
    Sessions {
        #[command(subcommand)]
        command: Sessions,
    },
    /// Run one task; failures have nonzero exit codes. JSON emits protocol events.
    Exec {
        prompt: Option<String>,
        #[arg(long, conflicts_with = "prompt")]
        file: Option<PathBuf>,
        #[command(flatten)]
        launch: Launch,
    },
    Config {
        #[command(subcommand)]
        command: Config,
    },
    Mcp {
        #[command(subcommand)]
        command: Mcp,
    },
    /// Inspect configuration and installed capabilities; --connect only fetches metadata.
    Doctor {
        #[arg(long)]
        connect: bool,
        #[arg(long)]
        json: bool,
    },
    Metrics {
        #[arg(long)]
        json: bool,
    },
    Artifacts {
        #[command(subcommand)]
        command: Artifacts,
    },
    /// Inspect or restore native file checkpoints after reviewing their differences.
    Changes {
        #[command(subcommand)]
        command: Changes,
    },
    /// Run an explicit benchmark suite against the selected provider (may incur API charges).
    Eval {
        #[arg(long)]
        suite: PathBuf,
        #[arg(long,default_value="plan",value_parser=["plan","full"])]
        mode: String,
        #[arg(long)]
        output: Option<PathBuf>,
    },
    AppServer,
    DesktopMcp {
        #[arg(long)]
        mode: String,
        /// Observe screen changes during input on Windows.
        #[arg(long)]
        fast: bool,
        /// Enable GPU capture, local control detection and loopback visual queries.
        #[arg(long, requires = "fast")]
        assist: bool,
        /// Private screen-sharing bridge for a Gemini Live call.
        #[arg(long, requires = "assist", hide = true)]
        live: bool,
        /// Accent colour (#rrggbb) of the on-screen aura shown while Trex controls the computer.
        #[arg(long)]
        accent: Option<String>,
    },
    /// Application control (Blender today) as an MCP server for one session.
    AppsMcp {
        #[arg(long, value_parser = ["plan", "full"])]
        mode: String,
        /// The project folder: where `blender_open` may open files from and HyperFrames runs.
        #[arg(long)]
        cwd: PathBuf,
        /// Comma-separated applications this session gets: blender, hyperframes, github.
        #[arg(long, default_value = "blender")]
        apps: String,
    },
    /// Manage Trex's Blender bridge: status, installing it into Blender's add-ons, removing it,
    /// and opening Blender with it. Prints JSON.
    BlenderBridge {
        #[command(subcommand)]
        action: BridgeAction,
    },
    /// HyperFrames status for Settings, and installing its skills. Prints JSON.
    Hyperframes {
        #[command(subcommand)]
        action: HyperframesAction,
        /// The project folder (where a project-local install is looked for).
        #[arg(long)]
        cwd: PathBuf,
    },
    /// Inspect desktop availability without capturing the screen or sending input.
    DesktopDoctor {
        #[arg(long)]
        json: bool,
    },
    /// Accessibility control with Trex's built-in engine, as an MCP server.
    A11yMcp {
        #[arg(long, value_parser = ["plan", "full"])]
        mode: String,
        /// Kept so saved configurations still start: every value uses the built-in engine.
        #[arg(long, hide = true, default_value = "trex", value_parser = ["auto", "trex", "agent-desktop"])]
        engine: String,
        /// Allow real keyboard shortcuts (a11y_press); off unless enabled in Trex settings.
        #[arg(long)]
        keyboard: bool,
        /// Allow a11y_screenshot for individual windows on Windows.
        #[arg(long)]
        window_capture: bool,
        #[arg(long)]
        fast: bool,
        /// Live window-sharing settings for this chat, set by the Trex app.
        #[arg(long)]
        window_scope: Option<std::path::PathBuf>,
        /// Accent colour (#rrggbb) of the tape drawn around the window Trex controls.
        #[arg(long)]
        accent: Option<String>,
    },
    /// Whether the built-in accessibility engine is available, without opening applications.
    A11yDoctor {
        #[arg(long)]
        json: bool,
    },
    /// List shareable desktop windows for the app's window picker.
    A11yWindows,
    Chat {
        #[command(flatten)]
        launch: Launch,
    },
}

#[derive(Args)]
struct Launch {
    #[arg(long, default_value = "ask")]
    mode: String,
    #[arg(long)]
    cwd: Option<PathBuf>,
    #[arg(long)]
    conversation: Option<String>,
    #[arg(long)]
    model: Option<String>,
    #[arg(long)]
    effort: Option<String>,
    #[arg(long)]
    desktop: bool,
    #[arg(long)]
    json: bool,
    #[arg(long)]
    show_thinking: bool,
    #[arg(long)]
    settings: Option<PathBuf>,
    #[arg(long)]
    instructions: Option<PathBuf>,
    #[arg(long)]
    attach: Vec<PathBuf>,
}
impl Launch {
    fn options(self, profile: &profile::Profile) -> Result<(trex_agent::console::Options, String)> {
        let cwd = self
            .cwd
            .unwrap_or(std::env::current_dir()?)
            .canonicalize()?;
        let settings = self
            .settings
            .map(|p| read_text(&p, 64 * 1024).and_then(|s| Ok(serde_json::from_str::<Value>(&s)?)))
            .transpose()?;
        let resolved = trex_agent::settings::overlay(
            trex_agent::settings::Settings::load(Some(&profile.name))?,
            settings.as_ref(),
        )?;
        let (attachments, images) =
            trex_agent::console::attachments(&self.attach, &cwd, &resolved.privacy)?;
        let options = trex_agent::console::Options {
            cwd,
            mode: self.mode,
            conversation: self.conversation,
            model: self.model,
            effort: self.effort,
            desktop: self.desktop,
            json: self.json,
            thinking: self.show_thinking,
            settings,
            images,
            instructions: self
                .instructions
                .map(|p| read_text(&p, 32 * 1024))
                .transpose()?,
            attachments_text: String::new(),
        };
        Ok((options, attachments))
    }
}
#[derive(Subcommand)]
enum Config {
    Show,
    Set {
        #[arg(long, required = true)]
        stdin_json: bool,
    },
}
#[derive(Subcommand)]
enum Mcp {
    List,
    Add {
        #[arg(long, required = true)]
        stdin_json: bool,
    },
    Remove {
        name: String,
    },
}
#[derive(Subcommand)]
enum Artifacts {
    Gc {
        #[arg(long)]
        apply: bool,
    },
}
#[derive(Subcommand)]
enum Changes {
    List {
        #[arg(long)]
        cwd: Option<PathBuf>,
    },
    Diff {
        id: String,
        #[arg(long)]
        cwd: Option<PathBuf>,
    },
    Restore {
        id: String,
        #[arg(long)]
        cwd: Option<PathBuf>,
    },
}

#[derive(Subcommand)]
enum Profiles {
    List {
        #[arg(long)]
        json: bool,
    },
    Save {
        #[arg(long, required = true)]
        stdin_json: bool,
    },
    Remove {
        name: String,
    },
}

#[derive(Subcommand)]
enum Models {
    List {
        #[arg(long)]
        json: bool,
        #[arg(long, requires = "json")]
        stdin_json: bool,
    },
}

#[derive(Subcommand)]
enum Sessions {
    List {
        #[arg(long)]
        json: bool,
    },
    Export {
        id: String,
        #[arg(long,default_value="json",value_parser=["json","markdown"])]
        format: String,
        #[arg(long)]
        output: Option<PathBuf>,
    },
    /// Prompt-cache hits per request (hit rate and prefix continuity); works while the conversation is open.
    Cache {
        id: String,
        #[arg(long)]
        json: bool,
    },
    Fork {
        id: String,
    },
    /// Move a closed conversation to recoverable private trash.
    Remove {
        id: String,
    },
    Restore {
        id: String,
    },
}

fn print_json(value: &impl serde::Serialize) -> Result<()> {
    println!("{}", serde_json::to_string(value)?);
    Ok(())
}

/// Plain-text view of `server::cache_report`. A dash means the provider did
/// not report that counter (never a measured zero).
fn cache_table(report: &serde_json::Value) -> String {
    let pct = |v: &serde_json::Value| v.as_f64().map_or("-".to_string(), |r| format!("{:.1}%", r * 100.0));
    let num = |v: &serde_json::Value| v.as_u64().map_or("-".to_string(), |n| n.to_string());
    let mut out = format!(
        "{:<5} {:<5} {:<5} {:>9} {:>9} {:>9} {:>9} {:>7} {:>10}  {}\n",
        "turn", "step", "start", "prompt", "hit", "miss", "write", "hit%", "continuity", "model"
    );
    let (mut turn, mut last) = (0, "");
    for row in report["requests"].as_array().into_iter().flatten() {
        let id = row["turn"].as_str().unwrap_or("");
        if id != last {
            turn += 1;
            last = id;
        }
        out.push_str(&format!(
            "{:<5} {:<5} {:<5} {:>9} {:>9} {:>9} {:>9} {:>7} {:>10}  {}\n",
            turn,
            num(&row["step"]),
            if row["boundary"] == true { "yes" } else { "" },
            num(&row["promptTokens"]),
            num(&row["hitTokens"]),
            num(&row["missTokens"]),
            num(&row["writeTokens"]),
            pct(&row["hitRate"]),
            pct(&row["continuity"]),
            row["model"].as_str().unwrap_or("")
        ));
    }
    out.push('\n');
    for (label, key) in [("all requests", "all"), ("first of each user turn", "turnBoundary"), ("inside tool loops", "insideTurn")] {
        let s = &report["summary"][key];
        out.push_str(&format!(
            "{label:<24} {} requests ({} with cache counters) · hit rate {} · mean continuity {}\n",
            num(&s["requests"]),
            num(&s["measuredRequests"]),
            pct(&s["hitRate"]),
            pct(&s["meanContinuity"])
        ));
    }
    out.push_str("continuity = share of the previous request's prompt that this request read from cache.\n");
    out
}

/// Windows gives the main thread 1 MB. In a debug build clap's derive keeps every subcommand's builder in a
/// single frame (`augment_subcommands`), and with this many subcommands that frame alone overflowed it: every
/// invocation, even `--version`, died with "main has overflowed its stack" (seen on the Windows CI). The whole
/// program runs on a thread with room to spare; the size is address space reserved, not memory used.
const STACK_BYTES: usize = 16 * 1024 * 1024;

fn main() {
    // Before any thread or the runtime exists: the browser token leaves this
    // process's environment, so no child process can inherit it.
    trex_agent::chrome::take_from_env();
    match std::thread::Builder::new().name("trex-agent".into()).stack_size(STACK_BYTES).spawn(run_program) {
        Ok(worker) => {
            if worker.join().is_err() {
                // The panic message was already printed by the panic hook; keep the usual exit code for it.
                std::process::exit(101);
            }
        }
        Err(error) => {
            eprintln!("trex-agent: cannot start the main thread: {error}");
            std::process::exit(1);
        }
    }
}

fn run_program() {
    let runtime = match tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
    {
        Ok(runtime) => runtime,
        Err(error) => {
            eprintln!("trex-agent: cannot initialize runtime: {error}");
            std::process::exit(1);
        }
    };
    let result = runtime.block_on(run());
    // Tokio stdin uses a blocking OS read, which cannot be cancelled while a
    // pipe remains open. Do not let that read hold process shutdown forever.
    runtime.shutdown_timeout(std::time::Duration::from_millis(250));
    if let Err(error) = result {
        let exit_code = error
            .downcast_ref::<trex_agent::console::RunError>()
            .map(|e| e.code)
            .unwrap_or(1);
        if let Some(code) = error.downcast_ref::<provider::CatalogError>() {
            // The strict management protocol never exposes raw upstream,
            // input, URL, credential-store, or transport error text.
            let _ = print_json(&json!({"error":{"code":code}}));
        } else {
            eprintln!("trex-agent: {error:#}");
        }
        std::process::exit(exit_code);
    }
}

async fn run() -> Result<()> {
    let cli = Cli::parse();
    match cli.command {
        Command::Profiles { command } => match command {
            Profiles::List { json: as_json } => {
                let profiles = profile::list()?;
                if as_json {
                    print_json(&profiles)?;
                } else {
                    for p in profiles {
                        println!(
                            "{}\t{}\t{}\t{}",
                            p["name"].as_str().unwrap_or(""),
                            p["provider"].as_str().unwrap_or(""),
                            p["model"].as_str().unwrap_or(""),
                            if p["hasApiKey"] == true {
                                "key stored"
                            } else {
                                "no key"
                            }
                        );
                    }
                }
            }
            Profiles::Save { .. } => {
                let mut bytes = Vec::new();
                std::io::stdin()
                    .take(1024 * 1024 + 1)
                    .read_to_end(&mut bytes)?;
                if bytes.len() > 1024 * 1024 {
                    bail!("profile input exceeds 1 MiB");
                }
                let input: Value =
                    serde_json::from_slice(&bytes).context("expected one JSON profile on stdin")?;
                print_json(&profile::save(input)?)?;
            }
            Profiles::Remove { name } => profile::remove(&name)?,
        },
        Command::Models {
            command:
                Models::List {
                    json: as_json,
                    stdin_json,
                },
        } => {
            if stdin_json {
                if cli.profile.is_some() {
                    return Err(provider::CatalogError::InvalidRequest.into());
                }
                let mut bytes = Vec::new();
                std::io::stdin()
                    .take(1024 * 1024 + 1)
                    .read_to_end(&mut bytes)
                    .map_err(|_| provider::CatalogError::InvalidRequest)?;
                if bytes.len() > 1024 * 1024 {
                    return Err(provider::CatalogError::InvalidRequest.into());
                }
                let input: Value = serde_json::from_slice(&bytes)
                    .map_err(|_| provider::CatalogError::InvalidRequest)?;
                let models = provider::discover_models(input).await?;
                print_json(&json!({"models":models,"source":"remote"}))?;
                return Ok(());
            }
            let profile = selected(cli.profile)?;
            let models = provider::models(&profile).await?;
            if as_json {
                print_json(&json!({"models":models}))?;
            } else {
                for model in models {
                    println!(
                        "{}\t{}",
                        model["id"].as_str().unwrap_or(""),
                        model["name"].as_str().unwrap_or("")
                    );
                }
            }
        }
        Command::Sessions {
            command: Sessions::List { json: as_json },
        } => {
            let sessions = server::list_sessions(cli.profile.as_deref())?;
            if as_json {
                print_json(&sessions)?;
            } else {
                for session in sessions {
                    println!(
                        "{}\t{}\t{}",
                        session["id"].as_str().unwrap_or(""),
                        session["title"].as_str().unwrap_or(""),
                        session["cwd"].as_str().unwrap_or("")
                    );
                }
            }
        }
        Command::Sessions {
            command: Sessions::Export { id, format, output },
        } => {
            let text = server::export_session(&id, format == "markdown")?;
            if let Some(path) = output {
                use std::io::Write;
                let mut options = std::fs::OpenOptions::new();
                options.write(true).create_new(true);
                #[cfg(unix)]
                {
                    use std::os::unix::fs::OpenOptionsExt;
                    options.mode(0o600);
                }
                let mut file = options.open(path)?;
                file.write_all(text.as_bytes())?;
                file.sync_all()?;
            } else {
                println!("{text}");
            }
        }
        Command::Sessions {
            command: Sessions::Cache { id, json: as_json },
        } => {
            let report = server::cache_report(&id)?;
            if as_json {
                print_json(&report)?;
            } else {
                print!("{}", cache_table(&report));
            }
        }
        Command::Sessions {
            command: Sessions::Fork { id },
        } => print_json(&server::fork_session(&id)?)?,
        Command::Sessions {
            command: Sessions::Remove { id },
        } => print_json(&server::remove_session(&id)?)?,
        Command::Sessions {
            command: Sessions::Restore { id },
        } => print_json(&server::restore_session(&id)?)?,
        Command::Config {
            command: Config::Show,
        } => print_json(&match cli.profile {
            Some(p) => serde_json::to_value(trex_agent::settings::Settings::load(Some(&p))?)?,
            None => trex_agent::settings::show()?,
        })?,
        Command::Config {
            command: Config::Set { .. },
        } => {
            let value = read_json()?;
            print_json(&trex_agent::settings::save(value)?)?;
        }
        Command::Mcp { command } => {
            let mut document = trex_agent::settings::show()?;
            match command {
                Mcp::List => print_json(&document["defaults"]["mcpServers"])?,
                Mcp::Add { .. } => {
                    let server: trex_agent::settings::McpServer =
                        serde_json::from_value(read_json()?)?;
                    let servers = document["defaults"]["mcpServers"]
                        .as_array_mut()
                        .context("invalid MCP configuration")?;
                    servers.retain(|s| s["name"].as_str() != Some(&server.name));
                    servers.push(serde_json::to_value(server)?);
                    trex_agent::settings::save(document)?;
                    print_json(&json!({"saved":true}))?;
                }
                Mcp::Remove { name } => {
                    document["defaults"]["mcpServers"]
                        .as_array_mut()
                        .context("invalid MCP configuration")?
                        .retain(|s| s["name"].as_str() != Some(&name));
                    trex_agent::settings::save(document)?;
                    print_json(&json!({"removed":true}))?;
                }
            }
        }
        Command::Metrics { json: _ } => print_json(&trex_agent::diagnostics::report()?)?,
        Command::Artifacts {
            command: Artifacts::Gc { apply },
        } => print_json(&server::artifact_gc(apply)?)?,
        Command::Changes { command } => {
            let settings = trex_agent::settings::Settings::load(cli.profile.as_deref())?;
            let result = match command {
                Changes::List { cwd } => {
                    trex_agent::changes::list(&cwd.unwrap_or(std::env::current_dir()?))?
                }
                Changes::Diff { id, cwd } => {
                    trex_agent::changes::diff(&cwd.unwrap_or(std::env::current_dir()?), &id)?
                }
                Changes::Restore { id, cwd } => trex_agent::changes::undo(
                    &cwd.unwrap_or(std::env::current_dir()?),
                    &id,
                    &settings.privacy,
                )?,
            };
            print_json(&result)?;
        }
        Command::Eval {
            suite,
            mode,
            output,
        } => {
            let result = trex_agent::evaluation::run(
                selected(cli.profile)?,
                &read_text(&suite, 4 * 1024 * 1024)?,
                &mode,
            )
            .await?;
            if let Some(path) = output {
                use std::io::Write;
                let mut options = std::fs::OpenOptions::new();
                options.write(true).create_new(true);
                #[cfg(unix)]
                {
                    use std::os::unix::fs::OpenOptionsExt;
                    options.mode(0o600);
                }
                let mut file = options.open(path)?;
                file.write_all(&serde_json::to_vec_pretty(&result)?)?;
                file.sync_all()?;
            }
            print_json(&result)?;
            if result["passed"] != true {
                bail!("one or more evaluation cases failed");
            }
        }
        Command::Doctor { connect, json: _ } => {
            let settings = trex_agent::settings::Settings::load(cli.profile.as_deref())?;
            let mut result = json!({"version":env!("CARGO_PKG_VERSION"),"configurationValid":true,"desktop":trex_agent::desktop::doctor().await?,"mcpServers":settings.mcp_servers.iter().map(|s|json!({"name":s.name,"enabled":s.enabled,"executableExists":s.command.is_file()})).collect::<Vec<_>>(),"completionCalls":0});
            if let Some(name) = cli.profile {
                let p = profile::load(&name)?;
                result["profile"] = json!({"name":p.name,"provider":p.provider,"hasApiKey":profile::api_key(&p)?.is_some()});
                if connect {
                    match provider::models(&p).await {
                        Ok(models) => result["models"] = json!(models),
                        Err(e) => {
                            result["connectionError"] = json!(e.to_string());
                            print_json(&result)?;
                            return Err(e);
                        }
                    }
                }
            }
            print_json(&result)?;
        }
        Command::AppServer => server::run(selected(cli.profile)?).await?,
        Command::BlenderBridge { action } => {
            let dir = trex_agent::blender_live::bridge_dir().context("no per-user state directory")?;
            let cancel = tokio_util::sync::CancellationToken::new();
            print_json(&match action {
                BridgeAction::Status => trex_agent::blender_bridge::status(&dir, &cancel).await?,
                BridgeAction::Install => trex_agent::blender_bridge::change("install", &dir, &cancel).await?,
                BridgeAction::Uninstall => trex_agent::blender_bridge::change("uninstall", &dir, &cancel).await?,
                BridgeAction::Open { file } => trex_agent::blender_bridge::open(&dir, file, &cancel).await?,
            })?
        }
        Command::Hyperframes { action, cwd } => {
            anyhow::ensure!(cwd.is_absolute() && cwd.is_dir(), "--cwd must be an existing absolute directory");
            let root = cwd.canonicalize()?;
            let cancel = tokio_util::sync::CancellationToken::new();
            print_json(&match action {
                HyperframesAction::Status => trex_agent::hyperframes::admin_status(&root, &cancel).await?,
                HyperframesAction::SkillsUpdate => trex_agent::hyperframes::admin_skills_update(&root, &cancel).await?,
            })?
        }
        Command::DesktopMcp { mode, accent, fast, assist, live } => {
            if let Some(hex) = accent.as_deref() {
                trex_agent::aura::set_accent(hex);
            }
            trex_agent::desktop_mcp::serve(&mode, fast, assist, live).await?
        }
        Command::AppsMcp { mode, cwd, apps } => trex_agent::apps_mcp::serve(&mode, cwd, &trex_agent::apps_mcp::App::parse_list(&apps)?).await?,
        Command::DesktopDoctor { json: _ } => print_json(&trex_agent::desktop::doctor().await?)?,
        Command::A11yMcp { mode, engine: _, keyboard, window_capture, window_scope, fast, accent } => {
            if let Some(hex) = accent.as_deref() {
                trex_agent::aura::set_accent(hex);
            }
            tokio::task::spawn_blocking(move || trex_agent::a11y_mcp::serve_configured(&mode, keyboard, window_capture, fast, window_scope)).await??
        }
        Command::A11yDoctor { json: _ } => print_json(&tokio::task::spawn_blocking(trex_agent::a11y_mcp::doctor).await?)?,
        Command::A11yWindows => print_json(&tokio::task::spawn_blocking(trex_agent::a11y::window_inventory).await??)?,
        Command::Chat { launch } => {
            let profile = selected(cli.profile)?;
            let (mut options, attachments) = launch.options(&profile)?;
            options.attachments_text = attachments;
            trex_agent::console::run(profile, options, None).await?;
        }
        Command::Exec {
            prompt,
            file,
            launch,
        } => {
            let profile = selected(cli.profile)?;
            let (options, attachments) = launch.options(&profile)?;
            let mut prompt = if let Some(path) = file {
                read_text(&path, 8 * 1024 * 1024)?
            } else if let Some(prompt) = prompt {
                prompt
            } else {
                if std::io::stdin().is_terminal() {
                    bail!("supply a prompt, --file, or piped stdin");
                }
                let mut s = String::new();
                std::io::stdin()
                    .take(8 * 1024 * 1024 + 1)
                    .read_to_string(&mut s)?;
                if s.len() > 8 * 1024 * 1024 {
                    bail!("prompt exceeds 8 MiB");
                }
                s
            };
            prompt.push_str(&attachments);
            trex_agent::console::run(profile, options, Some(prompt)).await?;
        }
    }
    Ok(())
}

fn selected(name: Option<String>) -> Result<profile::Profile> {
    profile::load(&name.context("select a saved profile with --profile NAME")?)
}
fn read_text(path: &std::path::Path, max: usize) -> Result<String> {
    let file = std::fs::File::open(path)?;
    if file.metadata()?.len() > max as u64 {
        bail!("input file exceeds size limit");
    }
    let mut text = String::new();
    file.take(max as u64 + 1).read_to_string(&mut text)?;
    if text.len() > max {
        bail!("input file exceeds size limit");
    }
    Ok(text)
}
fn read_json() -> Result<Value> {
    let mut bytes = Vec::new();
    std::io::stdin()
        .take(1024 * 1024 + 1)
        .read_to_end(&mut bytes)?;
    if bytes.len() > 1024 * 1024 {
        bail!("input exceeds 1 MiB");
    }
    serde_json::from_slice(&bytes).context("expected one JSON object on stdin")
}
