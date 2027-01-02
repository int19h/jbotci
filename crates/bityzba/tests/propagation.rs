/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at http://mozilla.org/MPL/2.0/. */

//! Exit contracts run for each `?` that leaves a function, and the rewrite of
//! `?` keeps the behavior of the operator.

// A rewritten `?` must not add a warning or hide one.
#![deny(warnings)]

use std::cell::{Cell, RefCell};
use std::future::Future;
use std::num::ParseIntError;
use std::ops::ControlFlow;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::rc::Rc;
use std::task::{Context, Poll, Waker};

use bityzba::{data, ensures, expensive_ensures, invariant, new, requires, try_new};

/// Run a call that breaks an exit contract. The contract must stop it, unless
/// the contracts are off.
#[track_caller]
fn assert_checked<T>(run: impl FnOnce() -> T) {
    let stopped = catch_unwind(AssertUnwindSafe(run)).is_err();
    assert_eq!(stopped, !cfg!(feature = "disable_contracts"));
}

fn ready<T>(future: impl Future<Output = T>) -> T {
    let mut future = std::pin::pin!(future);
    match future
        .as_mut()
        .poll(&mut Context::from_waker(Waker::noop()))
    {
        Poll::Ready(value) => value,
        Poll::Pending => unreachable!("the test futures never wait"),
    }
}

#[test]
fn each_type_with_propagation_is_checked() {
    #[ensures(ret.is_ok())]
    fn result(text: &str) -> Result<u8, ParseIntError> {
        Ok(text.parse::<u8>()?)
    }
    #[ensures(ret.is_some())]
    fn option(value: Option<u8>) -> Option<u8> {
        Some(value? + value?)
    }
    #[ensures(matches!(ret, ControlFlow::Continue(_)))]
    fn flow(step: ControlFlow<u8, u8>) -> ControlFlow<u8, u8> {
        ControlFlow::Continue(step? + 1)
    }
    #[ensures(!matches!(ret, Poll::Ready(Err(_))))]
    fn poll(step: Poll<Result<u8, String>>) -> Poll<Result<u8, String>> {
        step?.map(Ok)
    }
    #[ensures(!matches!(ret, Poll::Ready(Some(Err(_)))))]
    fn poll_item(step: Poll<Option<Result<u8, String>>>) -> Poll<Option<Result<u8, String>>> {
        step?.map(|item| item.map(Ok))
    }

    assert_checked(|| result("x"));
    assert_eq!(result("7"), Ok(7));
    assert_checked(|| option(None));
    assert_eq!(option(Some(1)), Some(2));
    assert_checked(|| flow(ControlFlow::Break(1)));
    assert_eq!(flow(ControlFlow::Continue(1)), ControlFlow::Continue(2));
    assert_checked(|| poll(Poll::Ready(Err(String::new()))));
    assert_eq!(poll(Poll::Ready(Ok(1))), Poll::Ready(Ok(1)));
    assert_eq!(poll(Poll::Pending), Poll::Pending);
    assert_checked(|| poll_item(Poll::Ready(Some(Err(String::new())))));
    assert_eq!(
        poll_item(Poll::Ready(Some(Ok(1)))),
        Poll::Ready(Some(Ok(1)))
    );
    assert_eq!(poll_item(Poll::Ready(None)), Poll::Ready(None));
}

#[test]
fn invariants_and_old_values_see_the_state_at_the_exit() {
    struct Counter(u8);

    #[invariant(self.0 == 0)]
    impl Counter {
        fn corrupt(&mut self) -> Result<(), ()> {
            self.0 = 1;
            Err(())?;
            self.0 = 0;
            Ok(())
        }
    }

    #[ensures(ret.is_err() -> *value == old(*value))]
    fn unchanged_on_error(value: &mut u8, text: &str) -> Result<u8, Box<dyn std::error::Error>> {
        *value += 1;
        Ok(text.parse()?)
    }

    assert_checked(|| Counter(0).corrupt());
    assert_checked(|| unchanged_on_error(&mut 0, "x").is_ok());
    assert_eq!(unchanged_on_error(&mut 0, "3").unwrap(), 3);
}

/// An error that compares the line of its source with the line of the `From` call.
#[derive(Debug, PartialEq)]
struct SameLine(bool);

impl From<u32> for SameLine {
    #[track_caller]
    fn from(line: u32) -> Self {
        Self(std::panic::Location::caller().line() == line)
    }
}

#[test]
fn the_error_conversion_sees_the_line_of_the_operator() {
    #[ensures(ret.is_err())]
    fn converted() -> Result<(), SameLine> {
        Err(line!())?;
        Ok(())
    }
    assert_eq!(converted(), Err(SameLine(true)));
}

