//! Run the local API without the window.
//!
//!   SPIDER_API_KEY=... cargo run -p orb_api --example serve -- 7717
//!
//! It prints the address and the token, then serves until it is stopped. Calls open
//! sessions on the real service and use credits.

use orb_core::{Config, Sessions, key, server};

fn main() {
    let port = match std::env::args().nth(1).map(|text| text.parse::<u16>()) {
        None => 7717,
        Some(Ok(port)) => port,
        Some(Err(_)) => {
            eprintln!("The port must be a number from 0 to 65535.");
            std::process::exit(2);
        }
    };
    let Some((api_key, source)) = key::load() else {
        eprintln!("Set {} or save a key in the app first.", key::ENV);
        std::process::exit(2);
    };
    let mut config = Config::new(api_key);
    config.server_url = server::from_env(Some(source));
    let sessions = Sessions::new(config).expect("the runtime starts");
    let api = match orb_api::serve(sessions, port) {
        Ok(api) => api,
        Err(error) => {
            eprintln!("Could not listen on port {port}: {error}");
            std::process::exit(1);
        }
    };
    println!("{}", api.url());
    println!("{}", api.token());
    loop {
        std::thread::park();
    }
}
