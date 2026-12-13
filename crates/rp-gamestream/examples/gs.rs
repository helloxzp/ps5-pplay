//! Try a GameStream host (Sunshine) by hand:
//!   cargo run -p rp-gamestream --example gs -- <host ip>          what the host says
//!   cargo run -p rp-gamestream --example gs -- <host ip> pair     pair, with a PIN to type there
//! The client identity and the paired host certificates live in ~/.config/rp/gamestream.

use std::net::IpAddr;
use std::path::PathBuf;

fn main() -> Result<(), String> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let host: IpAddr = args.first().and_then(|a| a.parse().ok()).ok_or("usage: gs <host ip> [pair]")?;
    let dir = PathBuf::from(std::env::var_os("HOME").unwrap_or_default()).join(".config/rp/gamestream");
    let id = rp_gamestream::Identity::load_or_create(&dir)?;
    let info = rp_gamestream::http::server_info(host, &id)?;
    println!("{info:#?}");
    if args.get(1).map(String::as_str) == Some("pair") {
        let mut n = [0u8; 2];
        getrandom::fill(&mut n).map_err(|e| e.to_string())?;
        let pin = format!("{:04}", u16::from_le_bytes(n) % 10_000);
        println!("Type PIN {pin} into {} (Sunshine's web page, PIN tab).", info.hostname);
        let cert = rp_gamestream::http::pair(host, &id, &pin, "Couchjet")?;
        let kept = dir.join(format!("{}.pem", info.unique_id));
        std::fs::write(&kept, cert).map_err(|e| e.to_string())?;
        println!("Paired. Host certificate kept in {}", kept.display());
    }
    Ok(())
}
