use std::sync::{Arc, LazyLock};

use chess_core::{Color, Piece};
use gpui::{
    canvas, div, prelude::*, App, Bounds, Corners, IntoElement, Pixels, RenderImage, RenderOnce,
    Window,
};
use image::{Frame, RgbaImage};
use resvg::{tiny_skia, usvg};
use smallvec::smallvec;

const PIECE_SPRITE_PX: u32 = 256;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum PieceStyle {
    #[default]
    Sculpted,
    Tournament,
}

impl PieceStyle {
    pub const ALL: [Self; 2] = [Self::Sculpted, Self::Tournament];

    pub fn label(self) -> &'static str {
        match self {
            Self::Sculpted => "Sculpted",
            Self::Tournament => "Tournament",
        }
    }

    pub fn index(self) -> usize {
        match self {
            Self::Sculpted => 0,
            Self::Tournament => 1,
        }
    }
}

struct Palette {
    hi: &'static str,
    mid: &'static str,
    dark: &'static str,
    base_hi: &'static str,
    base_dark: &'static str,
    stroke: &'static str,
    carve: &'static str,
    sheen: &'static str,
    shadow_alpha: &'static str,
    stroke_w: &'static str,
}

fn palette(style: PieceStyle, color: Color) -> Palette {
    match (style, color) {
        (PieceStyle::Sculpted, Color::White) => Palette {
            hi: "#FFFDF7",
            mid: "#EFE1C4",
            dark: "#C7AE85",
            base_hi: "#F7ECD5",
            base_dark: "#B89A6C",
            stroke: "#2B2118",
            carve: "#5E4936",
            sheen: "#FFFFFF",
            shadow_alpha: "0.34",
            stroke_w: "1.45",
        },
        (PieceStyle::Sculpted, Color::Black) => Palette {
            hi: "#5A6378",
            mid: "#2B303D",
            dark: "#12151C",
            base_hi: "#3B4252",
            base_dark: "#0C0E13",
            stroke: "#07080B",
            carve: "#D7DFEE",
            sheen: "#AAB6CE",
            shadow_alpha: "0.42",
            stroke_w: "1.45",
        },
        (PieceStyle::Tournament, Color::White) => Palette {
            hi: "#FFFFFF",
            mid: "#F4F1EA",
            dark: "#DCD5C7",
            base_hi: "#FFFFFF",
            base_dark: "#CFC7B6",
            stroke: "#18181B",
            carve: "#27272A",
            sheen: "#FFFFFF",
            shadow_alpha: "0.26",
            stroke_w: "1.75",
        },
        (PieceStyle::Tournament, Color::Black) => Palette {
            hi: "#494E5C",
            mid: "#272A33",
            dark: "#16181F",
            base_hi: "#3B404D",
            base_dark: "#111318",
            stroke: "#090A0D",
            carve: "#ECEFF4",
            sheen: "#8F9BB3",
            shadow_alpha: "0.32",
            stroke_w: "1.75",
        },
    }
}

fn defs_svg(p: &Palette) -> String {
    format!(
        r##"<defs>
  <linearGradient id="body" x1="16%" y1="10%" x2="86%" y2="92%">
    <stop offset="0%" stop-color="{hi}"/>
    <stop offset="48%" stop-color="{mid}"/>
    <stop offset="100%" stop-color="{dark}"/>
  </linearGradient>
  <linearGradient id="pedestal" x1="12%" y1="0%" x2="88%" y2="0%">
    <stop offset="0%" stop-color="{base_hi}"/>
    <stop offset="55%" stop-color="{mid}"/>
    <stop offset="100%" stop-color="{base_dark}"/>
  </linearGradient>
  <radialGradient id="orb" cx="34%" cy="28%" r="70%">
    <stop offset="0%" stop-color="{sheen}"/>
    <stop offset="32%" stop-color="{hi}"/>
    <stop offset="76%" stop-color="{mid}"/>
    <stop offset="100%" stop-color="{dark}"/>
  </radialGradient>
  <radialGradient id="ground" cx="50%" cy="50%" r="50%">
    <stop offset="0%" stop-color="#000000" stop-opacity="{sa}"/>
    <stop offset="68%" stop-color="#000000" stop-opacity="0.14"/>
    <stop offset="100%" stop-color="#000000" stop-opacity="0"/>
  </radialGradient>
</defs>"##,
        hi = p.hi,
        mid = p.mid,
        dark = p.dark,
        base_hi = p.base_hi,
        base_dark = p.base_dark,
        sheen = p.sheen,
        sa = p.shadow_alpha,
    )
}

