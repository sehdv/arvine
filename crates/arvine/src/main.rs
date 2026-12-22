use std::path::PathBuf;

use arvine::cli::{parse_args, run_ipc_command, Command};

fn main() {
    let mut argv = std::env::args_os();
    let argv0 = PathBuf::from(argv.next().unwrap_or_default());
    // As a `git` or `gh` shim, nothing below applies: the arguments belong to the real program.
    if let Some(name) = arvine::shim::program_name(&argv0) {
        std::process::exit(arvine::shim::run(&home(), name, argv.collect()));
    }
    let args: Vec<String> = std::env::args().skip(1).collect();
    let result = parse_args(&args).and_then(|cmd| match cmd {
        Command::Gui => {
            // Panes inherit this process's environment.
            std::env::remove_var(arvine::shim::APPROVED_ENV);
            let home = home();
            if let Err(e) =
                std::env::current_exe().and_then(|exe| arvine::shim::install(&home, &exe))
            {
                eprintln!("arvine: git/gh review shims not installed: {e}");
            }
            arvine::gui::launch_gui(home)
        }
        Command::Hook { json } => {
            let env = |k| std::env::var(k).ok();
            let note = arvine::hook::run(
                &home(),
                env("ARVINE_WORKSPACE"),
                env("ARVINE_PANE"),
                std::io::stdin(),
            );
            if let Some(line) = note {
                eprintln!("{line}");
            }
            if json {
                // Some agents require a JSON object on stdout.
                println!("{{}}");
            }
            // The agent must never be blocked: leave now, even if the reader thread is stuck.
            std::process::exit(0)
        }
        Command::Mcp(opts) => tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .map_err(|e| e.to_string())?
            .block_on(arvine::mcp::serve(&home(), opts)),
        Command::HookGate {
            json,
            wait_ms,
            check,
        } => {
            let wait = wait_ms
                .map(std::time::Duration::from_millis)
                .unwrap_or(arvine::hook::DEFAULT_GATE_WAIT);
            let out = arvine::hook::run_gate(&check, wait, std::io::stdin());
            if let Some(line) = out.stderr {
                eprintln!("{line}");
            }
            match out.stdout {
                Some(s) => println!("{s}"),
                None if json => println!("{{}}"),
                None => {}
            }
            // A hook must never fail the agent.
            std::process::exit(0)
        }
        other => {
            let rt = tokio::runtime::Runtime::new().map_err(|e| e.to_string())?;
            let out = rt.block_on(run_ipc_command(&home(), &other))?;
            if !out.is_empty() {
                println!("{out}");
            }
            Ok(())
        }
    });
    if let Err(msg) = result {
        eprintln!("{msg}");
        std::process::exit(1);
    }
}

fn home() -> PathBuf {
    let user_home = std::env::var_os("HOME")
        .or_else(|| std::env::var_os("USERPROFILE"))
        .map(PathBuf::from)
        .unwrap_or_default();
    arvine::home::arvine_home(std::env::var("ARVINE_HOME").ok().as_deref(), &user_home)
}
