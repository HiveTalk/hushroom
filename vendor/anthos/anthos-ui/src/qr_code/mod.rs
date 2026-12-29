//! Genuine ISO/IEC 18004 QR Code encoder & GPU matrix renderer (`react-qr-code` equivalent).
//!
//! Upstream reference: `reference/shadcn-ui/apps/v4/app/(app)/(root)/cards/qr-connect.tsx`.
//!
//! Encodes real ISO/IEC 18004 Byte-Mode QR matrices across Versions 1–14 (`21×21` through `73×73`
//! modules) with GF(256) Reed-Solomon error correction (`Low`, `Medium`, `Quartile`, `High`),
//! alignment patterns, BCH `(15, 5)` format info bits, BCH `(18, 6)` version information for
//! Versions 7+, and 8-mask penalty scoring.
//! Defaults to `min_version = 3` (`29×29`+ modules) and [`QrEcLevel::Quartile`] (`25%` symbol
//! recovery) so codes look crisp, dense, and scan reliably on physical cameras.

mod encoder;
mod reed_solomon;

pub use encoder::{encode_qr, QrMatrix};
pub use reed_solomon::QrEcLevel;

use anthos_core::{refine_style, ActiveTheme, StyledExt};
use gpui::{
    canvas, div, fill, point, prelude::*, px, size, App, Bounds, Corners, IntoElement, Pixels,
    RenderOnce, SharedString, StyleRefinement, Styled, Window,
};

/// GPU-rendered ISO/IEC 18004 QR Code component.
#[derive(IntoElement)]
pub struct QrCode {
    payload: SharedString,
    px_size: f32,
    min_version: usize,
    ec_level: QrEcLevel,
    style: StyleRefinement,
}

impl QrCode {
    pub fn new(payload: impl Into<SharedString>) -> Self {
        Self {
            payload: payload.into(),
            px_size: 160.0,
            min_version: 3,
            ec_level: QrEcLevel::Quartile,
            style: StyleRefinement::default(),
        }
    }

    /// Outer box width & height in pixels (default `160.0`).
    pub fn size(mut self, px_size: f32) -> Self {
        self.px_size = px_size.max(72.0);
        self
    }

    /// Minimum QR version `1..=14` (`21×21` up to `73×73` modules; default `3` = `29×29`).
    pub fn min_version(mut self, version: usize) -> Self {
        self.min_version = version.clamp(1, encoder::MAX_VERSION);
        self
    }

    /// Reed-Solomon error-correction level (default [`QrEcLevel::Quartile`], 25% recovery).
    pub fn ec_level(mut self, level: QrEcLevel) -> Self {
        self.ec_level = level;
        self
    }
}

impl Styled for QrCode {
    fn style(&mut self) -> &mut StyleRefinement {
        &mut self.style
    }
}

impl RenderOnce for QrCode {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = cx.theme().clone();
        let matrix = encode_qr(self.payload.as_bytes(), self.min_version, self.ec_level);
        let fg = theme.foreground;
        let bg = theme.card;

        let root = div()
            .size(px(self.px_size))
            .p_3()
            .flex_shrink_0()
            .rounded(theme.radius_lg())
            .border_1()
            .border_color(theme.border)
            .bg(bg)
            .elevation_xs()
            .flex()
            .items_center()
            .justify_center()
            .child(
                canvas(
                    move |bounds: Bounds<Pixels>, _w, _cx| bounds,
                    move |bounds: Bounds<Pixels>, _, window: &mut Window, _cx: &mut App| {
                        let grid = matrix.dimension;
                        let side = f32::from(bounds.size.width).min(f32::from(bounds.size.height));
                        let cell = (side / grid as f32).max(1.0);
                        // Center matrix cleanly inside inner quiet-zone bounds
                        let used = cell * grid as f32;
                        let ox = f32::from(bounds.origin.x)
                            + (f32::from(bounds.size.width) - used) * 0.5;
                        let oy = f32::from(bounds.origin.y)
                            + (f32::from(bounds.size.height) - used) * 0.5;

                        for r in 0..grid {
                            for c in 0..grid {
                                if matrix.get(r, c) {
                                    let x = px(ox + c as f32 * cell);
                                    let y = px(oy + r as f32 * cell);
                                    window.paint_quad(
                                        fill(
                                            Bounds::new(
                                                point(x, y),
                                                size(px(cell + 0.18), px(cell + 0.18)),
                                            ),
                                            fg,
                                        )
                                        .corner_radii(Corners::all(px(0.6))),
                                    );
                                }
                            }
                        }
                    },
                )
                .size_full(),
            );

