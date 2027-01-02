/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at http://mozilla.org/MPL/2.0/. */

#![cfg(feature = "contract_scanner")]

use std::path::PathBuf;

use bityzba::ContractScanner;

fn fixture(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests")
        .join("contract_scanner")
        .join(name)
}

#[test]
fn complete_contracts_scan_cleanly() {
    ContractScanner::new(fixture("complete"))
        .scan()
        .expect("complete fixture should satisfy scanner");
}

#[test]
fn qualified_bityzba_paths_count_as_contracts() {
    ContractScanner::new(fixture("qualified"))
        .scan()
        .expect("qualified bityzba paths should satisfy scanner");
}

#[test]
fn spoofed_qualified_paths_do_not_count_as_contracts() {
    let error = ContractScanner::new(fixture("spoofed"))
        .scan()
        .expect_err("spoofed fixture should fail scanner");
    let output = error.to_string();

    assert!(output.contains("missing bityzba type invariant on struct `SpoofedType`"));
    assert!(output.contains("missing bityzba contract_trait on trait `SpoofedTrait`"));
    assert!(output.contains("missing bityzba precondition on trait method `SpoofedTrait::value`"));
    assert!(output.contains("missing bityzba postcondition on trait method `SpoofedTrait::value`"));
    assert!(output.contains("missing bityzba precondition on function `spoofed_function`"));
    assert!(output.contains("missing bityzba postcondition on function `spoofed_function`"));
    assert!(!output.contains("TuplePolicy"));
    assert!(!output.contains("UnitPolicy"));
}

#[test]
fn missing_contracts_report_separate_diagnostics() {
    let error = ContractScanner::new(fixture("missing"))
        .scan()
        .expect_err("missing fixture should fail scanner");
    let output = error.to_string();

    assert!(
        output.contains("src/lib.rs:1: missing bityzba type invariant on struct `MissingType`")
    );
    assert!(output.contains(
        "src/lib.rs:12: missing bityzba invariant on data-carrying enum variant `MissingVariantInvariant::Present`"
    ));
    assert!(!output.contains("missing bityzba type invariant on enum `MissingEnum`"));
    assert!(
        output.contains("src/lib.rs:15: missing bityzba contract_trait on trait `MissingTrait`")
    );
    assert!(output.contains(
        "src/lib.rs:16: missing bityzba precondition on trait method `MissingTrait::parse_term`"
    ));
    assert!(output.contains(
        "src/lib.rs:16: missing bityzba postcondition on trait method `MissingTrait::parse_term`"
    ));
    assert!(
        output.contains("src/lib.rs:19: missing bityzba precondition on function `parse_term`")
    );
    assert!(
        output.contains("src/lib.rs:19: missing bityzba postcondition on function `parse_term`")
    );
    assert!(output.contains(
        "src/lib.rs:22: Result-returning function `unsound_result_contract` has an `is_ok_and` postcondition without a Result error escape"
    ));
    assert!(output.contains(
        "src/lib.rs:28: Result-returning function `unsound_result_contract_with_unrelated_error_probe` has an `is_ok_and` postcondition without a Result error escape"
    ));
    assert!(output.contains(
        "src/lib.rs:37: Result-returning function `unsound_result_contract_with_nested_ret_error_probe` has an `is_ok_and` postcondition without a Result error escape"
    ));
    assert!(output.contains("only use `#[requires(true)]` as a last resort"));
    assert!(output.contains("only use `#[ensures(true)]` as a last resort"));
    assert!(output.contains(
        "only use `#[invariant(true)]` when the field types already express the invariant"
    ));
}

#[test]
fn function_local_items_are_scanned_recursively() {
    let error = ContractScanner::new(fixture("fn_local"))
        .scan()
        .expect_err("fn-local item fixture should fail scanner");
    let output = error.to_string();

    assert!(output.contains("missing bityzba type invariant on struct `LocalStruct`"));
    assert!(
        output.contains(
            "missing bityzba invariant on data-carrying enum variant `LocalEnum::Present`"
        )
    );
    assert!(output.contains("missing bityzba contract_trait on trait `LocalTrait`"));
    assert!(output.contains("missing bityzba precondition on trait method `LocalTrait::run`"));
    assert!(output.contains("missing bityzba postcondition on trait method `LocalTrait::run`"));
    assert!(output.contains("missing bityzba precondition on function `inner`"));
    assert!(output.contains("missing bityzba postcondition on function `inner`"));
    assert!(output.contains("missing bityzba precondition on method `local_method`"));
    assert!(output.contains("missing bityzba postcondition on method `local_method`"));
    assert!(output.contains("missing bityzba precondition on function `inside_expression`"));
    assert!(output.contains("missing bityzba postcondition on function `inside_expression`"));
    assert!(output.contains("missing bityzba type invariant on struct `InsideTraitImpl`"));
}

