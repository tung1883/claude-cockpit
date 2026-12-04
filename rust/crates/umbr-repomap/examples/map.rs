//! Prints the modules of a repository and any loops between them.

fn main() -> anyhow::Result<()> {
    let folder = std::env::args().nth(1).unwrap_or_else(|| ".".to_string());
    let root = umbr_repomap::repomap::root_of(std::path::Path::new(&folder))?;
    let map = umbr_repomap::repomap::scan(&root)?;
    for module in &map.modules {
        println!("{:<60} {:>6} lines, refers to {}", module.id, module.lines, module.uses.len());
    }
    for group in &map.loops {
        println!("loop: {}", group.join(", "));
    }
    Ok(())
}
