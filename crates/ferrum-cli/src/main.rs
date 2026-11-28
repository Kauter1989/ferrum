//! `ferrum-cli`: the FERRUM agent skill on the command line, and as an
//! MCP server (`ferrum-cli mcp`).
//!
//! Every command prints one `ferrum-agent/1` JSON envelope on stdout.
//! Exit codes: 0 success, 1 command error (see `error.code`), 2 usage
//! error. Points are written `v:i,j,k` (voxel), `mm:x,y,z` (LPS patient
//! millimetres) or `r-0001:x,y` (pixel of an earlier render).

use std::process::ExitCode;

use clap::Parser;
use ferrum_agent::mcp::McpServer;
use ferrum_agent::schema::command_schema;
use ferrum_agent::{Agent, AgentConfig};
use serde_json::{json, Map, Value};

mod cli;

use cli::Cli;

fn main() -> ExitCode {
    let cli = Cli::parse();
    let mut config = match cli.config.clone().or_else(|| std::env::var_os("FERRUM_AGENT_CONFIG").map(Into::into)) {
        Some(path) => match AgentConfig::load(&path) {
            Ok(c) => c,
            Err(e) => {
                println!("{}", ferrum_agent::envelope::error_envelope(&e));
                return ExitCode::from(1);
            }
        },
        None => AgentConfig::default(),
    };
    if let cli::Command::Gpu(cli::Gpu::Hold { group, lease_mib, name, timeout_s, command }) = cli.command {
        let timeout = std::time::Duration::from_secs(timeout_s.unwrap_or(config.engine_job_timeout_s));
        let h = ferrum_agent::gpu::Hold { group, lease_mib, name, timeout, command };
        return gpu_hold(&config, &h);
    }
    if let cli::Command::View(cli::View::Serve { ws, port, cpu }) = cli.command {
        // Resolve like the agent commands do: relative workspaces live below
        // the operator's workspace_root, and a workspace outside it is refused.
        let workspace = match config.resolve_workspace(std::path::Path::new(&ws.workspace)) {
            Ok(path) => path,
            Err(e) => {
                println!("{}", ferrum_agent::envelope::error_envelope(&e));
                return ExitCode::from(1);
            }
        };
        return view_serve(&workspace, port, cpu, config.is_default);
    }
    let (command, params) = match cli.command.to_call() {
        Ok(call) => call,
        Err(message) => {
            eprintln!("error: {message}");
            return ExitCode::from(2);
        }
    };
    match command.as_str() {
        "commands" => {
            println!("{}", json!({ "commands": Agent::commands().collect::<Vec<_>>() }));
            return ExitCode::SUCCESS;
        }
        "schema" => return print_schema(params["command"].as_str()),
        "eval tasks" | "eval phantoms" | "eval grade" => return eval(&command, &params),
        "eval engine" => return eval_engine(params["addr"].as_str().unwrap_or("127.0.0.1:8765")),
        "mcp" => {
            if let Some(root) = params["workspace_root"].as_str() {
                match &config.workspace_root {
                    None => config.workspace_root = Some(root.into()),
                    Some(r) => {
                        eprintln!("ferrum-cli mcp: the operator configuration sets the workspace root {}", r.display())
                    }
                }
            }
            let mut server = McpServer::new(Agent::new(config));
            let stdin = std::io::stdin();
            return match server.serve(stdin.lock(), std::io::stdout().lock()) {
                Ok(()) => ExitCode::SUCCESS,
                Err(e) => {
                    eprintln!("ferrum-cli mcp: {e}");
                    ExitCode::from(1)
                }
            };
        }
        _ => {}
    }
    let envelope = Agent::new(config).run(&command, &params);
    println!("{}", serde_json::to_string_pretty(&envelope).unwrap_or_else(|_| envelope.to_string()));
    if envelope["ok"].as_bool() == Some(true) {
        ExitCode::SUCCESS
    } else {
        ExitCode::from(1)
    }
}

/// `view serve`: prints one JSON line (`url`, `token`, `workspace`,
/// `backend`) and serves the workspace until Ctrl-C. CLI only, never an MCP
/// tool (like `gpu hold`). With no operator configuration the line carries the
/// same warning the agent envelopes give (N1).
fn view_serve(workspace: &std::path::Path, port: u16, cpu: bool, no_config: bool) -> ExitCode {
    use ferrum_view::{BackendPreference, ServeOptions, Session, ViewServer};
    let preference = if cpu { BackendPreference::Cpu } else { BackendPreference::Auto };
    let session = match Session::open(workspace, preference) {
        Ok(session) => session,
        Err(e) => {
            eprintln!("ferrum-cli view serve: {e}");
            return ExitCode::from(1);
        }
    };
    let mut server = match ViewServer::start(session, ServeOptions { port, ..Default::default() }) {
        Ok(server) => server,
        Err(e) => {
            eprintln!("ferrum-cli view serve: {e}");
            return ExitCode::from(1);
        }
    };
    let warnings: Vec<&str> = if no_config {
        vec!["no operator configuration: every path is readable (set FERRUM_AGENT_CONFIG)"]
    } else {
        vec![]
    };
    println!(
        "{}",
        json!({
            "url": server.url(),
            "token": server.token(),
            "expires_in": ferrum_view::TOKEN_TTL.as_secs(),
            "workspace": server.workspace(),
            "backend": server.backend(),
            "warnings": warnings,
        })
    );
    if std::io::Write::flush(&mut std::io::stdout()).is_err() {
        eprintln!("ferrum-cli view serve: cannot write to stdout");
        return ExitCode::from(1);
    }
    server.wait();
    ExitCode::SUCCESS
}