/// Record the order of calls and drops.
#[derive(Clone, Default)]
struct Log(Rc<RefCell<Vec<&'static str>>>);

struct Guard {
    log: Log,
    name: &'static str,
}

impl Log {
    fn note(&self, name: &'static str) {
        self.0.borrow_mut().push(name);
    }

    fn guard(&self, name: &'static str) -> Result<Guard, ()> {
        self.note(name);
        Ok(Guard {
            log: self.clone(),
            name,
        })
    }
}

impl Guard {
    fn borrow<'a>(&'a self, _other: &'a Guard) -> Result<&'a Guard, ()> {
        Ok(self)
    }

    fn length(&self) -> Result<usize, ()> {
        self.log.note("length");
        Ok(self.name.len())
    }
}

impl Drop for Guard {
    fn drop(&mut self) {
        self.log.note("drop");
    }
}

fn first<'a>(left: &'a Guard, right: &'a Guard) -> Result<&'a Guard, ()> {
    left.borrow(right)
}

/// Define the same function with and without an exit contract, so that a test
/// compares the rewrite with the operator of the compiler.
macro_rules! twins {
    ($contracted:ident, $plain:ident, ($($argument:ident: $kind:ty),*) -> $output:ty, $body:block) => {
        #[ensures(ret.is_ok() || ret.is_err())]
        fn $contracted($($argument: $kind),*) -> $output $body
        fn $plain($($argument: $kind),*) -> $output $body
    };
}

twins!(temporaries, plain_temporaries, (log: &Log) -> Result<usize, ()>, {
    let length = first(&log.guard("left")?, &log.guard("right")?)?.length()?;
    log.note("next statement");
    Ok(length)
});

twins!(tail_temporaries, plain_tail_temporaries, (log: &Log) -> Result<usize, ()>, {
    let _local = log.guard("local")?;
    first(&log.guard("left")?, &log.guard("right")?)?.length()
});

twins!(order, plain_order, (log: &Log) -> Result<(u8, u8, u8), ()>, {
    let step = |name, value: Result<u8, ()>| {
        log.note(name);
        value
    };
    Ok((step("one", Ok(1))?, step("two", Err(()))?, step("three", Ok(3))?))
});

#[test]
fn temporaries_and_order_are_those_of_the_operator() {
    for (contracted, plain) in [
        (
            temporaries as fn(&Log) -> Result<usize, ()>,
            plain_temporaries as fn(&Log) -> Result<usize, ()>,
        ),
        (tail_temporaries, plain_tail_temporaries),
    ] {
        let (left, right) = (Log::default(), Log::default());
        assert_eq!(contracted(&left), plain(&right));
        assert_eq!(left.0.borrow()[..], right.0.borrow()[..]);
    }

    let log = Log::default();
    assert_eq!(temporaries(&log), Ok(4));
    assert_eq!(
        log.0.borrow()[..],
        ["left", "right", "length", "drop", "drop", "next statement"]
    );

    let (left, right) = (Log::default(), Log::default());
    assert_eq!(order(&left), plain_order(&right));
    assert_eq!(left.0.borrow()[..], ["one", "two"]);
    assert_eq!(right.0.borrow()[..], ["one", "two"]);
}

#[test]
fn each_statement_form_is_checked() {
    #[ensures(ret.is_some())]
    fn let_else(value: Option<Option<u8>>) -> Option<u8> {
        let Some(value) = value? else {
            return Some(0);
        };
        Some(value)
    }
    #[ensures(ret.is_some())]
    fn if_let(value: Option<Option<u8>>) -> Option<u8> {
        if let Some(value) = value?
            && value > 0
        {
            Some(value)
        } else {
            Some(0)
        }
    }
    #[ensures(ret.is_some())]
    fn while_let(values: &mut Vec<Option<u8>>) -> Option<u8> {
        let mut total = 0;
        while let 1.. = values.pop()?? {
            total += 1;
        }
        Some(total)
    }
    #[ensures(ret.is_some())]
    fn labeled_break(value: Option<u8>) -> Option<u8> {
        let found = 'search: loop {
            for index in 0..3 {
                if index == 1 {
                    break 'search value?;
                }
            }
        };
        let block = 'done: {
            if found > 5 {
                break 'done value?;
            }
            0
        };
        Some(found + block)
    }
    #[ensures(ret.is_some())]
    fn in_return(value: Option<u8>) -> Option<u8> {
        return Some(value? + 1);
    }
    #[ensures(ret.is_some())]
    fn borrowed(values: &mut [String], index: usize) -> Option<&mut String> {
        let value = values.get_mut(index)?;
        value.push('x');
        Some(value)
    }

    assert_checked(|| let_else(None));
    assert_eq!(let_else(Some(None)), Some(0));
    assert_eq!(let_else(Some(Some(2))), Some(2));
    assert_checked(|| if_let(None));
    assert_eq!(if_let(Some(Some(2))), Some(2));
    assert_eq!(if_let(Some(None)), Some(0));
    assert_checked(|| while_let(&mut vec![None, Some(1)]));
    assert_checked(|| while_let(&mut vec![Some(1)]));
    assert_eq!(while_let(&mut vec![Some(0), Some(1)]), Some(1));
    assert_checked(|| labeled_break(None));
    assert_eq!(labeled_break(Some(2)), Some(2));
    assert_eq!(labeled_break(Some(6)), Some(12));
    assert_checked(|| in_return(None));
    assert_eq!(in_return(Some(1)), Some(2));
    assert_checked(|| borrowed(&mut [], 0).is_some());
    assert_eq!(
        borrowed(&mut ["a".to_owned()], 0).map(|value| value.len()),
        Some(2)
    );
}

