//! The bank of pictures a user can choose as their own ("Choose a
//! picture"): illustrations built into the app, 256 x 256 PNGs, sent to
//! the server as they are.

/// In the order they are shown.
pub const NAMES: [&str; 16] =
    ["fox", "cat", "owl", "panda", "bear", "rabbit", "penguin", "lion", "frog", "koala", "robot", "astronaut", "alien", "dragon", "ghost", "monster"];

const PNGS: [&[u8]; 16] = [
    include_bytes!("../ui/avatars/fox.png"),
    include_bytes!("../ui/avatars/cat.png"),
    include_bytes!("../ui/avatars/owl.png"),
    include_bytes!("../ui/avatars/panda.png"),
    include_bytes!("../ui/avatars/bear.png"),
    include_bytes!("../ui/avatars/rabbit.png"),
    include_bytes!("../ui/avatars/penguin.png"),
    include_bytes!("../ui/avatars/lion.png"),
    include_bytes!("../ui/avatars/frog.png"),
    include_bytes!("../ui/avatars/koala.png"),
    include_bytes!("../ui/avatars/robot.png"),
    include_bytes!("../ui/avatars/astronaut.png"),
    include_bytes!("../ui/avatars/alien.png"),
    include_bytes!("../ui/avatars/dragon.png"),
    include_bytes!("../ui/avatars/ghost.png"),
    include_bytes!("../ui/avatars/monster.png"),
];

/// Picture `n`'s file, as sent to the server.
pub fn png(n: usize) -> Option<&'static [u8]> {
    PNGS.get(n).copied()
}

/// Picture `n`, scaled to `size` (the renderer doesn't filter what it
/// scales); empty if there is none.
pub fn image(n: usize, size: (u32, u32)) -> slint::Image {
    let Some(data) = png(n) else { return slint::Image::default() };
    match image::load_from_memory(data) {
        Ok(i) => {
            let i = i.resize_exact(size.0, size.1, image::imageops::FilterType::CatmullRom).into_rgba8();
            slint::Image::from_rgba8(slint::SharedPixelBuffer::clone_from_slice(i.as_raw(), i.width(), i.height()))
        }
        Err(e) => {
            log::error!("jellyfin: the built-in picture {} is damaged: {e}", NAMES[n]);
            slint::Image::default()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_picture_is_a_square_png() {
        for (n, name) in NAMES.iter().enumerate() {
            let data = png(n).unwrap();
            assert!(data.starts_with(b"\x89PNG"), "{name}");
            let i = image::load_from_memory(data).unwrap();
            assert_eq!((i.width(), i.height()), (256, 256), "{name}");
            assert!(data.len() < 200_000, "{name}: {} bytes to send", data.len());
        }
        assert_eq!(png(NAMES.len()), None);
    }
}
