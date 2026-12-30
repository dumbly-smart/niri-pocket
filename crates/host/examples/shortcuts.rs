//! Print this desktop's shortcuts as the app would show them.

fn main() -> anyhow::Result<()> {
    for bind in niri_pocket::shortcuts::list()? {
        let s = bind.shortcut;
        println!("{:12} {:26} {}", format!("{:?}", s.group), s.keys, s.title);
    }
    Ok(())
}