#[test]
fn each_form_of_result_type_is_checked() {
    #[ensures(ret.is_ok())]
    fn opaque<'a>(text: &'a str) -> Result<impl Iterator<Item = char> + 'a, ParseIntError> {
        let count: usize = text.parse()?;
        Ok(text.chars().take(count))
    }
    #[ensures(ret.is_ok())]
    async fn asynchronous(text: &str) -> Result<u8, ParseIntError> {
        // The inner block owns its `?`.
        let inner = async { Ok::<u8, ParseIntError>("x".parse::<u8>()? + 1) };
        assert!(inner.await.is_err());
        let value = async { text.parse::<u8>() }.await?;
        Ok(value)
    }
    // A function that never returns has an exit contract that never runs.
    #[ensures(false)]
    #[allow(unreachable_code)]
    fn never() -> ! {
        let values: Option<u8> = (|| Some(None::<u8>? + 1))();
        panic!("no return: {values:?}")
    }
    #[ensures(ret < 10)]
    const fn constant(value: u8) -> u8 {
        if value > 10 {
            return 3;
        }
        value
    }
    #[ensures(ret == ())]
    #[allow(clippy::unit_cmp)]
    fn unit() {
        #[allow(clippy::needless_return)]
        return;
    }

    assert_checked(|| opaque("x").is_ok());
    assert_eq!(opaque("2").unwrap().count(), 1);
    assert_checked(|| ready(asynchronous("x")));
    assert_eq!(ready(asynchronous("4")), Ok(4));
    assert!(catch_unwind(|| never()).is_err());
    assert_eq!(constant(20), 3);
    unit();
}

macro_rules! bail {
    ($value:expr) => {
        return Err($value)
    };
}

#[test]
fn exits_in_known_macros_are_checked() {
    #[invariant(self.as_data().0 < 100)]
    #[derive(Debug, PartialEq)]
    struct Small(u8);
    #[invariant(::Small => *value < 100)]
    #[derive(Debug, PartialEq)]
    enum Sized {
        Small { value: u8 },
    }

    #[ensures(ret.is_ok())]
    fn construction(text: &str) -> Result<Small, ParseIntError> {
        Ok(new!(Small(text.parse()?)))
    }
    #[ensures(ret.is_ok())]
    fn variant(text: &str) -> Result<Sized, ParseIntError> {
        Ok(new!(Sized::Small {
            value: text.parse()?
        }))
    }
    #[ensures(ret.is_ok())]
    fn formatting(text: &str) -> Result<String, ParseIntError> {
        Ok(format!("{:>width$}", text.parse::<u8>()?, width = 3))
    }
    #[ensures(ret.is_ok())]
    fn lists(text: &str) -> Result<Vec<u8>, ParseIntError> {
        let mut values = vec![text.parse()?, 1];
        values.extend(vec![text.parse::<u8>()?; 2]);
        Ok(values)
    }
    #[ensures(ret.is_ok())]
    fn pattern(text: &str) -> Result<bool, ParseIntError> {
        Ok(matches!(text.parse::<u8>()?, 1 | 2 if text.parse::<u8>()? > 1))
    }
    #[ensures(ret.is_ok())]
    fn with_return(text: &str) -> Result<String, u8> {
        Ok(format!(
            "{}",
            match text.len() {
                0 => return Err(1),
                length => length,
            }
        ))
    }
    #[ensures(ret.is_ok())]
    fn bail_forms(value: u8) -> Result<u8, u8> {
        if value == 1 {
            bail!(value);
        }
        Ok(match value {
            2 => bail!(value),
            value => value,
        })
    }

    assert_checked(|| construction("x"));
    assert_eq!(construction("1"), Ok(new!(Small(1))));
    assert_checked(|| variant("x"));
    assert_eq!(variant("1"), Ok(new!(Sized::Small { value: 1 })));
    assert_checked(|| formatting("x"));
    assert_eq!(formatting("1").unwrap(), "  1");
    assert_checked(|| lists("x"));
    assert_eq!(lists("1").unwrap(), [1, 1, 1, 1]);
    assert_checked(|| pattern("x"));
    assert_eq!(pattern("2"), Ok(true));
    assert_eq!(pattern("1"), Ok(false));
    assert_checked(|| with_return(""));
    assert_eq!(with_return("ab").unwrap(), "2");
    assert_checked(|| bail_forms(1));
    assert_checked(|| bail_forms(2));
    assert_eq!(bail_forms(3), Ok(3));
}

