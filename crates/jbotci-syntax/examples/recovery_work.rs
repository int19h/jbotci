#[allow(unused_imports)]
use bityzba::{ensures, requires};

#[cfg(feature = "parser_work_counters")]
#[requires(true)]
#[ensures(true)]
fn main() {
    println!(
        "source,32,{:?}",
        jbotci_syntax::measure_recovery_work_source_entry()
    );
    for family in ["L", "U", "K", "E", "S"] {
        for size in [
            5usize, 10, 14, 20, 28, 32, 40, 56, 64, 100, 112, 128, 200, 256, 400, 512,
        ] {
            if family != "L" && matches!(size, 100 | 200 | 400) {
                continue;
            }
            if family == "E" && ![14, 28, 56, 112].contains(&size) {
                continue;
            }
            if family == "S" && ![5, 10, 20, 40].contains(&size) {
                continue;
            }
            let work = jbotci_syntax::measure_recovery_work(family, size);
            println!("{family},{size},{work:?}");
        }
    }
}

#[cfg(not(feature = "parser_work_counters"))]
#[requires(true)]
#[ensures(true)]
fn main() {}