fn build_piece_svg(style: PieceStyle, color: Color, piece: Piece) -> String {
    let p = palette(style, color);
    let defs = defs_svg(&p);
    let sw = p.stroke_w;
    let st = p.stroke;
    let cv = p.carve;
    let sh = p.sheen;
    let drk = p.dark;

    let body = match piece {
        Piece::Pawn => format!(
            r##"<ellipse cx="22.8" cy="40.2" rx="13.2" ry="3.4" fill="url(#ground)"/>
<g transform="translate(0.9, 1.3)" opacity="0.22">
  <path d="M22.5 9c-2.21 0-4 1.79-4 4 0 .89.29 1.71.78 2.38C17.33 16.5 16 18.59 16 21c0 2.03.94 3.84 2.41 5.03-3 1.06-7.41 5.55-7.41 13.47h23c0-7.92-4.41-12.41-7.41-13.47 1.47-1.19 2.41-3 2.41-5.03 0-2.41-1.33-4.5-3.28-5.62.49-.67.78-1.49.78-2.38 0-2.21-1.79-4-4-4z" fill="#000000"/>
</g>
<path d="M11 39.5c0-7.92 4.41-12.41 7.41-13.47C16.94 24.84 16 23.03 16 21c0-2.41 1.33-4.5 3.28-5.62C18.79 14.71 18.5 13.89 18.5 13c0-2.21 1.79-4 4-4s4 1.79 4 4c0 .89-.29 1.71-.78 2.38C27.67 16.5 29 18.59 29 21c0 2.03-.94 3.84-2.41 5.03C29.59 27.09 34 31.58 34 39.5z" fill="url(#body)" stroke="{st}" stroke-width="{sw}" stroke-linecap="round" stroke-linejoin="round"/>
<circle cx="22.5" cy="12.8" r="3.9" fill="url(#orb)" stroke="{st}" stroke-width="{sw}"/>
<ellipse cx="22.5" cy="26.1" rx="6.6" ry="1.45" fill="url(#pedestal)" stroke="{st}" stroke-width="1.15"/>
<rect x="10.4" y="36.2" width="24.2" height="3.6" rx="1.6" fill="url(#pedestal)" stroke="{st}" stroke-width="{sw}"/>
<path d="M15.4 33.8c1.1-3.1 2.9-5.2 4.8-6.2" fill="none" stroke="{sh}" stroke-width="1.25" stroke-linecap="round" opacity="0.52"/>
<path d="M17.5 19.3c.7-1.6 2-2.7 3.7-3.1" fill="none" stroke="{sh}" stroke-width="1.1" stroke-linecap="round" opacity="0.48"/>"##
        ),
        Piece::Knight => format!(
            r##"<ellipse cx="22.8" cy="40.4" rx="15.0" ry="3.4" fill="url(#ground)"/>
<g transform="translate(0.9, 1.3)" opacity="0.24">
  <path d="M22 10c10.5 1 16.5 8 16 29H15c0-9 10-6.5 8-21z" fill="#000000"/>
  <path d="M24 18c.38 2.91-5.55 7.37-8 9-3 2-2.82 4.34-5 4-1.042-.94 1.41-3.04 0-3-1 0 .19 1.23-1 2-1 0-4.003 1-4-4 0-2 6-12 6-12s1.89-1.9 2-3.5c-.73-.994-.5-2-.5-3 1-1 3 2.5 3 2.5h2s.78-1.992 2.5-3c1 0 1 3 1 3z" fill="#000000"/>
</g>
<path d="M22 10c10.5 1 16.5 8 16 29H15c0-9 10-6.5 8-21" fill="url(#body)" stroke="{st}" stroke-width="{sw}" stroke-linecap="round" stroke-linejoin="round"/>
<path d="M24 18c.38 2.91-5.55 7.37-8 9-3 2-2.82 4.34-5 4-1.042-.94 1.41-3.04 0-3-1 0 .19 1.23-1 2-1 0-4.003 1-4-4 0-2 6-12 6-12s1.89-1.9 2-3.5c-.73-.994-.5-2-.5-3 1-1 3 2.5 3 2.5h2s.78-1.992 2.5-3c1 0 1 3 1 3" fill="url(#body)" stroke="{st}" stroke-width="{sw}" stroke-linecap="round" stroke-linejoin="round"/>
<path d="M24.55 10.4l-.45 1.45.5.15c3.15 1 5.65 2.49 7.9 6.75S35.75 29.06 35.25 39l-.05.5h2.25l.05-.5c.5-10.06-.88-16.85-3.25-21.34-2.37-4.49-5.79-6.64-9.19-7.16l-.51-.1z" fill="{cv}" opacity="0.88"/>
<rect x="12.2" y="36.2" width="26.5" height="3.6" rx="1.6" fill="url(#pedestal)" stroke="{st}" stroke-width="{sw}"/>
<circle cx="15.0" cy="15.5" r="1.25" fill="{cv}" stroke="{st}" stroke-width="0.6"/>
<path d="M9.6 25.4c.5-.6 1-.8 1.5-.3" fill="none" stroke="{cv}" stroke-width="1.2" stroke-linecap="round"/>
<path d="M14.0 13.8c-1.8 2.6-3.7 5.8-5.1 9.0" fill="none" stroke="{sh}" stroke-width="1.2" stroke-linecap="round" opacity="0.48"/>"##
        ),
        Piece::Bishop => format!(
            r##"<ellipse cx="22.8" cy="40.2" rx="14.2" ry="3.4" fill="url(#ground)"/>
<g transform="translate(0.9, 1.3)" opacity="0.22">
  <path d="M9 36c3.39-.97 10.11.43 13.5-2 3.39 2.43 10.11 1.03 13.5 2 0 0 1.65.54 3 2-.68.97-1.65.99-3 .5-3.39-.97-10.11.46-13.5-1-3.39 1.46-10.11.03-13.5 1-1.354.49-2.323.47-3-.5 1.354-1.94 3-2 3-2z" fill="#000000"/>
  <path d="M15 32c2.5 2.5 12.5 2.5 15 0 .5-1.5 0-2 0-2 0-2.5-2.5-4-2.5-4 5.5-1.5 6-11.5-5-15.5-11 4-10.5 14-5 15.5 0 0-2.5 1.5-2.5 4 0 0-.5.5 0 2z" fill="#000000"/>
  <circle cx="22.5" cy="8" r="2.6" fill="#000000"/>
</g>
<path d="M9 36c3.39-.97 10.11.43 13.5-2 3.39 2.43 10.11 1.03 13.5 2 0 0 1.65.54 3 2-.68.97-1.65.99-3 .5-3.39-.97-10.11.46-13.5-1-3.39 1.46-10.11.03-13.5 1-1.354.49-2.323.47-3-.5 1.354-1.94 3-2 3-2z" fill="url(#pedestal)" stroke="{st}" stroke-width="{sw}" stroke-linecap="round" stroke-linejoin="round"/>
<path d="M15 32c2.5 2.5 12.5 2.5 15 0 .5-1.5 0-2 0-2 0-2.5-2.5-4-2.5-4 5.5-1.5 6-11.5-5-15.5-11 4-10.5 14-5 15.5 0 0-2.5 1.5-2.5 4 0 0-.5.5 0 2z" fill="url(#body)" stroke="{st}" stroke-width="{sw}" stroke-linecap="round" stroke-linejoin="round"/>
<circle cx="22.5" cy="8" r="2.6" fill="url(#orb)" stroke="{st}" stroke-width="{sw}"/>
<path d="M17.5 26h10M15 30h15m-7.5-14.5v5M20 18h5" fill="none" stroke="{cv}" stroke-width="1.5" stroke-linecap="round"/>
<path d="M16.4 17.5c.8-2.2 2.2-4 4.1-5.2" fill="none" stroke="{sh}" stroke-width="1.25" stroke-linecap="round" opacity="0.52"/>"##
        ),
        Piece::Rook => format!(
            r##"<ellipse cx="22.8" cy="40.3" rx="14.5" ry="3.4" fill="url(#ground)"/>
<g transform="translate(0.9, 1.3)" opacity="0.22">
  <path d="M9 39h27v-3H9v3zM12 36v-4h21v4H12zM11 14V9h4v2h5V9h5v2h5V9h4v5l-3 3v12.5l3 2.5H11l3-2.5V17l-3-3z" fill="#000000"/>
</g>
<path d="M14 29.5v-13h17v13H14z" fill="url(#body)" stroke="{st}" stroke-width="{sw}" stroke-linejoin="round"/>
<path d="M14 16.5L11 14h23l-3 2.5H14zM11 14V9h4v2h5V9h5v2h5V9h4v5H11z" fill="url(#body)" stroke="{st}" stroke-width="{sw}" stroke-linejoin="round"/>
<path d="M12.5 32l1.5-2.5h17l1.5 2.5h-20zM12 36v-4h21v4H12zM9 39h27v-3H9v3z" fill="url(#pedestal)" stroke="{st}" stroke-width="{sw}" stroke-linejoin="round"/>
<path d="M12.2 35.5h20.6M13.3 31.8h18.4M14.2 29.5h16.6M14.2 16.5h16.6M11.3 14h22.4" fill="none" stroke="{cv}" stroke-width="1.2" stroke-linecap="round"/>
<path d="M16.2 18.2v9.5" fill="none" stroke="{sh}" stroke-width="1.4" stroke-linecap="round" opacity="0.45"/>"##
        ),
        Piece::Queen => format!(
            r##"<ellipse cx="22.8" cy="40.3" rx="14.8" ry="3.4" fill="url(#ground)"/>
<g transform="translate(0.9, 1.3)" opacity="0.22">
  <circle cx="6" cy="12" r="2.75" fill="#000000"/>
  <circle cx="14" cy="9" r="2.75" fill="#000000"/>
  <circle cx="22.5" cy="8" r="2.75" fill="#000000"/>
  <circle cx="31" cy="9" r="2.75" fill="#000000"/>
  <circle cx="39" cy="12" r="2.75" fill="#000000"/>
  <path d="M9 26c8.5-1.5 21-1.5 27 0l2.5-12.5L31 25l-.3-14.1-5.2 13.6-3-14.5-3 14.5-5.2-13.6L14 25 6.5 13.5 9 26z" fill="#000000"/>
  <path d="M9 26c0 2 1.5 2 2.5 4 1 1.5 1 1 .5 3.5-1.5 1-1.5 2.5-1.5 2.5-1.5 1.5.5 2.5.5 2.5 6.5 1 16.5 1 23 0 0 0 1.5-1 0-2.5 0 0 .5-1.5-1-2.5-.5-2.5-.5-2 .5-3.5 1-2 2.5-2 2.5-4-8.5-1.5-18.5-1.5-27 0z" fill="#000000"/>
</g>
<path d="M9 26c8.5-1.5 21-1.5 27 0l2.5-12.5L31 25l-.3-14.1-5.2 13.6-3-14.5-3 14.5-5.2-13.6L14 25 6.5 13.5 9 26z" fill="url(#body)" stroke="{st}" stroke-width="{sw}" stroke-linecap="round" stroke-linejoin="round"/>
<path d="M9 26c0 2 1.5 2 2.5 4 1 1.5 1 1 .5 3.5-1.5 1-1.5 2.5-1.5 2.5-1.5 1.5.5 2.5.5 2.5 6.5 1 16.5 1 23 0 0 0 1.5-1 0-2.5 0 0 .5-1.5-1-2.5-.5-2.5-.5-2 .5-3.5 1-2 2.5-2 2.5-4-8.5-1.5-18.5-1.5-27 0z" fill="url(#pedestal)" stroke="{st}" stroke-width="{sw}" stroke-linecap="round" stroke-linejoin="round"/>
<circle cx="6" cy="12" r="2.75" fill="url(#orb)" stroke="{st}" stroke-width="{sw}"/>
<circle cx="14" cy="9" r="2.75" fill="url(#orb)" stroke="{st}" stroke-width="{sw}"/>
<circle cx="22.5" cy="8" r="2.75" fill="url(#orb)" stroke="{st}" stroke-width="{sw}"/>
<circle cx="31" cy="9" r="2.75" fill="url(#orb)" stroke="{st}" stroke-width="{sw}"/>
<circle cx="39" cy="12" r="2.75" fill="url(#orb)" stroke="{st}" stroke-width="{sw}"/>
<path d="M11 30c3.5-1 18.5-1 22 0M12 33.5c6-1 15-1 21 0M11.5 26.8c5.5-1.1 16.5-1.1 22 0" fill="none" stroke="{cv}" stroke-width="1.25" stroke-linecap="round"/>
<circle cx="22.5" cy="27.5" r="1.1" fill="{drk}" opacity="0.5"/>"##
        ),
        Piece::King => format!(
            r##"<ellipse cx="22.8" cy="40.3" rx="14.6" ry="3.4" fill="url(#ground)"/>
<g transform="translate(0.9, 1.3)" opacity="0.22">
  <path d="M22.5 25s4.5-7.5 3-10.5c0 0-1-2.5-3-2.5s-3 2.5-3 2.5c-1.5 3 3 10.5 3 10.5z" fill="#000000"/>
  <path d="M12.5 37c5.5 3.5 14.5 3.5 20 0v-7s9-4.5 6-10.5c-4-6.5-13.5-3.5-16 4V27v-3.5c-2.5-7.5-12-10.5-16-4-3 6 6 10.5 6 10.5v7z" fill="#000000"/>
</g>
<path d="M22.5 11.63V6M20 8h5" fill="none" stroke="{st}" stroke-width="2.6" stroke-linecap="round"/>
<path d="M22.5 11.63V6M20 8h5" fill="none" stroke="{sh}" stroke-width="1.2" stroke-linecap="round"/>
<path d="M22.5 25s4.5-7.5 3-10.5c0 0-1-2.5-3-2.5s-3 2.5-3 2.5c-1.5 3 3 10.5 3 10.5" fill="url(#body)" stroke="{st}" stroke-width="{sw}" stroke-linecap="round" stroke-linejoin="round"/>
<path d="M12.5 37c5.5 3.5 14.5 3.5 20 0v-7s9-4.5 6-10.5c-4-6.5-13.5-3.5-16 4V27v-3.5c-2.5-7.5-12-10.5-16-4-3 6 6 10.5 6 10.5v7z" fill="url(#body)" stroke="{st}" stroke-width="{sw}" stroke-linecap="round" stroke-linejoin="round"/>
<path d="M12.5 30c5.5-3 14.5-3 20 0M12.5 33.5c5.5-3 14.5-3 20 0M12.5 37c5.5-3 14.5-3 20 0" fill="none" stroke="{cv}" stroke-width="1.35" stroke-linecap="round"/>
<path d="M22.5 22.8v6.2" fill="none" stroke="{cv}" stroke-width="1.25" stroke-linecap="round"/>
<path d="M8.8 21.5c1.5-2.6 4.4-3.3 7.5-1.5" fill="none" stroke="{sh}" stroke-width="1.2" stroke-linecap="round" opacity="0.48"/>"##
        ),
    };

    format!(
        r#"<svg xmlns="http://www.w3.org/2000/svg" width="45" height="45" viewBox="0 0 45 45">{defs}{body}</svg>"#
    )
}

