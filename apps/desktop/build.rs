use std::fs;
use std::path::Path;

fn main() {
    materialize_icons();
    tauri_build::build();
}

/// Window icons are stored as ASCII base64 (`*.b64`) so the public GitHub
/// tree can be published as text. The binary next to each sidecar is what
/// Tauri bundles. Existing binaries are rewritten to match the sidecar.
fn materialize_icons() {
    let icons = Path::new(env!("CARGO_MANIFEST_DIR")).join("icons");
    let names = [
        "32x32.png",
        "128x128.png",
        "128x128@2x.png",
        "icon.png",
        "icon.ico",
        "icon.icns",
        "StoreLogo.png",
        "Square30x30Logo.png",
        "Square44x44Logo.png",
        "Square71x71Logo.png",
        "Square89x89Logo.png",
        "Square107x107Logo.png",
        "Square142x142Logo.png",
        "Square150x150Logo.png",
        "Square284x284Logo.png",
        "Square310x310Logo.png",
    ];
    for name in names {
        let sidecar = icons.join(format!("{name}.b64"));
        let text = fs::read_to_string(&sidecar)
            .unwrap_or_else(|err| panic!("read {}: {err}", sidecar.display()));
        let bytes = decode_base64(&text);
        let out = icons.join(name);
        fs::write(&out, &bytes).unwrap_or_else(|err| panic!("write {}: {err}", out.display()));
    }
}

fn decode_base64(text: &str) -> Vec<u8> {
    let mut alphabet = [0u8; 256];
    for (i, byte) in b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/"
        .iter()
        .enumerate()
    {
        alphabet[*byte as usize] = i as u8;
    }
    let cleaned: Vec<u8> = text
        .bytes()
        .filter(|b| !b.is_ascii_whitespace())
        .filter(|b| *b != b'=')
        .collect();
    let mut out = Vec::with_capacity(cleaned.len() * 3 / 4);
    let mut i = 0;
    while i + 4 <= cleaned.len() {
        let n = (u32::from(alphabet[cleaned[i] as usize]) << 18)
            | (u32::from(alphabet[cleaned[i + 1] as usize]) << 12)
            | (u32::from(alphabet[cleaned[i + 2] as usize]) << 6)
            | u32::from(alphabet[cleaned[i + 3] as usize]);
        out.push((n >> 16) as u8);
        out.push((n >> 8) as u8);
        out.push(n as u8);
        i += 4;
    }
    let rest = &cleaned[i..];
    if rest.len() == 2 {
        let n = (u32::from(alphabet[rest[0] as usize]) << 18)
            | (u32::from(alphabet[rest[1] as usize]) << 12);
        out.push((n >> 16) as u8);
    } else if rest.len() == 3 {
        let n = (u32::from(alphabet[rest[0] as usize]) << 18)
            | (u32::from(alphabet[rest[1] as usize]) << 12)
            | (u32::from(alphabet[rest[2] as usize]) << 6);
        out.push((n >> 16) as u8);
        out.push((n >> 8) as u8);
    }
    out
}