/// `gpu hold`: notes go to stderr, so the command's own output stays as it
/// is; exits with the command's exit code, or 1 with an error envelope.
fn gpu_hold(config: &AgentConfig, h: &ferrum_agent::gpu::Hold) -> ExitCode {
    match ferrum_agent::gpu::hold(config, h, &mut |n| eprintln!("ferrum-cli gpu hold: {n}")) {
        Ok(code) => ExitCode::from(u8::try_from(code).unwrap_or(1)),
        Err(e) => {
            println!("{}", ferrum_agent::envelope::error_envelope(&e));
            ExitCode::from(1)
        }
    }
}

/// `eval tasks|phantoms|grade`: prints JSON; grading exits 1 unless the
/// transcript passes.
fn eval(command: &str, params: &Value) -> ExitCode {
    use ferrum_agent::evals;
    let result: Result<(Value, bool), String> = (|| {
        let tasks = evals::tasks().map_err(|e| e.to_string())?;
        match command {
            "eval tasks" => Ok((
                json!({ "tasks": tasks.iter().map(|t| json!({ "id": t.id, "phantom": t.phantom, "prompt": t.prompt, "engine": t.engine })).collect::<Vec<_>>() }),
                true,
            )),
            "eval phantoms" => {
                let dir = std::path::PathBuf::from(params["dir"].as_str().unwrap_or("."));
                let files = evals::write_phantoms(&dir).map_err(|e| e.to_string())?;
                Ok((json!({ "phantoms": files }), true))
            }
            _ => {
                let id = params["task"].as_str().unwrap_or_default();
                let task = tasks
                    .iter()
                    .find(|t| t.id == id)
                    .ok_or_else(|| format!("unknown task {id:?}; see ferrum-cli eval tasks"))?;
                let path = params["transcript"].as_str().unwrap_or_default();
                let text = std::fs::read_to_string(path).map_err(|e| format!("{path}: {e}"))?;
                let transcript: Value = serde_json::from_str(&text).map_err(|e| format!("{path}: {e}"))?;
                let g = evals::grade(task, &transcript);
                Ok((g.to_json(task), g.passed()))
            }
        }
    })();
    match result {
        Ok((v, passed)) => {
            println!("{}", serde_json::to_string_pretty(&v).unwrap_or_else(|_| v.to_string()));
            if passed {
                ExitCode::SUCCESS
            } else {
                ExitCode::from(1)
            }
        }
        Err(e) => {
            eprintln!("error: {e}");
            ExitCode::from(2)
        }
    }
}

/// `eval engine`: serves the mock engine until the process is stopped.
fn eval_engine(addr: &str) -> ExitCode {
    match ferrum_agent::evals::serve_mock_engine(addr) {
        Ok(server) => {
            println!("{}", json!({ "engine": server.url(), "note": "FERRUM mock engine; stop with Ctrl-C" }));
            loop {
                std::thread::park();
            }
        }
        Err(e) => {
            eprintln!("error: {}", e.message);
            ExitCode::from(1)
        }
    }
}

/// Prints one schema, or all as `{command: {description, parameters}}`.
fn print_schema(command: Option<&str>) -> ExitCode {
    let entry = |c: &str| command_schema(c).map(|(d, s)| json!({ "description": d, "parameters": s }));
    let out = match command {
        Some(c) => match entry(c) {
            Some(v) => v,
            None => {
                eprintln!("error: unknown command {c:?}; see ferrum-cli commands");
                return ExitCode::from(2);
            }
        },
        None => Value::Object(Agent::commands().filter_map(|c| Some((c.to_owned(), entry(c)?))).collect()),
    };
    println!("{}", serde_json::to_string_pretty(&out).unwrap_or_else(|_| out.to_string()));
    ExitCode::SUCCESS
}

/// Builds a JSON object from optional fields, leaving out `None`.
pub(crate) fn object(fields: Vec<(&str, Option<Value>)>) -> Value {
    let map: Map<String, Value> = fields.into_iter().filter_map(|(k, v)| v.map(|v| (k.to_owned(), v))).collect();
    Value::Object(map)
}