fn rasterize_piece_sprite(style: PieceStyle, color: Color, piece: Piece) -> Arc<RenderImage> {
    let svg_str = build_piece_svg(style, color, piece);
    let opt = usvg::Options::default();
    let tree = usvg::Tree::from_str(&svg_str, &opt).expect("valid piece SVG");
    let mut pixmap = tiny_skia::Pixmap::new(PIECE_SPRITE_PX, PIECE_SPRITE_PX)
        .expect("valid piece pixmap dimensions");
    let scale = PIECE_SPRITE_PX as f32 / 45.0;
    resvg::render(
        &tree,
        tiny_skia::Transform::from_scale(scale, scale),
        &mut pixmap.as_mut(),
    );

    let mut bgra = Vec::with_capacity((PIECE_SPRITE_PX * PIECE_SPRITE_PX * 4) as usize);
    for px in pixmap.pixels() {
        let c = px.demultiply();
        bgra.push(c.blue());
        bgra.push(c.green());
        bgra.push(c.red());
        bgra.push(c.alpha());
    }

    let img = RgbaImage::from_raw(PIECE_SPRITE_PX, PIECE_SPRITE_PX, bgra)
        .expect("piece BGRA buffer size matches");
    Arc::new(RenderImage::new(smallvec![Frame::new(img)]))
}

