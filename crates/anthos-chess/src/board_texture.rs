use std::sync::{Arc, LazyLock};

use gpui::{Hsla, RenderImage, Rgba};
use image::{Frame, RgbaImage};
use smallvec::smallvec;

const BOARD_TEX_SIZE: u32 = 1024;
const SQUARE_TEX_PX: u32 = BOARD_TEX_SIZE / 8;
const CHECK_GLOW_SIZE: u32 = 128;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum BoardStyle {
    #[default]
    Walnut,
    Tournament,
    Slate,
    Obsidian,
}

impl BoardStyle {
    pub const ALL: [Self; 4] = [Self::Walnut, Self::Tournament, Self::Slate, Self::Obsidian];

    pub fn label(self) -> &'static str {
        match self {
            Self::Walnut => "Walnut",
            Self::Tournament => "Green",
            Self::Slate => "Slate",
            Self::Obsidian => "Obsidian",
        }
    }

    pub fn index(self) -> usize {
        match self {
            Self::Walnut => 0,
            Self::Tournament => 1,
            Self::Slate => 2,
            Self::Obsidian => 3,
        }
    }

    pub fn bezel_color(self) -> Hsla {
        match self {
            Self::Walnut => rgba_u8(59, 36, 22),
            Self::Tournament => rgba_u8(40, 56, 33),
            Self::Slate => rgba_u8(30, 38, 51),
            Self::Obsidian => rgba_u8(20, 23, 30),
        }
    }

    pub fn bezel_trim_color(self) -> Hsla {
        match self {
            Self::Walnut => rgba_u8(168, 128, 86),
            Self::Tournament => rgba_u8(152, 174, 124),
            Self::Slate => rgba_u8(116, 138, 166),
            Self::Obsidian => rgba_u8(86, 94, 114),
        }
    }

    pub fn coord_color(self, is_light: bool) -> Hsla {
        match (self, is_light) {
            (Self::Walnut, true) => rgba_u8(116, 74, 46),
            (Self::Walnut, false) => rgba_u8(236, 219, 187),
            (Self::Tournament, true) => rgba_u8(88, 122, 62),
            (Self::Tournament, false) => rgba_u8(236, 236, 206),
            (Self::Slate, true) => rgba_u8(74, 96, 124),
            (Self::Slate, false) => rgba_u8(226, 232, 240),
            (Self::Obsidian, true) => rgba_u8(34, 38, 48),
            (Self::Obsidian, false) => rgba_u8(162, 170, 186),
        }
    }
}

fn rgba_u8(r: u8, g: u8, b: u8) -> Hsla {
    Rgba {
        r: r as f32 / 255.0,
        g: g as f32 / 255.0,
        b: b as f32 / 255.0,
        a: 1.0,
    }
    .into()
}

fn hash2(x: i32, y: i32, seed: u32) -> f32 {
    let mut n = (x as u32)
        .wrapping_mul(374_761_393)
        .wrapping_add((y as u32).wrapping_mul(668_265_263))
        .wrapping_add(seed.wrapping_mul(1_442_695_041));
    n = (n ^ (n >> 13)).wrapping_mul(1_274_126_177);
    n ^= n >> 16;
    (n & 0x00FF_FFFF) as f32 / 16_777_215.0
}

fn smoothstep(t: f32) -> f32 {
    t * t * (3.0 - 2.0 * t)
}

fn value_noise(x: f32, y: f32, seed: u32) -> f32 {
    let ix = x.floor() as i32;
    let iy = y.floor() as i32;
    let fx = smoothstep(x - ix as f32);
    let fy = smoothstep(y - iy as f32);

    let a = hash2(ix, iy, seed);
    let b = hash2(ix + 1, iy, seed);
    let c = hash2(ix, iy + 1, seed);
    let d = hash2(ix + 1, iy + 1, seed);

    let ab = a + (b - a) * fx;
    let cd = c + (d - c) * fx;
    ab + (cd - ab) * fy
}

fn fbm(x: f32, y: f32, seed: u32) -> f32 {
    let mut sum = 0.0;
    let mut amp = 0.5;
    let mut freq = 1.0;
    for oct in 0..4u32 {
        sum += amp * value_noise(x * freq, y * freq, seed.wrapping_add(oct * 97));
        freq *= 2.03;
        amp *= 0.5;
    }
    sum
}

