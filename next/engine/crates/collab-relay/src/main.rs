mod config;
mod serve;
mod sign_servers;
use config::Config;
use folio_collab_relay::mailbox::Mailbox;
use folio_collab_relay::registry::Registry;
use std::error::Error;
use std::path::Path;
use std::process::ExitCode;
use std::time::{SystemTime, UNIX_EPOCH};

fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("{e}");
            ExitCode::FAILURE
        }
    }
}

fn run() -> Result<(), Box<dyn Error>> {
    let args: Vec<_> = std::env::args_os().skip(1).collect();
    if args.first().and_then(|s| s.to_str()) == Some("sign-servers") {
        let [_, key, list] = args.as_slice() else {
            return Err("usage: collab-relay sign-servers KEY.pk8 PAYLOAD.json".into());
        };
        println!("{}", sign_servers::sign(Path::new(key), Path::new(list))?);
        return Ok(());
    }
    if args.first().and_then(|s| s.to_str()) == Some("diagnostics") {
        use folio_collab_relay::diagnostics::{self, State, Status};
        if !(2..=3).contains(&args.len()) {
            return Err("usage: collab-relay diagnostics LOOPBACK:PORT [STATUS.json]".into());
        }
        let addr = args[1].to_str().ok_or("invalid address")?.parse()?;
        let status = if let Some(file) = args.get(2) {
            serde_json::from_slice(&std::fs::read(file)?)?
        } else {
            Status {
                state: State::Stopped,
                version: env!("CARGO_PKG_VERSION").into(),
                load_percent: 0,
                maintenance_at: None,
                notice: None,
            }
        };
        tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()?
            .block_on(diagnostics::run_local(addr, status))?;
        return Ok(());
    }
    let [mode, path] = &args[..] else {
        return Err("usage: collab-relay check-config|prune|serve CONFIG.json".into());
    };
    let cfg = Config::load(Path::new(path))?;
    match mode.to_str() {
        Some("check-config") => println!("configuration valid"),
        Some("prune") => {
            let has_mailbox = cfg.data_dir.join("mailbox.sqlite3").is_file();
            let has_registry = cfg.data_dir.join("spaces.sqlite3").is_file();
            if !has_mailbox && !has_registry {
                return Err("relay index does not exist".into());
            }
            let now = i64::try_from(SystemTime::now().duration_since(UNIX_EPOCH)?.as_secs())?;
            if has_mailbox {
                let mut store = Mailbox::open(&cfg.data_dir, cfg.limits())?;
                let mut removed = 0;
                loop {
                    let count = store.prune(now)?;
                    removed += count;
                    if count < 128 {
                        break;
                    }
                }
                println!("expired or acknowledged envelopes removed: {removed}");
            }
            if has_registry {
                let mut registry =
                    Registry::open(&cfg.data_dir).map_err(|e| e as Box<dyn Error>)?;
                let removed = registry.prune(now).map_err(|e| e as Box<dyn Error>)?;
                println!("expired spaces removed: {removed}");
            }
        }
        Some("serve") => {
            tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()?
                .block_on(serve::run(cfg))?;
        }
        _ => return Err("unknown relay operation".into()),
    }
    Ok(())
}
