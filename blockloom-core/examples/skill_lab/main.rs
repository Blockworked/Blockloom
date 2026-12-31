mod graph;
mod model;
mod runner;

use model::*;
use std::path::Path;
type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;
fn main() -> Result<()> {
    blockloom_core::init();
    let w: Workshop = serde_json::from_str(include_str!("orchard.json"))?;
    w.validate()?;
    let player = std::env::args().nth(1).unwrap();
    for fault in [
        Fault::Clear,
        Fault::Blocked,
        Fault::Stale,
        Fault::Retry,
        Fault::Interrupt,
        Fault::WrongParcel,
        Fault::Closed,
        Fault::Unmarked,
    ] {
        let c = Case {
            family: w.play.clone(),
            signal: 0,
            fault,
        };
        println!(
            "{fault:?} {:?}",
            runner::episode(Path::new(&player), &w, &c, Policy::Rule)?
        );
    }
    Ok(())
}