fn sprite_slot(style: PieceStyle, color: Color, piece: Piece) -> usize {
    let c_idx = match color {
        Color::White => 0,
        Color::Black => 1,
    };
    let p_idx = match piece {
        Piece::Pawn => 0,
        Piece::Knight => 1,
        Piece::Bishop => 2,
        Piece::Rook => 3,
        Piece::Queen => 4,
        Piece::King => 5,
    };
    style.index() * 12 + c_idx * 6 + p_idx
}

static PIECE_SPRITES: LazyLock<Vec<Arc<RenderImage>>> = LazyLock::new(|| {
    let mut all = Vec::with_capacity(24);
    for style in PieceStyle::ALL {
        for color in [Color::White, Color::Black] {
            for piece in [
                Piece::Pawn,
                Piece::Knight,
                Piece::Bishop,
                Piece::Rook,
                Piece::Queen,
                Piece::King,
            ] {
                all.push(rasterize_piece_sprite(style, color, piece));
            }
        }
    }
    all
});

pub fn piece_sprite(style: PieceStyle, color: Color, piece: Piece) -> Arc<RenderImage> {
    PIECE_SPRITES[sprite_slot(style, color, piece)].clone()
}

pub fn paint_piece_sprite(
    bounds: Bounds<Pixels>,
    style: PieceStyle,
    color: Color,
    piece: Piece,
    window: &mut Window,
) {
    let sprite = piece_sprite(style, color, piece);
    let _ = window.paint_image(
        bounds,
        bounds,
        Corners::default(),
        sprite,
        0,
        false,
    );
}