#[test]
fn misordered_contracts_report_order_diagnostics() {
    let error = ContractScanner::new(fixture("misordered"))
        .scan()
        .expect_err("misordered fixture should fail scanner");
    let output = error.to_string();

    assert!(output.contains(
        "bityzba contract attribute `requires` appears after `ensures` on function `parse_term`"
    ));
    assert!(output.contains(
        "bityzba contract attribute `requires` appears after `invariant` on enum `MisorderedEnum`"
    ));
    assert!(output.contains(
        "order bityzba contract attributes as `requires`, then `ensures`, then `invariant`"
    ));
}

#[test]
fn redundant_true_markers_are_rejected() {
    let error = ContractScanner::new(fixture("redundant_true"))
        .scan()
        .expect_err("a true marker beside a real marker of the same kind must fail");
    let output = error.to_string();

    assert!(output.contains(
        "src/lib.rs:1: redundant bityzba `requires(true)` marker on function `redundant_requires`"
    ));
    assert!(output.contains(
        "src/lib.rs:9: redundant bityzba `requires(true)` marker on function `redundant_requires_after`"
    ));
    assert!(output.contains(
        "src/lib.rs:15: redundant bityzba `requires(true)` marker on function `redundant_requires_with_note`"
    ));
    assert!(output.contains(
        "src/lib.rs:23: redundant bityzba `ensures(true)` marker on function `redundant_ensures`"
    ));
    assert!(output.contains(
        "src/lib.rs:29: redundant bityzba `expensive_requires(true)` marker on function `redundant_expensive_requires`"
    ));
    assert!(output.contains(
        "src/lib.rs:37: redundant bityzba `expensive_ensures(true)` marker on function `redundant_expensive_ensures`"
    ));
    assert!(output.contains(
        "src/lib.rs:43: redundant bityzba `requires(true)` marker on function `redundant_qualified_requires`"
    ));
    assert!(output.contains(
        "src/lib.rs:81: redundant bityzba `requires(true)` marker on function `nested_redundant`"
    ));
    assert!(output.contains(
        "src/lib.rs:92: redundant bityzba `requires(true)` marker on trait method `RedundantTrait::trait_method`"
    ));
    assert!(output.contains(
        "src/lib.rs:101: redundant bityzba `requires(true)` marker on method `inherent_method`"
    ));
    assert!(output.contains(
        "src/lib.rs:111: redundant bityzba `requires(true)` marker on method `trait_method`"
    ));
    assert!(output.contains(
        "src/lib.rs:119: redundant bityzba `requires(true)` marker on enum `RedundantEnum`"
    ));
    assert!(output.contains(
        "src/lib.rs:131: redundant bityzba `expensive_invariant(true)` marker on impl `ParserStatePattern`"
    ));
    assert!(output.contains(
        "src/lib.rs:136: redundant bityzba `invariant(true)` marker on enum `RedundantGlobalEnum`"
    ));
    assert!(output.contains(
        "src/lib.rs:144: redundant bityzba `invariant(true)` marker on enum `RedundantAllTrueGlobal`"
    ));
    assert!(output.contains(
        "src/lib.rs:152: redundant bityzba `invariant(true)` marker on enum `QualifiedGlobalEnum`"
    ));
    assert_eq!(
        output.matches("on enum `RedundantGlobalEnum`").count(),
        1,
        "a true variant arm is not a redundant whole-item marker: {output}"
    );
    assert_eq!(
        output.matches("on enum `RedundantAllTrueGlobal`").count(),
        1,
        "all-true arms stay when the global marker is the redundant one: {output}"
    );
    assert!(output.contains(
        "remove this `true` marker because another marker of the same kind already states the contract"
    ));
    assert!(!output.contains("src/lib.rs:125:"));
    assert!(!output.contains("src/lib.rs:138:"));
    assert!(!output.contains("src/lib.rs:145:"));
    assert!(!output.contains("src/lib.rs:146:"));
    assert!(!output.contains("cheap_true_beside_expensive_requires"));
    assert!(!output.contains("cheap_true_beside_expensive_ensures"));
    assert!(!output.contains("sole_true_markers"));
    assert!(!output.contains("two_real_markers"));
    assert!(!output.contains("outer_with_nested"));
    assert!(!output.contains("MixedArms"));
    assert!(!output.contains("AllTrueArms"));
    assert!(!output.contains("CheapTrueBesideExpensiveInvariant"));
    assert!(!output.contains("ExpensiveTrueBesideCheapInvariant"));
    assert!(!output.contains("CheapTrueImpl"));
    assert!(output.contains(
        "src/lib.rs:200: redundant bityzba `invariant(true)` marker on enum `MacroChoice`"
    ));
    assert_eq!(
        output.matches("on enum `MacroChoice`").count(),
        1,
        "a true variant arm inside tree_model! is not a redundant whole-item marker: {output}"
    );
    assert!(!output.contains("src/lib.rs:190:"));
    assert!(!output.contains("src/lib.rs:202:"));
    assert!(!output.contains("src/lib.rs:203:"));
    assert!(!output.contains("src/lib.rs:214:"));
    assert!(!output.contains("MacroSoleTrue"));
    assert!(!output.contains("HiddenLabel"));
    assert!(output.contains(
        "src/lib.rs:222: redundant bityzba `invariant(true)` marker on struct `RedundantStruct`"
    ));
    assert_eq!(
        output.matches("on struct `RedundantStruct`").count(),
        1,
        "a struct true marker beside a real invariant is reported once: {output}"
    );
}

