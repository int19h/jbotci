use jbotci_tree::pretty_debug::RawDebug;

#[bityzba::requires(true)]
#[bityzba::ensures(true)]
fn main() {
    println!("{:#x?}", RawDebug(&255usize));
}
