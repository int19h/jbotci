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
    for family in ["L", "U", "K"] {
        for size in [32usize, 64, 100, 128, 200, 256, 400, 512] {
            if family != "L" && matches!(size, 100 | 200 | 400) {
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
