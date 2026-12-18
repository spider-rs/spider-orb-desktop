//! Open one session without the window, and print what happens.
//!
//!   SPIDER_API_KEY=... cargo run -p orb_core --example session -- https://example.com
//!
//! A browser may follow the address: `auto`, `chrome` or `firefox`.
//!
//! This calls the real service and uses credits. It is the quickest way to see a
//! session work from end to end, and to check a change against the service.

use std::time::{Duration, Instant};

use orb_core::{
    Browser, Command, Config, Reply, Request, SessionOptions, Sessions, Update, key, server,
};

fn main() {
    let url = std::env::args()
        .nth(1)
        .unwrap_or_else(|| "https://example.com".to_owned());
    let browser = match std::env::args().nth(2).as_deref() {
        None | Some("auto") => Browser::Auto,
        Some("chrome") => Browser::Chrome,
        Some("firefox") => Browser::Firefox,
        Some(other) => {
            eprintln!("There is no browser named {other}.");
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
    let mut updates = sessions.subscribe();

    let started = Instant::now();
    let id = match sessions.open(SessionOptions {
        url: Some(url),
        browser,
        ..SessionOptions::default()
    }) {
        Ok(id) => id,
        Err(error) => {
            eprintln!("{error}");
            std::process::exit(1);
        }
    };

    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_time()
        .build()
        .expect("a runtime for this example");
    let failed = runtime.block_on(async {
        match sessions.ready(id).await {
            Ok(snapshot) => println!(
                "ready in {:.1}s: {} \"{}\" on {}",
                started.elapsed().as_secs_f32(),
                snapshot.url,
                snapshot.title,
                snapshot.browser
            ),
            Err(error) => {
                println!("failed: {error}");
                return true;
            }
        }

        // Watch pictures arrive for a few seconds.
        let mut frames = 0;
        let until = Instant::now() + Duration::from_secs(4);
        while let Ok(Some(update)) = tokio::time::timeout_at(until.into(), updates.next()).await {
            if update == Update::Frame(id) {
                frames += 1;
            }
        }
        match sessions.frame(id) {
            Some(frame) => println!(
                "{frames} pictures in 4s; the newest is {:?}, {} bytes, {}x{}",
                frame.format,
                frame.bytes.len(),
                frame.width,
                frame.height
            ),
            None => println!("no picture arrived in 4s"),
        }

        // The window resizes the remote page to fit its own area. Do the same once.
        sessions.send(
            id,
            Command::Resize {
                width: 1440,
                height: 900,
            },
        );
        tokio::time::sleep(Duration::from_secs(3)).await;
        if let Some(frame) = sessions.frame(id) {
            println!(
                "after a resize to 1440x900 the picture is {}x{}",
                frame.width, frame.height
            );
        }
        sessions.send(id, Command::SetLive(false));

        for request in [Request::Html, Request::Screenshot, Request::Scrape] {
            let name = format!("{request:?}");
            match sessions.request(id, request).await {
                Ok(Reply::Html(html)) => println!("{name}: {} bytes", html.len()),
                Ok(Reply::Screenshot(png)) => println!("{name}: {} bytes", png.len()),
                Ok(Reply::Scrape(data)) => println!("{name}: {data}"),
                Err(error) => println!("{name} failed: {error}"),
            }
        }

        sessions.send(id, Command::Close);
        tokio::time::sleep(Duration::from_secs(2)).await;
        false
    });

    if let Some(snapshot) = sessions.get(id) {
        println!(
            "ended as {:?}; credits used {:?}, credits left {:?}",
            snapshot.state, snapshot.credits_used, snapshot.credits_left
        );
    }
    for line in sessions.log(id) {
        println!("  {:?}: {}", line.kind, line.text);
    }
    std::process::exit(i32::from(failed));
}
