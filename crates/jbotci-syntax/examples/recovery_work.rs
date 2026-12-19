#[allow(unused_imports)]
use bityzba::{ensures, requires};

#[cfg(feature = "parser_work_counters")]
#[requires(true)]
#[ensures(true)]
fn main() {
    let mut arguments = std::env::args().skip(1);
    if let Some(family) = arguments.next() {
        let size = arguments
            .next()
            .expect("a probe names a size")
            .parse()
            .expect("a probe size is a positive integer");
        let probe = match arguments.next().as_deref() {
            Some("normal") => jbotci_syntax::RecoveryMemoProbe::Normal,
            Some("force-sensitive") => jbotci_syntax::RecoveryMemoProbe::ForceSensitiveSuccesses,
            Some("shared-cold") => jbotci_syntax::RecoveryMemoProbe::SharedLookupsOff,
            _ => panic!("a probe is normal, force-sensitive, or shared-cold"),
        };
        assert!(arguments.next().is_none());
        let measured = jbotci_syntax::with_parser_work_budget(
            jbotci_syntax::ParserWorkBudget {
                trials: None,
                recovery_memo_stores: None,
                syntax_memo_stores: None,
            },
            || jbotci_syntax::measure_recovery_work_with_probe(&family, size, probe),
        );
        println!(
            "{probe:?},{family},{size},{:?},{:?}",
            measured.result, measured.work
        );
        return;
    }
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
