use bityzba::requires;
use jbotci_cli::test_harness::*;
use jbotci_source::measure_source_index_work;

#[test]
#[requires(true)]
#[bityzba::ensures(true)]
fn cli_morphology_batches_share_source_tables() {
    for command in ["vlasei", "gentufa"] {
        for copies in [0, 64, 128] {
            let text = if copies == 0 {
                "mi klama".to_owned()
            } else {
                "tamza ".repeat(copies)
            };
            let cli = Cli::try_parse_from(["jbotci", "--color=never", command]).unwrap();
            let mut stderr = Vec::new();
            let (result, work) = measure_source_index_work(|| {
                run_cli_with_stdin_and_width(
                    cli,
                    &mut Vec::new(),
                    &mut stderr,
                    CliColorPolicy::never(),
                    80,
                    &text,
                )
            });
            assert!(matches!(result.unwrap(), CliStatus::Success));
            let stderr = String::from_utf8(stderr).unwrap();
            assert_eq!(
                stderr
                    .matches("warning[morphology.warning.experimental-mz]")
                    .count(),
                copies
            );
            assert_eq!(
                work.table_builds,
                usize::from(copies != 0),
                "{command}, {copies} warnings"
            );
            assert_eq!(work.indexed_scalars, 6 * copies);
            // Include both label conversions and the renderer's coordinate lookups.
            assert!(
                (4 * copies..=64 * copies).contains(&work.coordinates),
                "{command}: {work:?}"
            );
            eprintln!("{command}, {copies} warnings: {work:?}");
        }
    }
}
