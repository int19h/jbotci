#[requires(true)]
#[ensures(ret.is_ok())]
fn tokens() -> Result<Value, Error> {
    Ok(json!({ "value": value()? })) // hidden
}

#[requires(true)]
#[ensures(ret.is_ok())]
fn nested_returns() -> Result<Value, Error> {
    json!({ "value": bail!("message") }); // hidden
    json!({ "value": [anyhow::ensure!(true, "message")] }); // hidden
    Ok(json!({ "value": std::task::ready!(poll()) })) // hidden
}

#[requires(true)]
#[ensures(ret.is_ok())]
fn expressions() -> Result<u8, Error> {
    own!(1, value()?); // hidden
    own!(1, return Ok(1)); // hidden
    crate::tools::own!(format!("{}", value()?)); // hidden
    Ok(format!("{}", own!(value()?))) // hidden
}

#[requires(true)]
#[expensive_ensures(ret.is_ok())]
fn conditional_return() -> Result<u8, Error> {
    anyhow::ensure!(true, "message"); // hidden
    Ok(1)
}

#[invariant(self.valid())]
impl Counter {
    #[requires(true)]
    #[ensures(true)]
    fn method(&self) -> Result<u8, Error> {
        own!(value()?) // hidden
    }

    #[requires(true)]
    #[ensures(true)]
    fn without_receiver() -> Result<u8, Error> {
        own!(value()?)
    }
}

#[invariant(self.valid())]
impl Run for Counter {
    fn run(&self) -> Result<u8, Error> {
        own!(value()?) // hidden
    }
}

impl Run for Other {
    fn run(&self) -> Result<u8, Error> {
        own!(value()?)
    }
}

#[contract_trait]
trait Run {
    #[requires(true)]
    #[ensures(ret.is_ok())]
    fn run(&self) -> Result<u8, Error> {
        own!(value()?)
    }
}

#[requires(true)]
#[ensures(true)]
fn no_exit_contract() -> Result<u8, Error> {
    ensure!(true);
    own!(value()?)
}

#[requires(true)]
#[ensures(ret.is_ok())]
fn visible_or_owned() -> Result<Vec<u8>, Error> {
    let tokens = quote!(value()? return);
    let owned = own!(|| value()?, async { value()? });
    let bound = own!(T: ?Sized);
    let closure = || own!(value()?);
    #[requires(true)]
    #[ensures(true)]
    fn inner() -> Result<u8, Error> {
        own!(value()?)
    }
    let value = new!(Choice::Small { value: value()? });
    let value = data!(Record { value: value()?, ..base()? });
    let value = json!({ "value": format!("{}", ready(bail)) });
    println!("{} {value}", value()?, value = value()?);
    if matches!(value()?, 1 | 2 if value()? > 1) {
        bail!("{}", value()?);
    }
    vec![value()?; 2];
    Ok(vec![value()?, 1])
}
