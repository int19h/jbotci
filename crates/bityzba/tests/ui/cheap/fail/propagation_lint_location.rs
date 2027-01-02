// A rewritten `?` or `return` keeps the lints of the plain form and their place.
#![deny(unused)]

use bityzba::ensures;

#[must_use]
pub struct Ticket;

pub fn ticket() -> Result<Ticket, String> {
    Ok(Ticket)
}

#[ensures(ret.is_ok())]
pub fn unused_value() -> Result<u8, String> {
    ticket()?;
    Ok(1)
}

#[ensures(ret.is_ok())]
pub fn unreachable_after_return() -> Result<u8, String> {
    return Ok(1);
    let _ = ticket()?;
}

#[ensures(ret.is_ok())]
pub fn unreachable_after_propagation() -> Result<u8, String> {
    Err::<std::convert::Infallible, _>(String::new())?;
    Ok(1)
}

fn main() {}