#[derive(IntoElement)]
pub struct ChessPieceIcon {
    style: PieceStyle,
    color: Color,
    piece: Piece,
    size: Option<Pixels>,
}

impl ChessPieceIcon {
    pub fn new(color: Color, piece: Piece) -> Self {
        Self {
            style: PieceStyle::Sculpted,
            color,
            piece,
            size: None,
        }
    }

    pub fn piece_style(mut self, style: PieceStyle) -> Self {
        self.style = style;
        self
    }

    pub fn size(mut self, size: Pixels) -> Self {
        self.size = Some(size);
        self
    }
}

impl RenderOnce for ChessPieceIcon {
    fn render(self, _window: &mut Window, _cx: &mut App) -> impl IntoElement {
        let style = self.style;
        let color = self.color;
        let piece = self.piece;

        let sprite_canvas = canvas(
            |bounds, _, _| bounds,
            move |bounds, _, window, _cx| {
                paint_piece_sprite(bounds, style, color, piece, window);
            },
        );

        if let Some(sz) = self.size {
            div()
                .flex()
                .flex_none()
                .flex_shrink_0()
                .size(sz)
                .items_center()
                .justify_center()
                .child(sprite_canvas.size(sz))
        } else {
            div()
                .size_full()
                .flex()
                .items_center()
                .justify_center()
                .child(sprite_canvas.size_full())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn all_piece_sprites_render_256x256_bgra() {
        for style in PieceStyle::ALL {
            for color in [Color::White, Color::Black] {
                for piece in Piece::ALL {
                    let sprite = piece_sprite(style, color, piece);
                    let sz = sprite.size(0);
                    assert_eq!(sz.width.0, 256);
                    assert_eq!(sz.height.0, 256);
                }
            }
        }
    }
}
