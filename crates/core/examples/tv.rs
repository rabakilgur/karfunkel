//! Two TVs on this computer to try casting with: `cargo run -p karfunkel-core --example tv`, then start a debug build of Karfunkel with the environment variable `KARFUNKEL_SHARE_LOCAL` set.
//!
//! They show nothing, but print what they are told. Lines typed here are the TV's own remote: `pause`, `play`, `stop`, `volume 30`, `status` and `unplug`, for the Chromecast, or for the other one with `dlna` in front. With `-- hisense`, there is only that one, and it acts like a TV by Hisense.

#[path = "../tests/tv/mod.rs"]
mod tv;

fn main() {
    // SAFETY: there is only this thread so far.
    unsafe { std::env::set_var("TV_PRINT", "1") };
    let (living, bedroom) = (tv::chromecast(), tv::dlna("video/mp4 video/mpeg audio/mpeg"));
    // One address is one TV, but these two share theirs.
    let mut only = std::env::args().nth(1);
    if only.as_deref() == Some("hisense") {
        bedroom.screen().vidaa = true;
        only = Some("dlna".into());
    }
    let shows = |name| only.as_deref().is_none_or(|only| only == name);
    tv::announce(
        shows("chromecast").then_some(&living),
        shows("dlna").then_some(&bedroom),
        // Two of these programs can run at once if each shows only one.
        (if shows("chromecast") { 15353 } else { 0 }, if shows("dlna") { 11900 } else { 0 }),
    );
    println!("ready");
    for line in std::io::stdin().lines().map_while(Result::ok) {
        let (tv, order) = line.strip_prefix("dlna ").map_or((&living, &*line), |order| (&bedroom, order));
        match order.split_once(' ').unwrap_or((order, "")) {
            ("pause", _) => tv.screen().remote("PAUSED"),
            ("play", _) => tv.screen().remote("PLAYING"),
            ("stop", _) => tv.screen().remote("IDLE"),
            ("volume", volume) => tv.screen().set_volume(volume.parse().unwrap_or(50.)),
            ("status", _) => {
                let screen = tv.screen();
                println!(
                    "status {} {:.1} volume {} muted {} shown {:?} {:?}",
                    screen.state,
                    screen.time(),
                    screen.volume,
                    screen.muted,
                    screen.shown,
                    screen.url
                );
            }
            ("unplug", _) => tv.unplug(),
            _ => println!("unknown: {order}"),
        }
    }
}
