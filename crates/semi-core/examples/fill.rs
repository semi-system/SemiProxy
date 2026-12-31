//! Makes a project with made-up rows: `cargo run --release --example fill -- <file> <rows>`.

use std::path::Path;

use semi_core::sample;
use semi_core::store::Store;

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut arguments = std::env::args().skip(1);
    let (Some(file), Some(rows)) = (arguments.next(), arguments.next()) else {
        return Err("fill <file> <rows>".into());
    };
    let store = Store::create_temp(&std::env::temp_dir())?;
    sample::fill(&store, rows.parse()?).await;
    store.save_as(Path::new(&file))?;
    Ok(())
}
