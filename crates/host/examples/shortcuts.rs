//! Print this desktop's shortcuts as the app would show them, or run some:
//! `shortcuts Super+T Super+O`.

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let binds = niri_pocket::shortcuts::list()?;
    let wanted: Vec<String> = std::env::args().skip(1).collect();
    if wanted.is_empty() {
        for bind in &binds {
            let s = &bind.shortcut;
            println!("{:12} {:26} {}", format!("{:?}", s.group), s.keys, s.title);
        }
    }
    for keys in wanted {
        match binds.iter().find(|b| b.shortcut.keys == keys) {
            Some(bind) => match bind.run().await {
                Ok(()) => println!("ok     {keys}: {}", bind.shortcut.title),
                Err(e) => println!("FAILED {keys}: {e:#}"),
            },
            None => println!("FAILED {keys}: no such shortcut"),
        }
    }
    Ok(())
}
