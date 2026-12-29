//! Runs on a computer what the firmware runs on the chip, so that the two can be compared.
//!
//!     on_a_computer files DIR | all DIR | steps DIR COUNT | left DIR
//!     | advance DIR STEP

#[path = "../src/files.rs"]
mod files;
#[path = "../src/sqlite.rs"]
mod sqlite;
#[path = "../src/trial.rs"]
mod trial;

fn main() {
    let given: Vec<String> = std::env::args().skip(1).collect();
    let given: Vec<&str> = given.iter().map(String::as_str).collect();
    let done = trial::one_program().and_then(|()| match given[..] {
        ["files", dir] => files::check(&format!("{dir}/look")),
        ["all", dir] => trial::all(dir),
        ["steps", dir, count] => trial::steps(dir, count.parse().unwrap_or(0)),
        ["left", dir] => trial::left(dir),
        ["advance", dir, to] => trial::advance(dir, to.parse().unwrap_or(0)),
        _ => Err("see the top of on_a_computer.rs".into()),
    });
    if let Err(error) = done {
        eprintln!("{error}");
        std::process::exit(1);
    }
}
