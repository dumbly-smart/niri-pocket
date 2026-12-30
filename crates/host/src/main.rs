use anyhow::{Result, bail};
use clap::{Parser, Subcommand};
use niri_pocket::{
    control::{self, Reply, Request},
    server::Server,
    store::{self, Config, Devices},
};
use niri_pocket_proto::identity::Identity;

/// Control this niri desktop from your phone.
#[derive(Parser)]
#[command(version)]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Run the daemon that phones connect to
    Serve,
    /// Show a code that lets one new phone in
    Pair,
    /// List paired phones
    Devices,
    /// Remove a phone, by name or fingerprint, and disconnect it
    Forget { device: String },
}

#[tokio::main]
async fn main() -> Result<()> {
    env_logger::Builder::from_env(env_logger::Env::default().default_filter_or("info")).init();
    match Cli::parse().command {
        Command::Serve => serve().await,
        Command::Pair => pair().await,
        Command::Devices => devices().await,
        Command::Forget { device } => forget(device).await,
    }
}

async fn serve() -> Result<()> {
    let config = Config::load(&store::config_path()?)?;
    let data = store::data_dir()?;
    let identity = Identity::load_or_create(&data.join("identity"))?;
    let devices = Devices::load(&data.join("devices.json"))?;
    let discovery_port = config.port.checked_add(1);
    let server = Server::bind(&identity, devices, config)?;
    log::info!("listening on UDP port {}", server.port());

    if let Some(port) = discovery_port {
        let server = server.clone();
        tokio::spawn(async move {
            if let Err(e) = server.run_discovery(port).await {
                log::warn!("phones must be given this desktop's address: {e:#}");
            }
        });
    }
    let mut terminate = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())?;
    let socket = store::control_socket()?;
    let result = tokio::select! {
        result = control::serve(server.clone(), &socket) => result,
        () = server.clone().run() => Ok(()),
        _ = tokio::signal::ctrl_c() => Ok(()),
        _ = terminate.recv() => Ok(()),
    };
    server.close();
    result
}

async fn pair() -> Result<()> {
    let mut outcome = None;
    control::ask(&store::control_socket()?, &Request::Pair, |reply| {
        match reply {
            Reply::Code { code, seconds, addresses } => show_code(&code, seconds, &addresses),
            Reply::WrongCode { attempts_left: 0 } => {
                outcome = Some(Err("Too many wrong codes. Run `niri-pocket pair` again."));
            }
            Reply::WrongCode { attempts_left } => {
                println!("Someone entered a wrong code. {attempts_left} tries left.");
            }
            Reply::Paired(name) => outcome = Some(Ok(name)),
            _ => outcome = Some(Err("The code expired. Run `niri-pocket pair` again.")),
        }
        outcome.is_none()
    })
    .await?;
    match outcome {
        Some(Ok(name)) => println!("Paired with {name}."),
        Some(Err(e)) => bail!(e),
        None => bail!("the daemon stopped"),
    }
    Ok(())
}

fn show_code(code: &str, seconds: u64, addresses: &[String]) {
    let link = format!("niripocket://pair?c={code}&a={}", addresses.join(","));
    if let Ok(qr) = qrcode::QrCode::new(&link) {
        println!("{}", qr.render::<qrcode::render::unicode::Dense1x2>().build());
    }
    println!("Scan this with the phone's camera, or enter the code in the app:\n");
    println!("    {} {}\n", &code[..3], &code[3..]);
    println!(
        "Address: {}",
        if addresses.is_empty() { "none".into() } else { addresses.join("  ") }
    );
    println!("Valid for {} minutes. Ctrl+C cancels.", seconds / 60);
}

async fn devices() -> Result<()> {
    control::ask(&store::control_socket()?, &Request::Devices, |reply| {
        if let Reply::Devices(devices) = reply {
            if devices.is_empty() {
                println!("No phones are paired. Run `niri-pocket pair`.");
            }
            for d in devices {
                let state = if d.connected { "connected" } else { "" };
                println!("{}  {:24} {state}", &d.fingerprint[..12], d.name);
            }
        }
        false
    })
    .await
}

async fn forget(device: String) -> Result<()> {
    let mut result = Ok(());
    control::ask(&store::control_socket()?, &Request::Forget(device.clone()), |reply| {
        match reply {
            Reply::Forgotten(names) if names.is_empty() => {
                result = Err(anyhow::anyhow!("no paired phone is called {device}"));
            }
            Reply::Forgotten(names) => println!("Removed {}.", names.join(", ")),
            Reply::Error(e) => result = Err(anyhow::anyhow!(e)),
            _ => {}
        }
        false
    })
    .await?;
    result
}