fn square_sample(
    style: BoardStyle,
    is_light: bool,
    row: u32,
    col: u32,
    lx: f32,
    ly: f32,
) -> [u8; 3] {
    let tile_seed = (row * 17 + col * 31 + style.index() as u32 * 113) ^ 0x9E37_79B9;
    let grain_dir = if style == BoardStyle::Walnut {
        // Alternate slight veneer offset per square while keeping rich horizontal cathedral grain
        let sx = (tile_seed % 71) as f32 * 0.7;
        let sy = ((tile_seed / 7) % 53) as f32 * 0.9;
        let warp = fbm(lx * 2.4 + sx, ly * 5.2 + sy, tile_seed) * 3.6;
        let fine = fbm(lx * 14.0 + sx, ly * 28.0 + sy, tile_seed + 19);
        let ring = ((ly * 11.5 + sy + warp) * std::f32::consts::PI).sin() * 0.5 + 0.5;
        ring * 0.68 + fine * 0.32
    } else if style == BoardStyle::Obsidian {
        let sx = (tile_seed % 47) as f32 * 0.5;
        let sy = ((tile_seed / 5) % 61) as f32 * 0.5;
        let vein_n = fbm(lx * 3.2 + lx * 1.4 + sx, ly * 3.2 + sy, tile_seed);
        let streak = ((lx * 4.2 + ly * 3.1 + vein_n * 3.2) * std::f32::consts::PI)
            .sin()
            .abs();
        (1.0 - streak).powf(4.0) * 0.55 + vein_n * 0.45
    } else if style == BoardStyle::Slate {
        let sx = (tile_seed % 37) as f32 * 0.4;
        let sy = ((tile_seed / 3) % 41) as f32 * 0.4;
        fbm((lx + ly * 0.35) * 6.5 + sx, (ly - lx * 0.2) * 6.5 + sy, tile_seed)
    } else {
        // Matte broadcast tournament weave: very subtle organic texture
        let n1 = value_noise(lx * 34.0 + col as f32 * 3.1, ly * 34.0 + row as f32 * 2.7, tile_seed);
        let n2 = value_noise(lx * 10.0, ly * 10.0, tile_seed + 11);
        n1 * 0.55 + n2 * 0.45
    };

    let (base, alt, strength, edge_tint): ([f32; 3], [f32; 3], f32, f32) = match (style, is_light) {
        (BoardStyle::Walnut, true) => ([236.0, 217.0, 182.0], [216.0, 188.0, 144.0], 1.0, 0.92),
        (BoardStyle::Walnut, false) => ([142.0, 91.0, 58.0], [108.0, 64.0, 39.0], 1.0, 0.85),
        (BoardStyle::Tournament, true) => ([238.0, 238.0, 210.0], [229.0, 230.0, 198.0], 0.45, 0.96),
        (BoardStyle::Tournament, false) => ([115.0, 149.0, 82.0], [103.0, 136.0, 72.0], 0.55, 0.90),
        (BoardStyle::Slate, true) => ([223.0, 230.0, 239.0], [207.0, 216.0, 228.0], 0.65, 0.94),
        (BoardStyle::Slate, false) => ([94.0, 120.0, 153.0], [78.0, 102.0, 134.0], 0.72, 0.88),
        (BoardStyle::Obsidian, true) => ([78.0, 85.0, 101.0], [92.0, 100.0, 118.0], 0.78, 0.90),
        (BoardStyle::Obsidian, false) => ([41.0, 46.0, 58.0], [56.0, 62.0, 78.0], 0.82, 0.84),
    };

    let t = (grain_dir * strength).clamp(0.0, 1.0);
    // Subtle square center lighting falloff + clean marquetry seam at tile edges
    let dx = (lx - 0.5).abs() * 2.0;
    let dy = (ly - 0.5).abs() * 2.0;
    let vignette = 1.0 - (dx * dx + dy * dy) * 0.025;
    let near_seam = lx * SQUARE_TEX_PX as f32 <= 1.0 || ly * SQUARE_TEX_PX as f32 <= 1.0;
    let seam_mul = if near_seam { edge_tint } else { 1.0 };

    // Tiny deterministic veneer brightness shift per tile (+/- 1.5%)
    let tile_var = 0.985 + hash2(col as i32, row as i32, 777) * 0.03;

    let r = (base[0] + (alt[0] - base[0]) * t) * vignette * seam_mul * tile_var;
    let g = (base[1] + (alt[1] - base[1]) * t) * vignette * seam_mul * tile_var;
    let b = (base[2] + (alt[2] - base[2]) * t) * vignette * seam_mul * tile_var;

    [
        b.clamp(0.0, 255.0) as u8,
        g.clamp(0.0, 255.0) as u8,
        r.clamp(0.0, 255.0) as u8,
    ]
}