        refine_style(root, &self.style)
    }
}

#[cfg(test)]
mod tests {
    use super::reed_solomon::format_bits;
    use super::*;


    #[test]
    fn long_payloads_upgrade_beyond_v6_without_truncation() {
        // A nostrconnect:// sign-in URI (~290 bytes) must encode in full: before
        // Versions 7+ were supported it silently truncated mid-relay.
        let uri = format!(
            "nostrconnect://{}?relay=wss%3A%2F%2Frelay.nsec.app&relay=wss%3A%2F%2Frelay.damus.io&relay=wss%3A%2F%2Fnos.lol&perms=get_public_key%2Csign_event%2Cnip44_encrypt%2Cnip44_decrypt%2Cping&name=Hushroom&secret={}",
            "a".repeat(64),
            "s".repeat(24),
        );
        assert!(uri.len() > 250);
        let m = encode_qr(uri.as_bytes(), 3, QrEcLevel::Quartile);
        assert!(m.version >= 11, "uri needs v11+, got v{}", m.version);
        assert_eq!(m.dimension, 17 + 4 * m.version);

        // v7+ matrices carry the 18-bit version information blocks.
        let v7 = encode_qr(&"x".repeat(150).into_bytes(), 7, QrEcLevel::Low);
        assert_eq!(v7.version, 7);
        assert_eq!(v7.dimension, 45);
        // Version 7 info bits are the ISO worked example 0x07C94; bit 0 sits at
        // (dim - 11, 0) and its mirror at (0, dim - 11).
        let bits = super::reed_solomon::version_info_bits(7);
        assert_eq!(bits, 0x07C94);
        for i in 0..18usize {
            let bit = ((bits >> i) & 1) != 0;
            let a = 45 - 11 + i % 3;
            let b = i / 3;
            assert_eq!(v7.get(a, b), bit, "bottom-left copy bit {i}");
            assert_eq!(v7.get(b, a), bit, "top-right copy bit {i}");
        }
    }

    #[test]
    fn encodes_iso_18004_versions_with_valid_finders_and_format_bch() {
        // Annex C test vector: Medium (00), Mask 0 (000) => 0x5412
        assert_eq!(format_bits(QrEcLevel::Medium, 0), 0x5412);

        // Short payload with min_version=3 yields 29x29
        let m3 = encode_qr(b"https://anthos.rs", 3, QrEcLevel::Quartile);
        assert_eq!(m3.version, 3);
        assert_eq!(m3.dimension, 29);

        // Top-left, top-right, and bottom-left finder centers must be dark
        assert!(m3.get(3, 3));
        assert!(m3.get(3, 29 - 4));
        assert!(m3.get(29 - 4, 3));
        // Version 3 alignment center at (22, 22) must be dark, ring at (21, 22) light
        assert!(m3.get(22, 22));
        assert!(!m3.get(21, 22));

        // Longer pairing URL upgrades automatically to Version 4 (33x33) at Quartile EC
        let m4 = encode_qr(
            b"https://anthos.rs/device/pair?token=98f2a",
            3,
            QrEcLevel::Quartile,
        );
        assert_eq!(m4.version, 4);
        assert_eq!(m4.dimension, 33);
        assert!(m4.get(26, 26));
    }
}
