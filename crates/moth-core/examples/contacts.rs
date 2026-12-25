//! Prints how many contacts the store yields and the suggestions for a text.
use moth_core::model::{contacts, suggest};
use moth_core::store::Store;

fn main() {
    let typed = std::env::args().nth(1).unwrap_or_default();
    let store = Store::open(&Store::default_path().unwrap()).unwrap();
    let messages = store.messages().unwrap();
    let list = contacts(&messages, &[]);
    println!("{} messages, {} contacts", messages.len(), list.len());
    for c in suggest(&list, &typed, 4) {
        println!("  {} <{}>", c.display(), c.email);
    }
}