fn generate_board_texture(style: BoardStyle) -> Arc<RenderImage> {
    let w = BOARD_TEX_SIZE as usize;
    let mut bgra = vec![0u8; w * w * 4];

    for y in 0..BOARD_TEX_SIZE {
        let row = y / SQUARE_TEX_PX;
        let ly = (y % SQUARE_TEX_PX) as f32 / SQUARE_TEX_PX as f32;
        for x in 0..BOARD_TEX_SIZE {
            let col = x / SQUARE_TEX_PX;
            let lx = (x % SQUARE_TEX_PX) as f32 / SQUARE_TEX_PX as f32;
            let is_light = (row + col) % 2 == 0;
            let [b, g, r] = square_sample(style, is_light, row, col, lx, ly);
            let idx = (y as usize * w + x as usize) * 4;
            bgra[idx] = b;
            bgra[idx + 1] = g;
            bgra[idx + 2] = r;
            bgra[idx + 3] = 255;
        }
    }

    let img = RgbaImage::from_raw(BOARD_TEX_SIZE, BOARD_TEX_SIZE, bgra)
        .expect("1024x1024 BGRA buffer size matches");
    Arc::new(RenderImage::new(smallvec![Frame::new(img)]))
}

fn generate_check_glow() -> Arc<RenderImage> {
    let sz = CHECK_GLOW_SIZE as usize;
    let mut bgra = vec![0u8; sz * sz * 4];
    let half = CHECK_GLOW_SIZE as f32 * 0.5;

    for y in 0..CHECK_GLOW_SIZE {
        for x in 0..CHECK_GLOW_SIZE {
            let dx = (x as f32 + 0.5 - half) / half;
            let dy = (y as f32 + 0.5 - half) / half;
            let dist = (dx * dx + dy * dy).sqrt().clamp(0.0, 1.0);
            let alpha = ((1.0 - dist).powf(1.85) * 235.0).clamp(0.0, 255.0) as u8;
            let idx = (y as usize * sz + x as usize) * 4;
            // Straight BGRA8 crimson danger glow (#DC2626 -> #EF4444 core)
            let hot = (1.0 - dist).clamp(0.0, 1.0);
            bgra[idx] = (38.0 + hot * 42.0) as u8;
            bgra[idx + 1] = (28.0 + hot * 48.0) as u8;
            bgra[idx + 2] = (210.0 + hot * 45.0) as u8;
            bgra[idx + 3] = alpha;
        }
    }

    let img = RgbaImage::from_raw(CHECK_GLOW_SIZE, CHECK_GLOW_SIZE, bgra)
        .expect("128x128 glow BGRA buffer size matches");
    Arc::new(RenderImage::new(smallvec![Frame::new(img)]))
}

static BOARD_TEXTURES: LazyLock<[Arc<RenderImage>; 4]> = LazyLock::new(|| {
    [
        generate_board_texture(BoardStyle::Walnut),
        generate_board_texture(BoardStyle::Tournament),
        generate_board_texture(BoardStyle::Slate),
        generate_board_texture(BoardStyle::Obsidian),
    ]
});

static CHECK_GLOW_SPRITE: LazyLock<Arc<RenderImage>> = LazyLock::new(generate_check_glow);

pub fn board_texture(style: BoardStyle) -> Arc<RenderImage> {
    BOARD_TEXTURES[style.index()].clone()
}

pub fn check_glow_sprite() -> Arc<RenderImage> {
    CHECK_GLOW_SPRITE.clone()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn all_board_textures_and_check_glow_generate_valid_bgra() {
        for style in BoardStyle::ALL {
            let tex = board_texture(style);
            let sz = tex.size(0);
            assert_eq!(sz.width.0, 1024);
            assert_eq!(sz.height.0, 1024);
        }
        let glow = check_glow_sprite();
        let gsz = glow.size(0);
        assert_eq!(gsz.width.0, 128);
        assert_eq!(gsz.height.0, 128);
    }
}