#[test]
fn exits_in_construction_macros_are_checked() {
    mod model {
        use bityzba::invariant;

        #[invariant(*low <= *high)]
        #[derive(Clone, Debug, PartialEq)]
        pub struct Range {
            pub low: u8,
            pub high: u8,
        }
        #[invariant(self.as_data().0 < 100)]
        #[derive(Debug, PartialEq)]
        pub struct Small(pub u8);
        #[invariant(::Named => *value < 100)]
        #[invariant(::Tuple(value) => *value < 100)]
        #[derive(Debug, PartialEq)]
        pub enum Choice {
            Named { value: u8 },
            Tuple(u8),
        }
    }
    use model::{Choice, ChoiceData, Range, RangeData, Small, SmallData};

    type Parsed<T> = Result<T, ParseIntError>;

    /// Define one function for a construction that fails for "x". Its exit
    /// contract fails on that exit, because the function leaves `open` at one.
    macro_rules! construct {
        ($name:ident, $text:ident, $output:ty, $value:expr) => {
            #[ensures(*open == old(*open))]
            fn $name(open: &mut u8, $text: &str) -> Parsed<$output> {
                *open += 1;
                let value = $value;
                *open -= 1;
                Ok(value)
            }
        };
    }

    construct!(
        data_struct,
        text,
        Range,
        Range::from_data(data!(Range {
            low: 1,
            high: text.parse()?,
        }))
    );
    construct!(
        data_tagged_struct,
        text,
        Range,
        Range::from_data(data!(struct model::Range {
            low: 1,
            high: text.parse()?,
        }))
    );
    construct!(
        data_base,
        text,
        Range,
        Range::from_data(data!(Range {
            low: 1,
            ..RangeData {
                low: 0,
                high: text.parse()?
            }
        }))
    );
    construct!(
        data_tagged_base,
        text,
        Range,
        Range::from_data(data!(struct model::Range {
            low: 1,
            ..data!(Range { low: 0, high: text.parse()? })
        }))
    );
    construct!(
        data_tuple,
        text,
        Small,
        Small::from_data(data!(Small(text.parse()?)))
    );
    construct!(
        data_named_variant,
        text,
        Choice,
        Choice::from_data(data!(Choice::Named {
            value: text.parse()?,
        }))
    );
    construct!(
        data_tuple_variant,
        text,
        Choice,
        Choice::from_data(data!(Choice::Tuple(text.parse()?,)))
    );
    construct!(new_tuple, text, Small, new!(Small(text.parse()?)));
    construct!(
        new_tagged_tuple,
        text,
        Small,
        new!(struct model::Small(text.parse()?))
    );
    construct!(
        new_named_variant,
        text,
        Choice,
        new!(Choice::Named {
            value: text.parse()?
        })
    );
    construct!(
        new_tuple_variant,
        text,
        Choice,
        new!(Choice::Tuple(text.parse()?))
    );
    construct!(
        try_new_tuple,
        text,
        Small,
        try_new!(Small(text.parse()?)).unwrap()
    );
    construct!(try_new_tagged_tuple, text, Small, {
        try_new!(struct model::Small(text.parse()?)).unwrap()
    });
    construct!(try_new_named_variant, text, Choice, {
        try_new!(Choice::Named {
            value: text.parse()?
        })
        .unwrap()
    });
    construct!(try_new_tuple_variant, text, Choice, {
        try_new!(Choice::Tuple(text.parse()?)).unwrap()
    });

    let range = new!(Range { low: 1, high: 7 });
    for run in [data_struct, data_tagged_struct, data_base, data_tagged_base] {
        assert_checked(|| run(&mut 0, "x"));
        assert_eq!(run(&mut 0, "7").as_ref(), Ok(&range));
    }
    for run in [
        data_tuple,
        new_tuple,
        new_tagged_tuple,
        try_new_tuple,
        try_new_tagged_tuple,
    ] {
        assert_checked(|| run(&mut 0, "x"));
        assert_eq!(run(&mut 0, "7"), Ok(new!(Small(7))));
    }
    for run in [data_named_variant, new_named_variant, try_new_named_variant] {
        assert_checked(|| run(&mut 0, "x"));
        assert_eq!(run(&mut 0, "7"), Ok(new!(Choice::Named { value: 7 })));
    }
    for run in [data_tuple_variant, new_tuple_variant, try_new_tuple_variant] {
        assert_checked(|| run(&mut 0, "x"));
        assert_eq!(run(&mut 0, "7"), Ok(new!(Choice::Tuple(7))));
    }

    // `Self` names the data type in its own methods.
    impl RangeData {
        #[ensures(ret.is_ok())]
        fn read(text: &str) -> Parsed<Self> {
            Ok(data!(Self {
                low: 0,
                high: text.parse()?
            }))
        }
        #[ensures(ret.is_ok())]
        fn raise(self, text: &str) -> Parsed<Self> {
            Ok(data!(Self {
                high: text.parse()?,
                ..self
            }))
        }
    }
    assert_checked(|| RangeData::read("x").is_ok());
    assert_eq!(
        Range::from_data(RangeData::read("7").unwrap().raise("8").unwrap()).high,
        8
    );
    assert_checked(|| RangeData::read("7").unwrap().raise("x").is_ok());

    // `data!` as a pattern has no exit, and it keeps its exact tokens.
    #[ensures(ret.is_some())]
    fn pattern(range: Option<&Range>) -> Option<u8> {
        match range?.as_data() {
            data!(Range { low: 1, high }) => Some(*high),
            data!(struct model::Range { high: high @ 0..=9, .. }) => Some(*high),
            data!(Range { .. }) => Some(0),
        }
    }
    assert_checked(|| pattern(None));
    assert_eq!(pattern(Some(&range)), Some(7));

    // The setters of these forms run in a closure, so no `?` can be there.
    let range = range.with_data(data! { high: 9 });
    assert_eq!(pattern(Some(&range)), Some(9));
}