#[test]
fn tree_model_positions_report_the_same_marker() {
    let error = ContractScanner::new(fixture("tree_model_positions"))
        .scan()
        .expect_err("tree_model! positions and a bad body must fail the scan");
    let output = error.to_string();

    assert_eq!(
        output.matches("on enum `ModulePair`").count(),
        1,
        "a module tree_model! reports the redundant marker once: {output}"
    );
    assert_eq!(
        output.matches("on enum `FunctionPair`").count(),
        1,
        "a function-body tree_model! reports the redundant marker once: {output}"
    );
    assert_eq!(
        output.matches("on enum `ClosurePair`").count(),
        1,
        "a closure tree_model! reports the redundant marker once: {output}"
    );
    assert_eq!(
        output.matches("failed to parse tree_model! body").count(),
        2,
        "each tree_model! body that is not items reports one parse diagnostic: {output}"
    );
    assert!(
        output.contains(
            "src/lib.rs:43: failed to parse tree_model! body for bityzba contract scan at 43:4: unexpected end of input, expected one of: `for`, parentheses, `unsafe`, `fn`, `extern`, identifier, `::`, `<`, `dyn`, square brackets, `*`, `&`, `!`, `impl`, `_`, lifetime"
        ),
        "the inner parse diagnostic names the path, the span, and the parse error: {output}"
    );
    assert!(
        output.contains(
            "src/lib.rs:49: failed to parse tree_model! body for bityzba contract scan at 49:0: unexpected end of input, expected one of: `where`, parentheses, curly braces, `;`"
        ),
        "an end-of-body parse error names the closing delimiter: {output}"
    );
    assert!(
        !output.contains("at 1:0"),
        "an end-of-body parse error must not use the call-site span: {output}"
    );
    assert!(
        output.contains(
            "src/lib.rs:3: redundant bityzba `invariant(true)` marker on enum `ModulePair`"
        )
    );
    assert!(output.contains(
        "src/lib.rs:16: redundant bityzba `invariant(true)` marker on enum `FunctionPair`"
    ));
    assert!(output.contains(
        "src/lib.rs:30: redundant bityzba `invariant(true)` marker on enum `ClosurePair`"
    ));
    assert!(!output.contains("src/lib.rs:5:"));
    assert!(!output.contains("src/lib.rs:18:"));
    assert!(!output.contains("src/lib.rs:32:"));
}

#[test]
fn hidden_exits_are_rejected() {
    let error = ContractScanner::new(fixture("hidden_exits"))
        .scan()
        .expect_err("an exit that no exit contract sees must fail the scan");
    let output = error.to_string();

    // The fixture marks each line that the scanner must report.
    let source = include_str!("contract_scanner/hidden_exits/src/lib.rs");
    let expected = source
        .lines()
        .enumerate()
        .filter(|(_, line)| line.ends_with("// hidden"))
        .map(|(index, _)| format!("src/lib.rs:{}: macro `", index + 1))
        .collect::<Vec<_>>();
    assert_eq!(expected.len(), 11);
    for prefix in &expected {
        assert_eq!(output.matches(prefix).count(), 1, "{prefix}: {output}");
    }
    assert_eq!(
        output.matches(": macro `").count(),
        expected.len(),
        "{output}"
    );

    assert!(output.contains(
        "macro `json!` hides a `?` or a `return` of function `tokens`, and the exit contracts of the function do not run there"
    ));
    assert!(output.contains(
        "bind the value before the macro, for example with `let value = expression?;`, and pass the bound value to the macro"
    ));
    assert!(output.contains(
        "macro `ensure!` can return from function `conditional_return`, and the exit contracts of the function do not run there"
    ));
    assert!(output.contains("write the condition with `if` and an explicit `return`"));
}
