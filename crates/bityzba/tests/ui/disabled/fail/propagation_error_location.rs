// The compiler reports a wrong `?` at the place that the author wrote.
use bityzba::{ensures, new};

struct Ticket;

fn ticket() -> Result<Ticket, String> {
    Ok(Ticket)
}

#[ensures(ret > 0)]
fn no_propagation_in_the_result() -> u8 {
    Some(1)?
}

#[ensures(ret.is_ok())]
fn no_propagation_in_the_operand() -> Result<u8, String> {
    5u8?;
    Ok(1)
}

#[ensures(ret.is_ok())]
fn no_conversion_of_the_error() -> Result<u8, u32> {
    "1".parse::<u8>()?;
    Ok(1)
}

#[ensures(ret.is_ok())]
fn wrong_type_of_the_value() -> Result<u8, String> {
    let _ticket: u8 = ticket()?;
    Ok(1)
}

#[ensures(false)]
fn no_propagation_without_a_result() -> ! {
    ticket()?;
    panic!()
}

#[ensures(ret.is_ok())]
fn wrong_type_in_a_macro() -> Result<String, String> {
    Ok(format!("{}", ticket()?))
}

#[bityzba::invariant(*value > 0)]
struct Positive {
    value: u8,
}

#[ensures(ret.is_ok())]
fn field_in_a_closure() -> Result<Positive, String> {
    Ok(new!(Positive {
        value: Err(String::new())?
    }))
}

fn main() {}