#[test]
fn an_exit_keeps_its_attributes() {
    #[ensures(ret.is_ok())]
    #[allow(clippy::needless_return)]
    fn configured() -> Result<u8, u8> {
        #[cfg(any())]
        Err(1)?;
        #[cfg(any())]
        bail!(2);
        #[cfg(any())]
        return Err(3);
        #[cfg(all())]
        return Ok(4);
    }
    assert_eq!(configured(), Ok(4));
}

#[test]
fn inner_functions_own_their_exits() {
    #[ensures(ret == Some(1))]
    fn outer() -> Option<u8> {
        fn inner() -> Option<u8> {
            None?;
            Some(2)
        }
        let closure = || -> Option<u8> {
            None?;
            Some(3)
        };
        assert!(inner().is_none() && closure().is_none());
        assert_eq!(format!("{:?}", (|| Some(None::<u8>? + 1))()), "None");
        Some(1)
    }
    assert_eq!(outer(), Some(1));
}

#[test]
fn a_literal_true_adds_no_result_binding() {
    thread_local!(static CALLS: Cell<u8> = const { Cell::new(0) });

    // The contract macros cannot rewrite the `?` in this macro. No exit
    // contract needs that, so the function stays as it is.
    macro_rules! own {
        ($value:expr) => {{
            CALLS.set(CALLS.get() + 1);
            $value
        }};
    }
    #[requires(true)]
    #[ensures(true)]
    fn marked(value: Option<u8>) -> Option<u8> {
        Some(own!(value?) + 1)
    }
    assert_eq!(marked(None), None);
    assert_eq!(marked(Some(1)), Some(2));
    assert_eq!(CALLS.get(), 2);
}

#[test]
fn expensive_exit_contracts_follow_their_feature() {
    #[expensive_ensures(ret.is_some())]
    fn expensive(value: Option<u8>) -> Option<u8> {
        Some(value? + 1)
    }
    let stopped = catch_unwind(|| expensive(None)).is_err();
    assert_eq!(stopped, cfg!(feature = "expensive_contracts"));
    assert_eq!(expensive(Some(1)), Some(2));
}
